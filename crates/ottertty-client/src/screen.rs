//! `Screen`, the window's side of one pane: a terminal copy fed by a stream,
//! plus the input, scrolling and looks a window needs. Nothing here draws.

use crate::{Client, Result, client::Writer, config::CursorLook};
use anyhow::Context;
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded, unbounded};
use ottertty_proto::{
    api::{AppearanceParams, Call, Color, Empty, PaneParams, ResizeParams, StreamInfo, Target},
    frame::{Frame as WireFrame, FrameKind, Size, decode_size},
};
use ottertty_vt::{
    Appearance, Found, Frame, KeyPress, Link, LinkTo, Mark, Modifiers, Mouse, Rgb, Scroll, Select, Term,
};
use serde_json::Value;
use std::{
    net::Shutdown,
    os::unix::net::UnixStream,
    thread,
    time::{Duration, Instant},
};

/// Frames the reader thread may hold before the window has to catch up. When it
/// fills, the socket fills, and the server cuts the stream and sends a new
/// snapshot once the window has drained it. That is how a slow window falls
/// behind, and it is wanted.
const FRAMES: usize = 64;
/// The most bytes fed to the terminal in one piece, so that one large frame can't
/// spend much longer than the pump's budget.
const CHUNK: usize = 64 << 10;
/// How long a program's synchronized update may hold back the drawing.
pub const HOLD: Duration = Duration::from_millis(150);

/// What the window looks like. The server passes it on to programs.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub appearance: Appearance,
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
    /// The cursor's look, for the copy alone: the server is never told.
    pub cursor: CursorLook,
    /// The least contrast of text, for the copy as well.
    pub contrast: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Waiting for the first snapshot.
    Connecting,
    /// The stream is flowing.
    Live,
    /// The program has ended.
    Ended,
    /// The connection is gone.
    Lost,
}

/// What the reader thread sends to [`Screen::pump`].
enum Message {
    Frame(WireFrame),
    /// The stream is over: a read error or the end of the connection.
    Lost,
}

/// What the writer thread has to put on the socket.
enum Job {
    /// Bytes for the program, split into input frames by the writer.
    Input(Vec<u8>),
    /// A request whose answer the window doesn't wait for.
    Request { method: &'static str, params: Value },
}

/// One pane as a window sees it: a copy of the server's terminal, fed by a
/// stream on two threads of its own. The copy lives here, on the window's thread.
pub struct Screen {
    /// Frames that have arrived but haven't been taken in yet.
    frames: Receiver<Message>,
    /// Jobs for the writer thread. Unbounded, so no method here blocks on the socket.
    jobs: Sender<Job>,
    /// Kept only to shut the connection down on drop.
    socket: UnixStream,
    pane: String,
    look: Look,
    state: State,
    /// The terminal copy, once the first snapshot has arrived.
    term: Option<Term>,
    /// Snapshot parts waiting for their end.
    snapshot: Vec<u8>,
    /// The part of a large output frame that hasn't been fed yet.
    pending: Vec<u8>,
    /// How much of `pending` has been fed.
    fed: usize,
    /// The last drawing, so [`Screen::frame`] only rebuilds dirty rows.
    drawing: Frame,
    /// Since when a synchronized update has held back the drawing.
    held: Option<Instant>,
    /// What is searched for. A new copy has to be told again.
    find: String,
    /// The matches in view, until something changes. With very many matches
    /// asking for them takes longer than drawing.
    marks: Option<Vec<Mark>>,
}

/// An open stream that no [`Screen`] reads yet. Opening one waits for the server, which can be
/// far away, and unlike a screen it can go from one thread to another.
pub struct Stream {
    client: Client,
    id: u32,
    pane: String,
    look: Look,
}

impl Stream {
    pub fn open(mut client: Client, pane: &str, look: Look) -> Result<Self> {
        let target = Target { pane: Some(pane.into()), session: None };
        // The look goes before the stream, so the program's first question gets a true answer.
        client.call::<Empty>(Call::ServerSetAppearance(appearance(&look.appearance)))?;
        client.call::<Empty>(Call::PaneResize(ResizeParams {
            target: target.clone(),
            cols: look.cols,
            rows: look.rows,
            cell_width: Some(look.cell_width),
            cell_height: Some(look.cell_height),
        }))?;
        let info: StreamInfo = client.call(Call::PaneAttach(PaneParams { target }))?;
        Ok(Stream { client, id: info.stream, pane: pane.into(), look })
    }
}

impl Screen {
    /// Opens a stream on `pane` and starts feeding a copy of it, as [`Screen::new`] does.
    pub fn open(client: Client, pane: &str, look: Look, wake: impl Fn() + Send + Sync + 'static) -> Result<Screen> {
        Self::new(Stream::open(client, pane, look)?, wake)
    }

