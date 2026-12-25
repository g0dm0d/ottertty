//! One pane: a PTY, its program, and the thread that owns the terminal.
use crate::{
    conn::InputPermit,
    handover,
    hub::Msg,
    outbox::{ClientId, Outbox, Reply},
    process,
    ptyio::{self, PtyIo},
    shell,
    store::Store,
};
use anyhow::Context;
use bytes::Bytes;
use crossbeam_channel::{Receiver, Sender, TryRecvError, never, select, unbounded};
use ottertty_core::Id;
use ottertty_proto::{
    api::{self, ApiError, Empty, ErrorCode, ExitInfo, StreamInfo},
    frame::{FrameKind, encode_size},
};
use ottertty_vt::{Appearance, CaptureFormat, KeyPress, LineMark, StatusEvent, Term};
use portable_pty::{PtySize, native_pty_system};
use std::{
    io::{self, BufWriter, Write},
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

/// Live output waiting for one stream. Past this the stream is cut and later gets a new snapshot.
const MAX_LIVE: usize = 16 << 20;
/// Snapshots are sent in frames of this size.
const SNAPSHOT_PART: usize = 256 << 10;
/// Terminal replies waiting for a program that asks but doesn't read.
const MAX_REPLIES: usize = 1 << 20;
/// How long to wait for more output after the program has exited.
const DRAIN_IDLE: Duration = Duration::from_millis(200);
const DRAIN_MAX: Duration = Duration::from_secs(1);
/// How long a capture waits for output that a busy program keeps writing.
const SETTLE: Duration = Duration::from_millis(50);
/// History is saved once output has been quiet for this long, and at least this often while it isn't.
const SAVE_QUIET: Duration = Duration::from_secs(5);
const SAVE_BUSY: Duration = Duration::from_secs(60);
/// How long to wait in a hold for the rest of an escape sequence.
const REST: Duration = Duration::from_millis(200);
/// How long a full-screen program sees another size, so that it draws itself anew.
const NUDGE: Duration = Duration::from_millis(100);
/// How long a program has to end after SIGHUP.
const GRACE: Duration = Duration::from_secs(2);

pub enum Cmd {
    Write {
        bytes: Vec<u8>,
        permit: InputPermit,
        reply: Option<Reply>,
    },
    Keys {
        keys: Vec<KeyPress>,
        permit: InputPermit,
        reply: Reply,
    },
    /// Types a command line and presses Enter, once the shell waits at an empty prompt.
    RunLine {
        line: String,
        /// What the shell's own reports carry.
        token: String,
        place: api::PanePlace,
        /// Answer when the command has ended, and send its output here.
        stream: Option<u32>,
        permit: InputPermit,
        reply: Reply,
    },
    Search {
        text: String,
        limit: usize,
        reply: Reply,
    },
    Capture {
        format: api::CaptureFormat,
        unwrap: bool,
        stream: u32,
        reply: Reply,
    },
    Resize {
        cols: u16,
        rows: u16,
        /// The cell size in pixels, when the window reported one.
        cell: Option<(u16, u16)>,
        reply: Reply,
    },
    /// The window's colors, so programs can be told about them.
    Appearance(Arc<Appearance>),
    /// Erase the history and ask the program to redraw.
    Clear {
        reply: Reply,
    },
    Attach {
        stream: u32,
        reply: Reply,
    },
    Detach {
        client: ClientId,
        stream: u32,
    },
    /// Forget every stream of this client.
    Drop(ClientId),
    /// Saves now what is unsaved.
    Save(oneshot::Sender<()>),
    /// Saves now, and never again: the server is about to end the program.
    LastSave,
    /// Leave the program's output where it is, and keep input for later. No answer means that
    /// the pane is about to end. With `whole`, not in the middle of an escape sequence if possible.
    Hold {
        whole: bool,
        done: oneshot::Sender<()>,
    },
    /// Everything there is to know, in the middle of a hold.
    HandOver {
        as_text: bool,
        to: oneshot::Sender<handover::Screen>,
    },
    /// The end of a hold.
    GoOn,
    /// End the program and the thread.
    Close {
        /// Send the history first, as it may be opened again.
        keep: bool,
    },
    /// The program has ended, and [`process::reap`] knows how.
    Exited,
}

/// What a pane tells the hub.
pub enum Notice {
    Title(String),
    Directory(String),
    /// What programs said about themselves, in order.
    Status(Vec<StatusEvent>),
    Exited(ExitInfo),
    /// The history was saved, so the rest may have changed too.
    Saved,
    /// Everything the pane had to show, before it ends.
    History(Vec<u8>),
    /// The thread has ended.
    Gone,
}

/// The hub's side of a pane.
pub struct Handle {
    cmds: Sender<Cmd>,
    pid: Option<i32>,
    /// A second descriptor for the PTY, to ask what is in the foreground.
    pty: Option<OwnedFd>,
    /// Shown when the OS can't tell.
    command: String,
    directory: String,
}

impl Handle {
    pub fn send(&self, cmd: Cmd) {
        let _ = self.cmds.send(cmd);
    }

    pub fn pid(&self) -> Option<i32> {
        self.pty.as_ref().and(self.pid)
    }

    pub fn foreground(&self) -> Option<i32> {
        process::foreground(self.pty.as_ref()?.as_raw_fd())
    }

    pub fn command(&self) -> String {
        self.foreground().and_then(process::name).unwrap_or_else(|| self.command.clone())
    }

    pub fn directory(&self) -> String {
        let now = self.pid().and_then(process::directory);
        now.map_or_else(|| self.directory.clone(), |d| d.to_string_lossy().into_owned())
    }

    pub fn reported_directory(&mut self, d: String) {
        self.directory = d;
    }

    pub fn pty(&self) -> Option<BorrowedFd<'_>> {
        self.pty.as_ref().map(AsFd::as_fd)
    }

    /// The command and the directory that are shown when the OS can't tell.
    pub fn fallback(&self) -> (String, String) {
        (self.command.clone(), self.directory.clone())
    }

    /// Lets go of the PTY once the program is gone.
    pub fn exited(&mut self) {
        self.pty = None;
    }
}

/// What every pane needs from the hub.
pub struct Surroundings {
    pub id: Id,
    pub size: (u16, u16),
    pub appearance: Option<Arc<Appearance>>,
    pub keep_open: bool,
    pub store: Store,
    pub hub: UnboundedSender<Msg>,
}

/// Starts the program and the pane's threads.
pub fn spawn(launch: &shell::Launch, around: Surroundings, history: Option<Vec<u8>>) -> anyhow::Result<Handle> {
    let (cols, rows) = around.size;
    let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
    let (builder, command) = shell::build(launch, std::env::vars_os());
    let child = pair.slave.spawn_command(builder)?;
    drop(pair.slave);
    let pid = child.process_id().map(|p| p as i32);
    let fd = pair.master.as_raw_fd().context("the PTY has no descriptor")?;
    // SAFETY: `pair.master` keeps the descriptor open during this call.
    let pty = unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned()?;
    let start = Start { around, pid, begin: Begin::New(history) };
    begin(start, Some(pty), command, launch.directory.to_string_lossy().into_owned())
}

/// Goes on with a pane of the server that was in this process before.
pub fn take_over(
    around: Surroundings,
    pid: Option<i32>,
    pty: Option<OwnedFd>,
    exit: Option<ExitInfo>,
    screen: handover::Screen,
    (command, directory): (String, String),
) -> anyhow::Result<Handle> {
    begin(Start { around, pid, begin: Begin::Handed(Box::new(screen), exit) }, pty, command, directory)
}