    /// Starts feeding a copy of the stream's pane. `wake` runs on another thread whenever
    /// there is something to [`pump`](Self::pump).
    pub fn new(stream: Stream, wake: impl Fn() + Send + Sync + 'static) -> Result<Screen> {
        let Stream { client, id: stream, pane, look } = stream;
        let (mut reader, mut writer) = client.split();
        let socket = reader.try_clone()?;
        let (frames_tx, frames) = bounded(FRAMES);
        let (jobs_tx, jobs) = unbounded();
        thread::Builder::new().name("screen-read".into()).spawn(move || {
            while let Ok(frame) = reader.frame() {
                if frames_tx.send(Message::Frame(frame)).is_err() {
                    return;
                }
                wake();
            }
            // A read error or the end of the connection becomes the last message.
            let _ = frames_tx.send(Message::Lost);
            wake();
        })?;
        thread::Builder::new().name("screen-write".into()).spawn(move || {
            while let Ok(job) = jobs.recv() {
                if write(&mut writer, stream, job).is_err() {
                    // The connection is gone; the reader thread will report it.
                    return;
                }
            }
        })?;
        Ok(Screen {
            frames,
            jobs: jobs_tx,
            socket,
            pane,
            look,
            state: State::Connecting,
            term: None,
            snapshot: vec![],
            pending: vec![],
            fed: 0,
            drawing: Frame::default(),
            held: None,
            find: String::new(),
            marks: None,
        })
    }

    /// Takes in what has arrived, for at most about `budget`. Returns true if more is waiting.
    pub fn pump(&mut self, budget: Duration) -> Result<bool> {
        let end = Instant::now() + budget;
        while Instant::now() < end {
            if !self.step()? {
                break;
            }
        }
        Ok(!self.pending.is_empty() || !self.frames.is_empty())
    }

    /// Where the stream is.
    pub fn state(&self) -> State {
        self.state
    }

    /// Updates and returns what to draw, and whether it changed since the last call.
    /// It has no rows until the first snapshot. While the program is in the middle of
    /// a synchronized update it stays as it was, for at most [`HOLD`].
    pub fn frame(&mut self) -> Result<(&Frame, bool)> {
        let changed = match &mut self.term {
            Some(term) if term.is_updating()? && self.held.get_or_insert_with(Instant::now).elapsed() < HOLD => false,
            Some(term) => {
                self.held = None;
                term.frame(&mut self.drawing)?
            }
            None => false,
        };
        if changed {
            self.marks = None;
        }
        Ok((&self.drawing, changed))
    }

    /// Whether [`frame`](Self::frame) is holding back changes. Ask for it again after [`HOLD`].
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// The terminal's title, for the title bar. Empty until the first snapshot.
    pub fn title(&self) -> String {
        self.term.as_ref().map_or_default(|term| term.title())
    }

    /// Tells the server how the window looks now. The copy's colors change at
    /// once; its size changes only when the server confirms a resize.
    pub fn set_look(&mut self, look: Look) {
        if look == self.look {
            return;
        }
        if look.appearance != self.look.appearance {
            let call = Call::ServerSetAppearance(appearance(&look.appearance));
            self.job(Job::Request { method: call.method(), params: call.params() });
        }
        let size = (look.cols, look.rows, look.cell_width, look.cell_height);
        let old = (self.look.cols, self.look.rows, self.look.cell_width, self.look.cell_height);
        if size != old {
            let call = Call::PaneResize(ResizeParams {
                target: Target { pane: Some(self.pane.clone()), session: None },
                cols: look.cols,
                rows: look.rows,
                cell_width: Some(look.cell_width),
                cell_height: Some(look.cell_height),
            });
            self.job(Job::Request { method: call.method(), params: call.params() });
        }
        if let Some(term) = self.term.as_mut() {
            // The colors change at once, before the server confirms anything.
            let _ = term.set_appearance(&look.appearance);
            let _ = term.set_default_cursor(look.cursor.shape, look.cursor.blink);
            term.set_contrast(look.contrast);
            // The window draws with the new cells already, and the mouse has to find them.
            term.set_cell_size(look.cell_width, look.cell_height);
        }
        self.look = look;
    }