fn begin(start: Start, pty: Option<OwnedFd>, command: String, directory: String) -> anyhow::Result<Handle> {
    let (id, pid) = (start.around.id, start.pid);
    let (cmds, cmd_rx) = unbounded();
    let (io, output) = match &pty {
        Some(p) => {
            let (io, output) = ptyio::start(p.try_clone()?)?;
            (Some(io), output)
        }
        None => (None, never()),
    };
    let own = pty.as_ref().map(OwnedFd::try_clone).transpose()?;
    if let Some(pid) = pid.filter(|_| pty.is_some()) {
        let cmds = cmds.clone();
        thread::Builder::new().name("pty-wait".into()).spawn(move || {
            process::wait_for_end(pid);
            let _ = cmds.send(Cmd::Exited);
        })?;
    }
    thread::Builder::new().name("pane".into()).spawn(move || {
        let hub = start.around.hub.clone();
        if let Err(e) = Pane::new(start, own, io).and_then(|p| p.run(cmd_rx, output)) {
            tracing::error!(%id, "{e}");
        }
        let _ = hub.send(Msg::Pane(id, Notice::Gone));
    })?;
    Ok(Handle { cmds, pid, pty, command, directory })
}

struct Start {
    around: Surroundings,
    pid: Option<i32>,
    begin: Begin,
}

enum Begin {
    /// With the history of an earlier server.
    New(Option<Vec<u8>>),
    Handed(Box<handover::Screen>, Option<ExitInfo>),
}

struct Stream {
    id: u32,
    outbox: Outbox,
    queued: Arc<AtomicUsize>,
    lagging: bool,
}

/// Sends what is written to it as parts of a snapshot.
struct SnapshotWriter<'a>(&'a Stream);

impl Write for SnapshotWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.outbox.data(FrameKind::Snapshot, self.0.id, Bytes::copy_from_slice(bytes), None);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How long a shell may take to start a command it was sent.
const LINE_START: Duration = Duration::from_secs(5);

struct Line {
    /// Where it was typed.
    mark: LineMark,
    cut: bool,
    token: String,
    sent: Instant,
    started: bool,
    waiting: Option<Waiting>,
}

/// Who waits for the end of a command. If that never comes, they hear so.
struct Waiting {
    stream: u32,
    reply: Option<Reply>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(r) = self.reply.take() {
            r.err(ended());
        }
    }
}

struct Pane {
    id: Id,
    keep_open: bool,
    pid: Option<i32>,
    hub: UnboundedSender<Msg>,
    term: Term,
    /// The first line there ever was.
    top: LineMark,
    /// Whether that line and the one of the sent command were pushed out of the history.
    cut: bool,
    /// Both are gone once the program has ended.
    pty: Option<OwnedFd>,
    io: Option<PtyIo>,
    streams: Vec<Stream>,
    title: String,
    pwd: String,
    exit: Option<ExitInfo>,
    /// A clear that is waiting for the parser to be between sequences.
    pending_clear: bool,
    /// A command line that was sent to the shell and hasn't ended.
    line: Option<Line>,
    /// When the program gets its real size back, see [`NUDGE`].
    nudged: Option<Instant>,
    /// None once nothing more is to be saved.
    store: Option<Store>,
    /// Since when there is something to save, and when that last changed.
    unsaved: Option<(Instant, Instant)>,
}

impl Pane {
    fn new(s: Start, pty: Option<OwnedFd>, io: Option<PtyIo>) -> anyhow::Result<Self> {
        let Surroundings { id, size, appearance, keep_open, store, hub } = s.around;
        let appearance = appearance.as_deref();
        let (history, handed) = match s.begin {
            Begin::New(history) => (history, None),
            Begin::Handed(screen, exit) => match screen.terminal(appearance) {
                Ok(term) => (None, Some((term, screen, exit))),
                Err(e) => {
                    // Better an old screen than no program.
                    tracing::error!(%id, "can't take over the terminal: {e}");
                    (Some(store.read_history(id).unwrap_or_default()), None)
                }
            },
        };
        let (term, screen, exit) = match handed {
            Some((term, screen, exit)) => (term, Some(screen), exit),
            None => (Term::new(size.0, size.1)?, None, None),
        };
        let mut pane = Pane {
            id,
            keep_open,
            pid: s.pid,
            hub,
            top: term.mark_first(screen.as_ref().is_some_and(|s| s.cut))?,
            cut: false,
            term,
            pty,
            io,
            streams: vec![],
            title: String::new(),
            pwd: String::new(),
            exit,
            pending_clear: false,
            line: None,
            nudged: None,
            store: Some(store),
            unsaved: None,
        };
        if let Some(history) = &history {
            pane.term.begin_after(history, &format!("restored, {}", process::local_time()))?;
        }
        if let Some(s) = screen {
            (pane.cut, pane.title, pane.pwd, pane.pending_clear) = (s.cut, s.title, s.pwd, s.pending_clear);
            if s.unsaved {
                pane.changed();
            }
            if let Some(io) = pane.io.as_mut().filter(|_| !s.input.is_empty()) {
                io.send(s.input, None);
            }
            if pane.term.size()? != size {
                pane.resize(size, None)?;
            }
            if s.is_text && size.1 > 1 && pane.term.is_alternate_screen()? {
                pane.tell_size((size.0, size.1 - 1), (0, 0))?;
                pane.nudged = Some(Instant::now() + NUDGE);
            }
        } else if let Some(a) = appearance {
            // The window's colors, so a program's first question gets a true answer.
            let replies = pane.term.set_appearance(a)?;
            pane.answer(replies);
        }
        Ok(pane)
    }

    fn run(mut self, cmds: Receiver<Cmd>, mut output: Receiver<Bytes>) -> anyhow::Result<()> {
        // Set when the program has exited: when to stop at the latest, and since when it's quiet.
        let mut drain: Option<(Instant, Instant)> = None;
        let mut eof = false;
        let mut ended = false;
        let mut kill_at: Option<Instant> = None;
        let mut closing = false;
        loop {
            // In a hold it stays a fact for whoever goes on.
            if ended && !self.is_held() {
                ended = false;
                self.exit = self.pid.map(process::reap);
                self.line = None;
                kill_at = None;
                drain = Some((Instant::now() + DRAIN_MAX, Instant::now()));
            }
            if let Some((end, quiet)) = drain
                && (eof || closing || Instant::now() >= end || quiet.elapsed() >= DRAIN_IDLE)
            {
                drain = None;
                output = never();
                self.save()?;
                self.finish();
                if closing {
                    return Ok(());
                }
                if !self.keep_open {
                    self.send_history();
                    return Ok(());
                }
            }
            if kill_at.is_some_and(|t| Instant::now() >= t) {
                kill_at = None;
                self.signal(libc::SIGKILL);
            }
            if self.nudged.take_if(|t| Instant::now() >= *t).is_some() {
                self.tell_size(self.term.size()?, (0, 0))?;
            }
            let save =
                self.save_at().map_or(Duration::from_secs(3600), |t| t.saturating_duration_since(Instant::now()));
            if save.is_zero() {
                self.save()?;
                continue;
            }
            let wait = if drain.is_some()
                || kill_at.is_some()
                || self.nudged.is_some()
                || self.streams.iter().any(|s| s.lagging)
            {
                Duration::from_millis(20)
            } else {
                save
            };
            // Somebody has to notice that a shell doesn't start its command.
            let starting = self.line.as_ref().is_some_and(|l| !l.started);
            let wait = if starting { wait.min(Duration::from_millis(250)) } else { wait };
            select! {
                recv(output) -> bytes => match bytes {
                    Ok(b) => {
                        if let Some((_, quiet)) = &mut drain {
                            *quiet = Instant::now();
                        }
                        self.output(b)?;
                    }
                    Err(_) => {
                        eof = true;
                        output = never();
                    }
                },
                recv(cmds) -> cmd => match cmd {
                    Ok(Cmd::Exited) => ended = true,
                    Ok(Cmd::Hold { whole, done }) => {
                        if drain.is_none() {
                            self.hold((!eof).then_some(&output), whole)?;
                            output = never();
                            let _ = done.send(());
                        }
                    }
                    Ok(Cmd::GoOn) => {
                        if let Some(o) = self.go_on()? {
                            (output, eof) = (o, false);
                        }
                    }
                    end @ (Ok(Cmd::Close { .. }) | Err(_)) => {
                        if matches!(end, Ok(Cmd::Close { keep: true })) && !closing {
                            // What the program writes while it ends is not worth keeping.
                            if self.pty.is_some() && !self.is_held() {
                                self.settle(&output)?;
                            }
                            self.send_history();
                        }
                        if self.pty.is_none() {
                            return Ok(()); // Kept open after its program ended.
                        }
                        if let Some(o) = self.go_on()? {
                            (output, eof) = (o, false);
                        }
                        self.store = None;
                        if !closing {
                            closing = true;
                            self.signal(libc::SIGHUP);
                            kill_at = Some(Instant::now() + GRACE);
                        }
                    }
                    Ok(cmd) => {
                        // What the program wrote before the request belongs in the capture, and
                        // a prompt may have been redrawn since the last look.
                        if matches!(cmd, Cmd::Capture { .. } | Cmd::RunLine { .. }) {
                            self.settle(&output)?;
                        }
                        self.command(cmd)?;
                    }
                },
                default(wait) => {}
            }
            self.give_up_line();
            self.catch_up()?;
        }
    }