    /// Presses a key, encoded the way the copy's modes expect. The view returns
    /// to the bottom. Input is dropped once the program has ended or the
    /// connection is gone.
    pub fn key(&mut self, press: &KeyPress) -> Result<()> {
        if self.over() {
            return Ok(());
        }
        let Some(term) = self.term.as_mut() else {
            // There is nothing to encode against yet.
            return Ok(());
        };
        let bytes = term.encode_key(press)?;
        self.input(bytes)
    }

    /// Types text exactly as given. The view returns to the bottom.
    pub fn text(&mut self, text: &str) -> Result<()> {
        if self.over() {
            return Ok(());
        }
        self.input(text.as_bytes().to_vec())
    }

    /// Pastes text, bracketed if the program asked for it. The view returns to
    /// the bottom.
    pub fn paste(&mut self, text: &str) -> Result<()> {
        if self.over() {
            return Ok(());
        }
        let Some(term) = self.term.as_mut() else {
            // There are no modes to paste by yet.
            return Ok(());
        };
        let bytes = term.encode_paste(text)?;
        self.input(bytes)
    }

    /// Moves the view. It works after the program has ended or the connection is gone.
    pub fn scroll(&mut self, to: Scroll) -> Result<()> {
        if let Some(term) = self.term.as_mut() {
            term.scroll(to)?;
        }
        Ok(())
    }

    /// Reports the mouse to the program, if it asked for this kind of event.
    pub fn mouse(&mut self, mouse: &Mouse) -> Result<()> {
        match &mut self.term {
            Some(term) if self.state == State::Live => {
                let bytes = term.encode_mouse(mouse)?;
                self.send(bytes);
            }
            _ => {}
        }
        Ok(())
    }

    /// Turns the wheel at a position: for the program, if it wants that, else through
    /// the history. Positive `lines` go up.
    pub fn wheel(&mut self, lines: i32, mods: Modifiers, x: f64, y: f64) -> Result<()> {
        let over = self.over();
        let Some(term) = &mut self.term else { return Ok(()) };
        match term.encode_wheel(lines, mods, x, y)? {
            Some(_) if over => {}
            Some(bytes) => self.send(bytes),
            None => term.scroll(Scroll::Lines(-(lines as isize)))?,
        }
        Ok(())
    }

    /// Selects with the mouse; see [`Term::select`].
    pub fn select(&mut self, step: Select, x: f64, y: f64) -> Result<bool> {
        Ok(match &mut self.term {
            Some(term) => term.select(step, x, y)?,
            None => false,
        })
    }

    pub fn selected_text(&self) -> Result<Option<String>> {
        Ok(match &self.term {
            Some(term) => term.selected_text()?,
            None => None,
        })
    }

    /// The links that may be meant at a position, the most likely first, without addresses of a
    /// kind that isn't safe to open.
    pub fn links_at(&self, x: f64, y: f64) -> Result<Vec<Link>> {
        let Some(term) = &self.term else { return Ok(vec![]) };
        let mut links = term.links_at(x, y)?;
        links.retain(|l| !matches!(&l.to, LinkTo::Url(url) if !is_openable(url)));
        Ok(links)
    }

    /// Searches the screen and its history for `text`; see [`Term::find`]. Empty ends it.
    pub fn find(&mut self, text: &str) -> Result<()> {
        text.clone_into(&mut self.find);
        self.marks = None;
        if let Some(term) = &mut self.term {
            term.find(text)?;
        }
        Ok(())
    }

    /// Does a part of the search. Returns true if there is more to do.
    pub fn find_step(&mut self, budget: Duration) -> Result<bool> {
        self.marks = None;
        Ok(match &mut self.term {
            Some(term) => term.find_step(budget)?,
            None => false,
        })
    }

    /// Goes to the next match; see [`Term::find_next`].
    pub fn find_next(&mut self, older: bool) -> Result<()> {
        if let Some(term) = &mut self.term {
            term.find_next(older)?;
        }
        Ok(())
    }

    pub fn found(&self) -> Result<Found> {
        Ok(match &self.term {
            Some(term) => term.found()?,
            None => Found::default(),
        })
    }

    /// The matches in view, for the last [`frame`](Self::frame). Nothing while that holds
    /// back changes, since they would be marked in the wrong places.
    pub fn marks(&mut self) -> Result<&[Mark]> {
        if self.marks.is_none() {
            self.marks = match &mut self.term {
                Some(term) if self.held.is_none() => Some(term.marks()?),
                _ => return Ok(&[]),
            };
        }
        Ok(self.marks.as_deref().unwrap_or_default())
    }

    /// Tells the program that the window gained or lost focus, if it asked.
    pub fn focus(&mut self, focused: bool) -> Result<()> {
        if let Some(term) = &self.term
            && self.state == State::Live
        {
            let bytes = term.encode_focus(focused)?;
            self.send(bytes);
        }
        Ok(())
    }

    /// Whether to ask before pasting `text`; see [`Term::is_risky_paste`].
    pub fn is_risky_paste(&self, text: &str) -> Result<bool> {
        Ok(match &self.term {
            Some(term) => term.is_risky_paste(text)?,
            None => false,
        })
    }

    /// What the program last put on the clipboard.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.term.as_mut()?.take_clipboard()
    }

    /// Whether the bell has rung since the last call.
    pub fn take_bell(&mut self) -> bool {
        self.term.as_mut().is_some_and(Term::take_bell)
    }

    /// Erases the history and asks the program to redraw, in stream order.
    pub fn clear(&mut self) {
        let call = Call::PaneClear(PaneParams { target: Target { pane: Some(self.pane.clone()), session: None } });
        self.job(Job::Request { method: call.method(), params: call.params() });
    }

    /// The terminal copy, for tests and features to come. None until the first snapshot.
    pub fn term(&self) -> Option<&Term> {
        self.term.as_ref()
    }

    /// Does one piece of work: a frame that has arrived, or a piece of a large
    /// output frame. False when nothing was done and nothing is waiting.
    fn step(&mut self) -> Result<bool> {
        if self.fed < self.pending.len() {
            let end = (self.fed + CHUNK).min(self.pending.len());
            Self::feed(&mut self.term, &self.pending[self.fed..end])?;
            self.fed = end;
            if self.fed == self.pending.len() {
                self.pending.clear();
                self.fed = 0;
            }
            return Ok(true);
        }
        match self.frames.try_recv() {
            Ok(Message::Frame(frame)) => {
                self.take(frame)?;
                Ok(true)
            }
            Ok(Message::Lost) => {
                self.settle(State::Lost);
                Ok(true)
            }
            Err(TryRecvError::Empty) => Ok(false),
            // The reader thread is gone without a last message, which shouldn't happen.
            Err(TryRecvError::Disconnected) => {
                self.settle(State::Lost);
                Ok(false)
            }
        }
    }

    /// Takes in one frame of the stream.
    fn take(&mut self, frame: WireFrame) -> Result<()> {
        match frame.kind {
            // Responses and errors answer requests this connection never made.
            FrameKind::Control => {}
            FrameKind::Snapshot => self.snapshot.extend_from_slice(&frame.payload),
            FrameKind::SnapshotEnd => self.restore()?,
            FrameKind::Output => {
                // A large frame is fed in pieces; the rest waits for the next pump.
                let end = frame.payload.len().min(CHUNK);
                Self::feed(&mut self.term, &frame.payload[..end])?;
                self.pending.extend_from_slice(&frame.payload[end..]);
                self.fed = 0;
            }
            FrameKind::Resized => {
                let Some(Size { cols, rows, cell }) = decode_size(&frame.payload) else {
                    return Err(anyhow::anyhow!("a resize frame of {} bytes", frame.payload.len()).into());
                };
                if let Some(term) = self.term.as_mut() {
                    term.follow_size(cols, rows, cell)?;
                }
            }
            FrameKind::Exit => self.settle(State::Ended),
            // The server doesn't send these on a stream.
            other => return Err(anyhow::anyhow!("the server sent a {other:?} frame").into()),
        }
        Ok(())
    }