    fn changed(&mut self) {
        let now = Instant::now();
        self.unsaved = self.store.is_some().then(|| (self.unsaved.map_or(now, |(since, _)| since), now));
    }

    fn save_at(&self) -> Option<Instant> {
        self.unsaved.map(|(since, last)| (last + SAVE_QUIET).min(since + SAVE_BUSY))
    }

    fn save(&mut self) -> anyhow::Result<()> {
        if self.unsaved.take().is_some()
            && let Some(store) = &self.store
        {
            store.history(self.id, self.term.snapshot()?);
            self.notify(Notice::Saved);
        }
        Ok(())
    }

    fn send_history(&mut self) {
        let text = self.term.snapshot().and_then(|s| Term::restore(&s)).and_then(|mut t| t.main_history());
        match text {
            Ok(text) => self.notify(Notice::History(text)),
            Err(e) => tracing::warn!(id = %self.id, "can't keep the history: {e}"),
        }
    }

    /// Handles output that was written but hasn't arrived here yet.
    fn settle(&mut self, output: &Receiver<Bytes>) -> anyhow::Result<()> {
        let end = Instant::now() + SETTLE;
        while Instant::now() < end {
            let more = self.io.as_ref().is_some_and(PtyIo::has_output);
            match output.try_recv() {
                Ok(b) => self.output(b)?,
                Err(TryRecvError::Empty) if more => thread::sleep(Duration::from_micros(50)),
                Err(_) => break,
            }
        }
        Ok(())
    }

    fn is_held(&self) -> bool {
        self.io.as_ref().is_some_and(PtyIo::is_held)
    }

    /// Takes in what was read already, and then neither reads nor writes.
    fn hold(&mut self, output: Option<&Receiver<Bytes>>, whole: bool) -> anyhow::Result<()> {
        let Some(io) = self.io.as_mut().filter(|io| !io.is_held()) else { return Ok(()) };
        io.hold_output();
        for bytes in output.into_iter().flatten() {
            self.output(bytes)?;
        }
        let end = Instant::now() + REST;
        while whole && Instant::now() < end && !self.term.between_sequences()? {
            if let Some(bytes) = self.io.as_ref().and_then(PtyIo::read_held) {
                self.output(bytes)?;
            }
        }
        // Only now, since the terminal may have answered.
        self.io.as_mut().expect("it was there").hold_input();
        Ok(())
    }

    /// Returns the channel for output if this ends a hold.
    fn go_on(&mut self) -> anyhow::Result<Option<Receiver<Bytes>>> {
        Ok(self.io.as_mut().filter(|io| io.is_held()).map(PtyIo::go_on).transpose()?)
    }

    fn output(&mut self, bytes: Bytes) -> anyhow::Result<()> {
        let replies = self.term.feed(&bytes)?;
        self.cut = self.term.lost(&mut self.top, bytes.len())?;
        if let Some(line) = &mut self.line {
            line.cut = self.term.lost(&mut line.mark, bytes.len())?;
        }
        self.answer(replies);
        self.live(FrameKind::Output, bytes);
        self.changed();
        let statuses = self.term.take_statuses();
        if !statuses.is_empty() {
            self.follow_line(&statuses)?;
            self.notify(Notice::Status(statuses));
        }
        let (title, pwd) = (self.term.title(), self.term.pwd());
        if title != self.title {
            self.title.clone_from(&title);
            self.notify(Notice::Title(title));
        }
        if pwd != self.pwd {
            self.pwd = pwd;
            if let Some(d) = process::reported_directory(&self.pwd) {
                self.notify(Notice::Directory(d));
            }
        }
        if self.pending_clear {
            self.start_clear()?;
        }
        Ok(())
    }

    /// A shell that wants more, such as a closing quote, starts nothing and says nothing.
    fn give_up_line(&mut self) {
        if let Some(line) = self.line.take_if(|l| !l.started && l.sent.elapsed() > LINE_START)
            && let Some(reply) = line.waiting.and_then(|mut w| w.reply.take())
        {
            reply.err(ApiError::new(ErrorCode::Busy, "the shell didn't start the command: look at its pane"));
        }
    }