    /// Replaces the copy with the snapshot that just arrived. The copy starts at
    /// the bottom of its history, with the window's colors.
    fn restore(&mut self) -> Result<()> {
        let bytes = std::mem::take(&mut self.snapshot);
        let mut term = Term::restore(&bytes).context("the snapshot is invalid")?;
        term.set_cell_size(self.look.cell_width, self.look.cell_height);
        // A copy never answers programs, so the reports are always empty.
        drop(term.set_appearance(&self.look.appearance)?);
        term.set_default_cursor(self.look.cursor.shape, self.look.cursor.blink)?;
        term.set_contrast(self.look.contrast);
        term.find(&self.find)?;
        self.term = Some(term);
        // `drawing` stays: a new one would hand out row versions that the window has already cached.
        self.settle(State::Live);
        Ok(())
    }

    /// Feeds program output to the copy. A copy never answers programs, so the
    /// reports are always empty.
    fn feed(term: &mut Option<Term>, bytes: &[u8]) -> Result<()> {
        if let Some(t) = term {
            drop(t.feed(bytes)?);
        }
        Ok(())
    }

    /// Moves to `state`. A loss wins over everything: the connection is gone,
    /// whatever the program did before.
    fn settle(&mut self, state: State) {
        if state == State::Lost || self.state != State::Lost {
            self.state = state;
        }
    }

    /// True once the program has ended or the connection is gone. The last
    /// contents stay readable, but input is dropped.
    fn over(&self) -> bool {
        matches!(self.state, State::Ended | State::Lost)
    }

    /// Queues a job for the writer thread. It fails only if that thread is
    /// gone, which the next pump will hear about.
    fn job(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    /// Sends bytes to the program without touching the view.
    fn send(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.job(Job::Input(bytes));
        }
    }

    /// Sends what the user typed, drops the selection and returns the view to the bottom.
    fn input(&mut self, bytes: Vec<u8>) -> Result<()> {
        if self.over() || bytes.is_empty() {
            return Ok(());
        }
        self.job(Job::Input(bytes));
        if let Some(term) = self.term.as_mut() {
            term.clear_selection()?;
            term.scroll(Scroll::Bottom)?;
        }
        Ok(())
    }
}

impl Drop for Screen {
    /// Shuts the connection down, so the reader and writer threads end by
    /// themselves. It doesn't wait for them.
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

/// Links come from programs, so only kinds that open a page or a letter are followed.
fn is_openable(url: &str) -> bool {
    let known = url
        .split_once(':')
        .is_some_and(|(scheme, _)| ["http", "https", "mailto"].iter().any(|s| scheme.eq_ignore_ascii_case(s)));
    known && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Puts one job on the socket. Fails once the connection is gone.
fn write(writer: &mut Writer, stream: u32, job: Job) -> Result<()> {
    match job {
        Job::Input(bytes) => {
            for part in bytes.chunks(CHUNK) {
                writer.frame(&WireFrame { kind: FrameKind::Input, stream, payload: part.to_vec() })?;
            }
        }
        Job::Request { method, params } => {
            writer.request(method, params)?;
        }
    }
    Ok(())
}

/// The window's colors, in the protocol's type.
fn appearance(a: &Appearance) -> AppearanceParams {
    let rgb = |c: &Rgb| Color([c.r, c.g, c.b]);
    AppearanceParams {
        foreground: rgb(&a.foreground),
        background: rgb(&a.background),
        cursor: rgb(&a.cursor),
        palette: a.palette.iter().map(rgb).collect(),
        dark: a.dark,
    }
}

#[cfg(test)]
mod tests {
    use super::is_openable;

    #[test]
    fn only_pages_and_letters_open() {
        for url in ["https://a.b/c?d=e#f", "HTTP://a.b", "mailto:a@b.c"] {
            assert!(is_openable(url), "{url}");
        }
        for url in ["file:///etc/passwd", "javascript:x", "ssh://a", "https", "", "https://a b", "https://a\nb"] {
            assert!(!is_openable(url), "{url}");
        }
    }
}