    /// Answers whoever waits for the line that was sent, once the shell says that it has ended.
    /// That is before anything else can run there, so the output is its own.
    fn follow_line(&mut self, statuses: &[StatusEvent]) -> anyhow::Result<()> {
        for s in statuses {
            let Some(line) = &mut self.line else { return Ok(()) };
            match s {
                StatusEvent::CommandStart(said) => line.started |= said.starts_with(line.token.as_bytes()),
                StatusEvent::CommandEnd(code, said) if *said == line.token.as_bytes() => {
                    let exit = code.filter(|_| line.started);
                    let cut = line.cut;
                    let waiting = self.line.take().and_then(|l| l.waiting);
                    if let Some(mut w) = waiting
                        && let Some(reply) = w.reply.take()
                    {
                        let text = if exit.is_some() { self.term.last_output()? } else { String::new() };
                        let outbox = reply.outbox.clone();
                        reply.ok(&api::LineResult { stream: w.stream, pane: self.id.to_string(), exit, cut });
                        outbox.data(FrameKind::Capture, w.stream, text.into_bytes().into(), None);
                        outbox.data(FrameKind::CaptureEnd, w.stream, Bytes::new(), None);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn command(&mut self, cmd: Cmd) -> anyhow::Result<()> {
        match cmd {
            Cmd::Write { bytes, permit, reply } => {
                let sent = self.io.as_mut().map(|i| i.send(bytes, permit));
                if let Some(r) = reply {
                    r.send(sent.map(|_| Empty {}).ok_or_else(ended));
                }
            }
            Cmd::Keys { keys, permit, reply } => {
                let Some(io) = &mut self.io else {
                    reply.err(ended());
                    return Ok(());
                };
                let mut bytes = vec![];
                for k in &keys {
                    bytes.extend(self.term.encode_key(k)?);
                }
                io.send(bytes, permit);
                reply.ok(&Empty {});
            }
            Cmd::RunLine { line, token, place, stream, permit, reply } => {
                let foreground = self.foreground();
                let Some(io) = &mut self.io else {
                    reply.err(ended());
                    return Ok(());
                };
                let busy = if foreground != self.pid {
                    Some("another program is in the foreground")
                } else if self.line.is_some() {
                    Some("another command was just started")
                } else if self.term.has_input()? {
                    Some("something is typed at the prompt")
                } else {
                    None
                };
                if let Some(why) = busy {
                    reply.err(ApiError::new(ErrorCode::Busy, why));
                    return Ok(());
                }
                io.send((line + "\r").into_bytes(), permit);
                let waiting = match stream {
                    Some(stream) => Some(Waiting { stream, reply: Some(reply) }),
                    None => {
                        reply.ok(&place);
                        None
                    }
                };
                self.line = Some(Line {
                    mark: self.term.mark()?,
                    cut: false,
                    token,
                    sent: Instant::now(),
                    started: false,
                    waiting,
                });
            }
            Cmd::Search { text, limit, reply } => {
                const LONGEST: usize = 500;
                let all = self.term.capture(CaptureFormat::Text, true)?;
                let (all, text) = (String::from_utf8_lossy(&all), text.to_ascii_lowercase());
                let mut found = api::SearchResult { total: 0, lines: vec![] };
                for line in all.lines().rev().filter(|l| l.to_ascii_lowercase().contains(&text)) {
                    found.total += 1;
                    if found.lines.len() < limit {
                        found.lines.push(line.trim().chars().take(LONGEST).collect());
                    }
                }
                reply.ok(&found);
            }
            Cmd::Capture { format, unwrap, stream, reply } => {
                let format = match format {
                    api::CaptureFormat::Text => CaptureFormat::Text,
                    api::CaptureFormat::Vt => CaptureFormat::Vt,
                    api::CaptureFormat::Html => CaptureFormat::Html,
                };
                let bytes = self.term.capture(format, unwrap)?;
                let outbox = reply.outbox.clone();
                reply.ok(&StreamInfo { stream, pane: self.id.to_string(), cut: self.cut });
                outbox.data(FrameKind::Capture, stream, bytes.into(), None);
                outbox.data(FrameKind::CaptureEnd, stream, Bytes::new(), None);
            }
            Cmd::Resize { cols, rows, cell, reply } => {
                self.resize((cols, rows), cell)?;
                reply.ok(&Empty {});
            }
            Cmd::Appearance(a) => {
                let replies = self.term.set_appearance(&a)?;
                self.answer(replies);
            }
            Cmd::Clear { reply } => {
                reply.ok(&Empty {});
                self.start_clear()?;
            }
            Cmd::Attach { stream, reply } => {
                let outbox = reply.outbox.clone();
                reply.ok(&StreamInfo { stream, pane: self.id.to_string(), cut: false });
                let s = Stream { id: stream, outbox, queued: Arc::default(), lagging: false };
                self.streams.push(s);
                self.snapshot(self.streams.len() - 1)?;
            }
            Cmd::Detach { client, stream } => self.streams.retain(|s| (s.outbox.client, s.id) != (client, stream)),
            Cmd::Drop(client) => self.streams.retain(|s| s.outbox.client != client),
            Cmd::Save(done) => {
                self.save()?;
                let _ = done.send(());
            }
            Cmd::LastSave => {
                self.save()?;
                self.store = None;
            }
            Cmd::HandOver { as_text, to } => {
                let _ = to.send(handover::Screen {
                    terminal: if as_text { self.term.to_text()? } else { self.term.snapshot()? },
                    is_text: as_text,
                    size: self.term.size()?,
                    input: self.io.as_ref().map(|io| io.held_input().to_vec()).unwrap_or_default(),
                    cell: self.term.cell_size(),
                    cut: self.cut,
                    title: self.title.clone(),
                    pwd: self.pwd.clone(),
                    pending_clear: self.pending_clear,
                    unsaved: self.unsaved.is_some(),
                });
            }
            Cmd::Close { .. } | Cmd::Exited | Cmd::Hold { .. } | Cmd::GoOn => unreachable!("handled in run"),
        }
        Ok(())
    }

    fn resize(&mut self, (cols, rows): (u16, u16), cell: Option<(u16, u16)>) -> anyhow::Result<()> {
        if let Some((w, h)) = cell {
            self.term.set_cell_size(w, h);
        }
        self.tell_size((cols, rows), cell.unwrap_or_default())?;
        let replies = self.term.resize(cols, rows)?;
        self.answer(replies);
        self.live(FrameKind::Resized, Bytes::copy_from_slice(&encode_size(cols, rows, self.term.cell_size())));
        Ok(())
    }

    fn tell_size(&self, (cols, rows): (u16, u16), (w, h): (u16, u16)) -> io::Result<()> {
        let pixels = (cols.saturating_mul(w), rows.saturating_mul(h));
        self.pty.as_ref().map_or(Ok(()), |pty| ptyio::resize(pty.as_fd(), (cols, rows), pixels))
    }

    fn foreground(&self) -> Option<i32> {
        process::foreground(self.pty.as_ref()?.as_raw_fd())
    }

    /// Erases the history and asks the program to redraw, once the parser is
    /// between sequences. A clear that would land mid-sequence waits.
    fn start_clear(&mut self) -> anyhow::Result<()> {
        // Once the program has ended there is nothing to erase, and a full-screen
        // program keeps its screen, so leave both alone.
        if self.exit.is_some() || self.term.is_alternate_screen()? {
            self.pending_clear = false;
            return Ok(());
        }
        if !self.term.between_sequences()? {
            self.pending_clear = true;
            return Ok(());
        }
        self.pending_clear = false;
        self.erase()?;
        Ok(())
    }

    /// Erases the scrollback in the reference and in every copy, then sends Ctrl+L.
    fn erase(&mut self) -> anyhow::Result<()> {
        let replies = self.term.feed(b"\x1b[3J")?;
        self.answer(replies);
        self.live(FrameKind::Output, Bytes::from_static(b"\x1b[3J"));
        self.changed();
        if let Some(io) = &mut self.io {
            io.send(b"\x0c".to_vec(), None);
        }
        Ok(())
    }

    /// Sends the terminal's own replies to the program.
    fn answer(&mut self, replies: Vec<u8>) {
        if let Some(i) = self.io.as_mut().filter(|_| !replies.is_empty()) {
            // Clients' input is limited separately, so this only drops replies nobody reads.
            if i.queued() < MAX_REPLIES + (4 << 20) {
                i.send(replies, None);
            }
        }
    }

    fn live(&mut self, kind: FrameKind, bytes: Bytes) {
        for s in self.streams.iter_mut().filter(|s| !s.lagging) {
            if s.queued.load(SeqCst) + bytes.len() > MAX_LIVE {
                s.lagging = true;
            } else {
                s.outbox.data(kind, s.id, bytes.clone(), Some(&s.queued));
            }
        }
    }

    /// Streams that fell behind and have drained get a fresh snapshot.
    fn catch_up(&mut self) -> anyhow::Result<()> {
        for i in 0..self.streams.len() {
            if self.streams[i].lagging && self.streams[i].queued.load(SeqCst) == 0 {
                self.streams[i].lagging = false;
                self.snapshot(i)?;
            }
        }
        Ok(())
    }

    /// Doesn't count toward the limit: a snapshot can be larger than it, and a stream that has
    /// just caught up would be lagging again.
    fn snapshot(&mut self, i: usize) -> anyhow::Result<()> {
        // In parts, so that the client receives the first ones while the rest is being encoded.
        let mut out = BufWriter::with_capacity(SNAPSHOT_PART, SnapshotWriter(&self.streams[i]));
        self.term.snapshot_to(&mut out)?;
        out.flush()?;
        drop(out);
        let s = &self.streams[i];
        s.outbox.data(FrameKind::SnapshotEnd, s.id, Bytes::new(), None);
        if self.pty.is_none() {
            s.outbox.data(FrameKind::Exit, s.id, Bytes::new(), None);
        }
        Ok(())
    }

    fn finish(&mut self) {
        self.pty = None;
        self.io = None;
        for s in self.streams.iter().filter(|s| !s.lagging) {
            s.outbox.data(FrameKind::Exit, s.id, Bytes::new(), None);
        }
        let exit = self.exit.clone().expect("finished after the program exited");
        self.notify(Notice::Exited(exit));
    }

    fn signal(&self, signal: i32) {
        // The program's own group, then whatever a shell runs in the foreground.
        for group in [self.foreground().filter(|g| Some(*g) != self.pid), self.pid].into_iter().flatten() {
            process::signal_group(group, signal);
        }
    }

    fn notify(&self, notice: Notice) {
        let _ = self.hub.send(Msg::Pane(self.id, notice));
    }
}

fn ended() -> ApiError {
    ApiError::new(ErrorCode::PaneExited, "the pane's program has ended")
}
