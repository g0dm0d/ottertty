//! Owns sessions, panes and clients. Everything here is quick: slow work happens in pane threads.
use crate::{
    closed::{ClosedList, Entry, REGRET, SavedPane},
    conn::InputPermit,
    handover,
    outbox::{ClientId, Outbox, Reply},
    pane::{self, Cmd, Notice, Surroundings},
    process,
    shell::{Launch, Start},
    store::{self, Store},
    trust::is_trusted,
    update::{Door, Update},
};
use ottertty_core::{
    self as core, FindError, Id, Kind, Layout, Model, Place,
    resume::{self, Checked, Resumes},
    status::{self, Records, Report},
};
use ottertty_proto::{
    PROTOCOL_VERSION,
    api::{self, *},
};
use ottertty_vt::{Appearance, Rgb, StatusEvent};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender},
        oneshot,
    },
    time::{sleep, sleep_until, timeout},
};

/// How long a server without sessions and clients stays.
const IDLE: Duration = Duration::from_secs(10);
/// How often panes are checked for a new program in the foreground, while anyone wants events.
const LOOK: Duration = Duration::from_millis(500);
/// The shortest time between two status events of one pane.
const STATUS_PAUSE: Duration = Duration::from_millis(100);
/// How long changes wait until they are written to the disk together.
const SAVE_PAUSE: Duration = Duration::from_secs(1);
/// At a reboot everything ends at once. Panes that ended this shortly before the server still count.
const LAST_MOMENTS: Duration = Duration::from_secs(2);
/// After this long a start counts as successful.
const SETTLED: Duration = Duration::from_secs(10);
const DEFAULT_SIZE: (u16, u16) = (80, 24);
const MAX_SIZE: u16 = 2000;

pub enum Msg {
    Connected {
        outbox: Outbox,
        snapshots: bool,
        registered: oneshot::Sender<()>,
    },
    Disconnected(ClientId),
    Call {
        call: Call,
        reply: Reply,
        permit: InputPermit,
    },
    Input {
        client: ClientId,
        stream: u32,
        bytes: Vec<u8>,
        permit: InputPermit,
    },
    Pane(Id, Notice),
    Update(Update),
    /// The one that was being prepared is off.
    NoUpdate,
    Shutdown,
}

pub(crate) struct Client {
    outbox: Outbox,
    snapshots: bool,
    next_stream: u32,
    /// Streams that accept input, and their panes.
    pub(crate) streams: HashMap<u32, Id>,
    /// `Some(None)` means events of all sessions.
    events: Option<Option<Id>>,
}

pub(crate) struct Pane {
    pub(crate) handle: pane::Handle,
    pub(crate) title: String,
    /// The program in the foreground when it was last looked at.
    pub(crate) program: String,
    pub(crate) size: (u16, u16),
    pub(crate) keep_open: bool,
    pub(crate) exit: Option<ExitInfo>,
    pub(crate) records: Records,
    /// What the last event about the status said, and when it was sent.
    pub(crate) status: Option<StatusInfo>,
    pub(crate) status_sent: Option<Instant>,
    /// The status may differ from that.
    pub(crate) status_due: bool,
    /// What it was opened with. Empty for a shell.
    pub(crate) command: Vec<String>,
    pub(crate) env: BTreeMap<String, String>,
    /// Where it was when the state was last saved: nobody can ask a program that has ended.
    pub(crate) last_directory: PathBuf,
    /// Whether the user is or was asked about `command`.
    pub(crate) offered: bool,
    pub(crate) token: String,
    pub(crate) resumes: Resumes,
    /// Set once the shell has told about itself.
    pub(crate) shell: Option<Shell>,
}

pub struct Hub {
    pub(crate) tx: UnboundedSender<Msg>,
    pub(crate) socket: PathBuf,
    pub(crate) started: Instant,
    pub(crate) model: Model,
    /// The window's last appearance, given to new panes and sent to existing ones.
    pub(crate) appearance: Option<Arc<Appearance>>,
    pub(crate) appearance_params: Option<AppearanceParams>,
    pub(crate) panes: HashMap<Id, Pane>,
    pub(crate) clients: HashMap<ClientId, Client>,
    /// Pane threads that haven't ended yet, including those of closed panes.
    pub(crate) running: usize,
    pub(crate) seq: u64,
    pub(crate) stopping: bool,
    pub(crate) updating: bool,
    pub(crate) door: Door,
    /// Another server is to follow.
    pub(crate) again: Option<Option<PathBuf>>,
    pub(crate) store: Store,
    pub(crate) save_at: Option<Instant>,
    pub(crate) reopenable: ClosedList,
    /// Closed panes whose history is still on the disk.
    pub(crate) closed: Vec<(Instant, Id)>,
    /// How things were before the first of the programs that ended just now.
    pub(crate) before: Option<(Instant, store::State)>,
    pub(crate) settings: RestoreSettings,
    /// The program that the setting for the shell means. None is the user's own.
    shell: Option<String>,
    pub(crate) settled: bool,
    /// The scripts for shells, if they could be written.
    pub(crate) scripts: Option<PathBuf>,
}

/// What a shell with our script says about its commands.
#[derive(Default)]
pub(crate) struct Shell {
    pub(crate) info: ShellInfo,
    /// Where the command that runs was started.
    pub(crate) directory: PathBuf,
}

type Result<T> = std::result::Result<T, ApiError>;

impl Pane {
    /// What it takes to continue it later, with what the user typed or without.
    fn saved(&mut self, with_typed: bool, shell: Option<&str>) -> store::Pane {
        if self.handle.pid().is_some() {
            self.last_directory = self.handle.directory().into();
            // Once the shell is there, the user has said no, or the program has ended.
            if self.offered && self.handle.foreground() == self.handle.pid() && self.handle.command() != "ottertty" {
                (self.offered, self.command) = (false, vec![]);
            }
        }
        let resume = self.resumes.best(|pid| process::info(pid).map(|i| i.parent));
        let resume = resume.map(|(c, d)| store::Resume { command: c.to_vec(), directory: d.into() });
        // What the user typed is only offered, as it is not for us to repeat. A space before
        // it asks shells to forget it.
        let keep = |l: &&String| with_typed && !l.is_empty() && !l.starts_with(' ');
        let typed = self.shell.as_ref().and_then(|s| {
            Some(store::Resume {
                command: crate::shell::typed(shell, s.info.running.as_ref().filter(keep)?),
                directory: s.directory.clone(),
            })
        });
        store::Pane {
            directory: self.last_directory.clone(),
            size: self.size,
            command: self.command.clone(),
            env: self.env.clone(),
            resume: resume.or(typed),
        }
    }
}

impl Hub {
    pub fn new(tx: UnboundedSender<Msg>, socket: &Path, store: Store, door: Door) -> Self {
        let scripts = store.scripts();
        let written = crate::shell::write_scripts(&scripts);
        if let Err(e) = &written {
            tracing::warn!("can't write {}: {e}", scripts.display());
        }
        Hub {
            tx,
            socket: socket.into(),
            started: Instant::now(),
            model: Model::default(),
            appearance: None,
            appearance_params: None,
            panes: HashMap::new(),
            clients: HashMap::new(),
            running: 0,
            seq: 0,
            stopping: false,
            updating: false,
            door,
            again: None,
            store,
            save_at: None,
            reopenable: ClosedList::default(),
            closed: vec![],
            before: None,
            settings: RestoreSettings::default(),
            shell: None,
            settled: false,
            scripts: written.is_ok().then_some(scripts),
        }
    }

    /// Brings back what an earlier server saved: the layout, the history, and shells.
    pub fn restore(&mut self, state: &store::State) {
        self.model = state.model();
        self.set_settings(state.settings.clone());
        if self.store.careful {
            tracing::warn!("the last start failed, so no program is started again");
        }
        for id in self.model.sessions().iter().flat_map(core::Session::panes).collect::<Vec<_>>() {
            let Some(p) = state.panes.get(id.as_str()) else {
                tracing::warn!(pane = %id, "nothing is known about a pane, so it is gone");
                self.model.remove_pane(id);
                continue;
            };
            let history = self.store.read_history(id).unwrap_or_default();
            if let Err(e) = self.spawn_again(id, p, history, self.store.careful) {
                tracing::error!(pane = %id, "can't restore a pane: {}", e.message);
                self.model.remove_pane(id);
            }
        }
        if !self.panes.is_empty() {
            tracing::info!(panes = self.panes.len(), "restored");
        }
    }

    /// Starts a pane that ended earlier with what continues it.
    fn spawn_again(&mut self, id: Id, p: &store::Pane, history: Vec<u8>, careful: bool) -> Result<()> {
        let home = || std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_dir());
        // A program goes on where it was, or not at all.
        let resume = p.resume.as_ref().filter(|r| r.directory.is_dir() && !process::is_root());
        let (start, directory) = match resume {
            Some(r) if self.is_trusted(&r.command) && !careful => (Start::InShell(&r.command), &r.directory),
            Some(r) => (Start::Offer(&r.command), &r.directory),
            None if p.command.is_empty() => (Start::Shell, &p.directory),
            None => (Start::Offer(&p.command), &p.directory),
        };
        let directory = if directory.is_dir() { directory.clone() } else { home().unwrap_or("/".into()) };
        self.spawn(id, start, &p.env, &directory, p.size, false, Some(history))
    }

    fn is_trusted(&self, command: &[String]) -> bool {
        self.settings.resume && is_trusted(command, &self.settings.trust)
    }

    pub(crate) fn state(&mut self) -> store::State {
        let typed = self.settings.save_history;
        let panes =
            self.panes.iter_mut().map(|(id, p)| (id.to_string(), p.saved(typed, self.shell.as_deref()))).collect();
        store::State::new(&self.model, panes, self.settings.clone())
    }

    fn save(&mut self) {
        let state = self.state();
        self.store.state(&state);
        let store = &self.store;
        self.closed.retain(|(when, id)| {
            let recent = when.elapsed() <= LAST_MOMENTS;
            if !recent {
                store.forget(*id);
            }
            recent
        });
        self.save_at = (!self.closed.is_empty()).then(|| Instant::now() + LAST_MOMENTS);
    }

    fn save_soon(&mut self) {
        let soon = Instant::now() + SAVE_PAUSE;
        self.save_at = Some(self.save_at.map_or(soon, |t| t.min(soon)));
    }

    /// Returns whether another server is to follow, and from which file if not this one.
    pub async fn run(mut self, mut rx: UnboundedReceiver<Msg>) -> Option<Option<PathBuf>> {
        let mut look = tokio::time::interval(LOOK);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        while !self.stopping {
            let watched = self.clients.values().any(|c| c.events.is_some())
                || self.panes.values().any(|p| p.records.needs_check() || p.resumes.needs_check());
            let status_due = self.panes.values().any(|p| p.status_due);
            let idle = self.clients.is_empty() && self.model.sessions().is_empty();
            let patience = if self.reopenable.is_empty() { IDLE } else { REGRET };
            tokio::select! {
                Some(msg) = rx.recv() => match msg {
                    Msg::Update(u) => self.update(u, &mut rx).await,
                    msg => self.handle(msg),
                },
                _ = look.tick(), if watched => self.look_at_programs(),
                _ = sleep(STATUS_PAUSE), if status_due => self.send_statuses(),
                _ = sleep_until((self.started + SETTLED).into()), if !self.settled => {
                    self.settled = true;
                    self.store.started();
                }
                _ = sleep_until(self.save_at.unwrap_or_else(Instant::now).into()), if self.save_at.is_some() => {
                    self.save();
                }
                _ = sleep(patience), if idle => {
                    tracing::info!("nothing to do");
                    break;
                }
            }
        }
        // Nothing is being closed for good, so nobody should hear that.
        self.clients.values_mut().for_each(|c| c.events = None);
        // What the programs write while they end is not worth keeping.
        let before = self.before.take().filter(|(when, _)| when.elapsed() <= LAST_MOMENTS);
        let last = before.map_or_else(|| self.state(), |(_, state)| state);
        self.store.state(&last);
        self.panes.values().for_each(|p| p.handle.send(Cmd::LastSave));
        // End every program before the process goes away.
        for id in self.panes.keys().copied().collect::<Vec<_>>() {
            self.close_pane(id, false);
        }
        let _ = timeout(Duration::from_secs(4), async {
            while self.running > 0 {
                match rx.recv().await {
                    Some(Msg::Pane(_, Notice::Gone)) => self.running -= 1,
                    Some(_) => {}
                    None => return,
                }
            }
        })
        .await;
        self.store.started();
        let store = self.store.clone();
        let _ = tokio::task::spawn_blocking(move || store.finish()).await;
        self.clients.values().for_each(|c| c.outbox.close());
        self.again
    }

    /// The system doesn't tell when a shell starts a program, so this has to look.
    fn look_at_programs(&mut self) {
        let mut changed = vec![];
        for (id, pane) in self.panes.iter_mut().filter(|(_, p)| p.exit.is_none()) {
            let now = pane.handle.command();
            if now != pane.program {
                pane.program.clone_from(&now);
                changed.push((*id, now));
            }
        }
        let mut resumes_changed = false;
        for pane in self.panes.values_mut().filter(|p| p.resumes.needs_check()) {
            let job = pane.handle.foreground().filter(|g| Some(*g) != pane.handle.pid());
            resumes_changed |= pane.resumes.check(|pid| process::info(pid).map(|i| i.started), job);
        }
        if resumes_changed {
            self.save_soon();
        }
        for (id, pane) in &mut self.panes {
            if pane.records.check_groups(process::group_exists) {
                tracing::debug!(%id, "a program that reported a status is gone");
                pane.status_due = true;
            }
        }
        self.send_statuses();
        for (id, command) in changed {
            if let Some(session) = self.model.session_of(id).map(|s| s.id) {
                self.emit(session, EventKind::PaneProgramChanged { pane: id.to_string(), command });
            }
        }
    }

    /// Announces statuses that have changed, except those announced a moment ago.
    fn send_statuses(&mut self) {
        let mut changed = vec![];
        for (id, p) in self.panes.iter_mut().filter(|(_, p)| p.status_due) {
            if p.status_sent.is_some_and(|t| t.elapsed() < STATUS_PAUSE) {
                continue;
            }
            p.status_due = false;
            let now = p.records.most_urgent().map(status_info);
            if now != p.status {
                p.status.clone_from(&now);
                p.status_sent = Some(Instant::now());
                changed.push((*id, now));
            }
        }
        for (id, status) in changed {
            if let Some(session) = self.model.session_of(id).map(|s| s.id) {
                self.emit(session, EventKind::PaneStatusChanged { pane: id.to_string(), status });
            }
        }
    }

    /// Changes the statuses of a pane, if it's still there.
    fn change_status(&mut self, id: Id, change: impl FnOnce(&mut Records) -> bool) {
        if let Some(p) = self.panes.get_mut(&id)
            && change(&mut p.records)
        {
            p.status_due = true;
            self.send_statuses();
        }
    }

    fn report(&mut self, p: ReportParams) -> Result<Empty> {
        let id = self.find_pane(&p.target)?;
        let report = match p.state {
            None => Report::Clear(p.id),
            Some(state) => Report::Set(status::Record {
                id: p.id,
                state: match state {
                    State::Idle => status::State::Idle,
                    State::Working => status::State::Working,
                    State::Done => status::State::Done,
                    State::Error => status::State::Error,
                    State::Blocked => status::State::Blocked,
                },
                need: p.kind.map(|k| match k {
                    BlockedKind::Permission => status::Need::Permission,
                    BlockedKind::Question => status::Need::Question,
                    BlockedKind::Auth => status::Need::Auth,
                }),
                progress: p.progress,
                app: p.app,
                title: p.title,
                message: p.message,
            }),
        };
        let report = report.check().map_err(|e| invalid(e.to_string()))?;
        let pane = self.panes.get(&id).ok_or_else(|| gone(id))?;
        // Typed at a prompt, the reporting command itself is in the foreground.
        let group = pane.handle.foreground().filter(|g| Some(*g) != p.caller_group).or(pane.handle.pid());
        self.change_status(id, |r| r.apply(report, group));
        Ok(Empty {})
    }

    pub(crate) fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Connected { outbox, snapshots, registered } => {
                let client = Client { outbox, snapshots, next_stream: 1, streams: HashMap::new(), events: None };
                self.clients.insert(client.outbox.client, client);
                let _ = registered.send(());
            }
            Msg::Disconnected(id) => {
                if self.clients.remove(&id).is_some() {
                    self.panes.values().for_each(|p| p.handle.send(Cmd::Drop(id)));
                }
            }
            Msg::Input { client, stream, bytes, permit } => {
                // A stream may close while input is on its way, so an unknown one is not an error.
                let pane = self.clients.get(&client).and_then(|c| c.streams.get(&stream));
                if let Some(p) = pane.and_then(|p| self.panes.get(p)) {
                    p.handle.send(Cmd::Write { bytes, permit, reply: None });
                }
            }
            Msg::Pane(id, notice) => self.notice(id, notice),
            Msg::Shutdown => self.stopping = true,
            Msg::NoUpdate => self.updating = false,
            Msg::Update(_) => unreachable!("only one at a time, and the loop takes it"),
            Msg::Call { call, reply, permit } => self.call(call, reply, permit),
        }
    }

    fn notice(&mut self, id: Id, notice: Notice) {
        if matches!(notice, Notice::Gone) {
            self.running -= 1;
            // Normally removed already. A pane whose thread failed goes here.
            self.close_pane(id, false);
            return self.keep_history(id, None);
        }
        if let Notice::History(text) = notice {
            return self.keep_history(id, Some(text));
        }
        if let Notice::Status(events) = notice {
            let (resumes, events): (Vec<_>, Vec<_>) =
                events.into_iter().partition(|e| matches!(e, StatusEvent::Resume(_)));
            for r in resumes {
                if let StatusEvent::Resume(body) = r {
                    self.resume_report(id, &body);
                }
            }
            self.shell_reports(id, &events);
            let Some(pane) = self.panes.get(&id) else { return };
            let group = pane.handle.foreground();
            // Some agents mark up their own screen like a shell does. That ends nothing.
            let shell = group == pane.handle.pid();
            return self.change_status(id, |r| {
                let mut changed = false;
                for event in events {
                    changed |= match event {
                        StatusEvent::Prompt => shell && r.ended(),
                        StatusEvent::Resume(_) | StatusEvent::CommandStart(_) | StatusEvent::CommandEnd(..) => false,
                        // libghostty has checked it already, but doesn't clean the texts.
                        StatusEvent::Report(report) => report.check().is_ok_and(|report| r.apply(report, group)),
                    };
                }
                changed
            });
        }
        let Some(pane) = self.panes.get_mut(&id) else { return };
        let name = id.to_string();
        let kind = match notice {
            Notice::Title(title) => {
                pane.title.clone_from(&title);
                EventKind::PaneTitleChanged { pane: name, title }
            }
            Notice::Directory(directory) => {
                pane.handle.reported_directory(directory.clone());
                pane.last_directory = directory.clone().into();
                EventKind::PaneDirectoryChanged { pane: name, directory }
            }
            Notice::Exited(exit) => {
                pane.exit = Some(exit.clone());
                pane.handle.exited();
                EventKind::PaneExited { pane: name, exit }
            }
            Notice::Saved => return self.save_soon(),
            Notice::Gone | Notice::Status(_) | Notice::History(_) => unreachable!("handled above"),
        };
        let exited = matches!(kind, EventKind::PaneExited { .. });
        let keep = pane.keep_open;
        if let Some(session) = self.model.session_of(id).map(|s| s.id) {
            self.emit(session, kind);
        }
        if exited && !keep {
            if self.before.as_ref().is_none_or(|(when, _)| when.elapsed() > LAST_MOMENTS) {
                self.before = Some((Instant::now(), self.state()));
            }
            // Ctrl+D is an easy mistake. A command that has ended has done its work.
            if self.panes.get(&id).is_some_and(|p| p.command.is_empty()) {
                self.remember(self.model.remember_pane(id));
            }
            self.close_pane(id, false);
        } else if exited {
            self.change_status(id, Records::ended);
        }
    }

    /// The pane's shell said that a command starts or has ended. Only our scripts know the
    /// token, so nothing that a program prints can look like that.
    fn shell_reports(&mut self, id: Id, events: &[StatusEvent]) {
        let Some(session) = self.model.session_of(id).map(|s| s.id) else { return };
        for event in events {
            let Some(p) = self.panes.get_mut(&id) else { return };
            let pane = id.to_string();
            let kind = match event {
                StatusEvent::CommandStart(said) => {
                    let said = String::from_utf8_lossy(said);
                    let Some(line) = said.strip_prefix(&p.token).and_then(|l| l.strip_prefix(' ')) else { continue };
                    let shell = p.shell.get_or_insert_default();
                    shell.info.running = Some(line.to_owned());
                    shell.directory = p.handle.directory().into();
                    EventKind::PaneCommandStarted { pane, command: line.to_owned() }
                }
                StatusEvent::CommandEnd(code, said) if *said == p.token.as_bytes() => {
                    // The question whether to run something again has been answered.
                    if std::mem::take(&mut p.offered) {
                        p.command.clear();
                    }
                    let shell = p.shell.get_or_insert_default();
                    if shell.info.running.take().is_none() {
                        continue;
                    }
                    shell.info.exit = *code;
                    EventKind::PaneCommandEnded { pane, exit: *code }
                }
                _ => continue,
            };
            self.emit(session, kind);
        }
    }

    /// A program said how to start it again, with OSC 7577.
    fn resume_report(&mut self, id: Id, body: &[u8]) {
        let Some(pane) = self.panes.get_mut(&id) else { return };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let shell = pane.handle.pid();
        // A process of ours, in this pane.
        let owner = |pid: i32| {
            let i = process::info(pid)?;
            let ours = process::info(std::process::id() as i32)?.user == i.user;
            (ours && process::ancestors(pid).any(|p| Some(p) == shell)).then_some(i)
        };
        let (pid, time, set) = match resume::check(body, &pane.token, now) {
            Checked::Ignored(why) => return tracing::debug!(%id, "a resume report is ignored: {why}"),
            Checked::Rejected { pid, why } => {
                tracing::warn!(%id, "a resume report is rejected: {why}");
                pid.into_iter().for_each(|pid| pane.resumes.clear(pid));
                return self.save_soon();
            }
            Checked::Set { pid, time, command, directory } => (pid, time, Some((command, directory))),
            Checked::Clear { pid, time } => (pid, time, None),
        };
        if pane.resumes.is_late(pid, time) {
            return;
        }
        match (set, owner(pid)) {
            (Some((command, directory)), Some(o)) => {
                let here = || process::directory(pid).unwrap_or_else(|| pane.handle.directory().into());
                let directory = directory.unwrap_or_else(here);
                pane.resumes.set(pid, o.started, command, directory, true);
            }
            _ => pane.resumes.clear(pid),
        }
        self.save_soon();
    }

    /// The same, said by a hook of the program.
    fn report_resume(&mut self, p: ReportResumeParams) -> Result<Empty> {
        const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish"];
        let id = self.find_pane(&p.target)?;
        let pane = self.panes.get_mut(&id).ok_or_else(|| gone(id))?;
        if !p.command.first().is_some_and(|c| resume::is_program(c)) || !Path::new(&p.directory).is_absolute() {
            return Err(invalid("a command and an absolute directory are needed"));
        }
        if p.command.iter().any(|w| w.chars().any(char::is_control)) {
            return Err(invalid("the command contains control characters"));
        }
        let is_shell = |pid: &i32| process::name(*pid).is_some_and(|n| SHELLS.contains(&n.trim_start_matches('-')));
        let job = pane.handle.foreground();
        // From the program up to the pane's job there must be no shell: otherwise something else
        // is in the foreground, and the program is only a tool of it.
        let mut up = process::ancestors(p.caller).skip(1).skip_while(is_shell);
        let program = up.next();
        let direct = program.into_iter().chain(up).take_while(|p| !is_shell(p)).any(|p| Some(p) == job);
        let Some((pid, info)) = job.filter(|_| direct).and_then(|j| Some((j, process::info(j)?))) else {
            return Err(invalid("the caller does not belong to the program in the foreground"));
        };
        pane.resumes.set(pid, info.started, p.command, p.directory.into(), false);
        self.save_soon();
        Ok(Empty {})
    }

    fn set_restore(&mut self, s: RestoreSettings) -> Empty {
        self.store.keep_history(s.save_history);
        if !s.save_history {
            self.panes.keys().for_each(|id| self.store.forget(*id));
        }
        self.set_settings(s);
        self.save_soon();
        Empty {}
    }

    /// What of the settings only counts for new panes.
    pub(crate) fn set_settings(&mut self, s: RestoreSettings) {
        self.shell = s.shell.as_deref().and_then(crate::shell::find_shell);
        if let (Some(name), None) = (&s.shell, &self.shell) {
            tracing::warn!("there is no shell {name:?}, so new panes get the user's own");
        }
        ottertty_vt::set_scrollback(s.scrollback.map_or(ottertty_vt::SCROLLBACK, |mb| (mb as usize) << 20));
        self.settings = s;
    }

    fn emit(&mut self, session: Id, kind: EventKind) {
        self.save_soon();
        self.seq += 1;
        let event = Event { seq: self.seq, session: session.to_string(), kind };
        for c in self.clients.values() {
            if c.events.is_some_and(|only| only.is_none_or(|s| s == session)) {
                c.outbox.event(&event);
            }
        }
    }

    /// Notes what is about to be closed, so it can be opened again.
    fn remember(&mut self, closed: Option<core::Closed>) {
        let Some(closed) = closed else { return };
        let typed = self.settings.save_history;
        let mut panes = vec![];
        for id in closed.panes() {
            let Some(p) = self.panes.get_mut(&id) else { return };
            let (pane, title, program) = (p.saved(typed, self.shell.as_deref()), p.title.clone(), p.handle.command());
            panes.push(SavedPane { id, pane, title, program, history: None });
        }
        self.reopenable.add(closed, panes);
    }

    /// Closes what the user is done with. If everything in it had ended already, that is all.
    fn close(&mut self, closed: Option<core::Closed>) {
        let panes = closed.as_ref().map(core::Closed::panes).unwrap_or_default();
        self.before = None;
        let keep = panes.iter().any(|p| self.panes.get(p).is_some_and(|p| p.exit.is_none()));
        if keep {
            self.remember(closed);
        }
        panes.into_iter().for_each(|p| self.close_pane(p, keep));
    }

    /// Takes in the history of a closed pane, and does the reopening that waited for it.
    fn keep_history(&mut self, pane: Id, text: Option<Vec<u8>>) {
        if let Some(mut entry) = self.reopenable.history(pane, text)
            && let Some(reply) = entry.waiting.take()
        {
            reply.send(self.reopen(entry));
        }
    }

    fn reopen(&mut self, mut entry: Entry) -> Result<PanePlace> {
        let ids: Vec<Id> = entry.panes.iter().map(|_| Id::new(Kind::Pane)).collect();
        for (i, id) in ids.iter().enumerate() {
            let p = &entry.panes[i];
            if let Err(e) = self.spawn_again(*id, &p.pane, p.history.clone().unwrap_or_default(), false) {
                ids[..i].iter().for_each(|id| self.close_pane(*id, false));
                self.reopenable.put_back(entry);
                return Err(e);
            }
        }
        for (p, id) in entry.panes.iter().zip(&ids) {
            entry.place.rename(p.id, *id);
            self.reopenable.rename(p.id, *id);
        }
        let (session, label, focused) = (entry.place.session, entry.place.label.clone(), entry.place.focused());
        if self.model.reopen(entry.place) {
            self.emit(session, EventKind::SessionCreated { label });
        }
        for id in ids {
            self.emit(session, EventKind::PaneCreated { pane: id.to_string() });
        }
        self.layout_changed(focused);
        Ok(self.place(focused))
    }

    fn close_pane(&mut self, id: Id, keep: bool) {
        let Some(pane) = self.panes.remove(&id) else { return };
        pane.handle.send(Cmd::Close { keep });
        self.closed.push((Instant::now(), id));
        for c in self.clients.values_mut() {
            c.streams.retain(|_, p| *p != id);
        }
        if let Some(removed) = self.model.remove_pane(id) {
            self.emit(removed.session, EventKind::PaneClosed { pane: id.to_string() });
            let session = if removed.session_closed { EventKind::SessionClosed } else { EventKind::LayoutChanged };
            self.emit(removed.session, session);
        }
    }

    fn call(&mut self, call: Call, reply: Reply, permit: InputPermit) {
        let client = reply.outbox.client;
        match call {
            Call::ServerStatus(_) => reply.ok(&self.status()),
            Call::ServerUpdate(p) => self.prepare_update(p.program, reply),
            Call::ServerStop(p) => {
                let n = self.model.sessions().len();
                if n > 0 && !p.force {
                    let text = format!(
                        "{n} session(s) still exist; with force their programs end, and the next start restores the rest"
                    );
                    return reply.err(ApiError::new(ErrorCode::HasSessions, text));
                }
                self.stopping = true;
                self.again = p.restart.then_some(p.program.map(PathBuf::from));
                reply.ok(&Empty {});
            }
            Call::ServerSetAppearance(p) => {
                if let Err(e) = to_appearance(&p) {
                    return reply.err(e);
                }
                self.set_appearance(p);
                reply.ok(&Empty {});
            }
            Call::ServerSetRestore(p) => reply.ok(&self.set_restore(p)),
            Call::SessionCreate(p) => reply.send(self.create(p)),
            Call::SessionList(_) => {
                let sessions = self.model.sessions().iter().map(|s| self.describe(s)).collect();
                reply.ok(&api::SessionList { sessions });
            }
            Call::SessionGet(p) => reply.send(self.find_session(&p.session).map(|s| self.describe(s))),
            Call::SessionRename(p) => reply.send(self.rename(p)),
            Call::SessionClose(p) => {
                let session = match self.find_session(&p.session) {
                    Ok(s) => s.id,
                    Err(e) => return reply.err(e),
                };
                self.close(self.model.remember_session(session));
                reply.ok(&Empty {});
            }
            Call::TabCreate(p) => reply.send(self.create_tab(p)),
            Call::TabRename(p) => reply.send(self.change_tab(&p.tab, |m, tab| {
                m.rename_tab(tab, check_label(p.label)?);
                Ok(())
            })),
            Call::TabMove(p) => reply.send(self.change_tab(&p.tab, |m, tab| {
                m.move_tab(tab, p.index);
                Ok(())
            })),
            Call::LayoutSetWeights(p) => reply.send(self.change_tab(&p.tab, |m, tab| {
                let done = m.set_weights(tab, &p.path, &p.weights);
                done.then_some(()).ok_or_else(|| invalid("no split here has this path and number of children"))
            })),
            Call::TabClose(p) => {
                let tab = match self.model.find_tab(&p.tab) {
                    Ok(tab) => tab,
                    Err(e) => return reply.err(find_error(e)),
                };
                self.close(self.model.remember_tab(tab));
                reply.ok(&Empty {});
            }
            Call::PaneGet(p) => reply.send(self.find_pane(&p.target).map(|pane| self.place(pane))),
            Call::PaneSplit(p) => reply.send(self.split(p)),
            Call::PaneMove(p) => reply.send(self.move_pane(p)),
            Call::PaneSwap(p) => reply.send(self.swap(p)),
            Call::PaneTurn(p) => reply.send(self.find_pane(&p.target).and_then(|pane| {
                if !self.model.turn(pane) {
                    return Err(invalid("the tab has no split to turn"));
                }
                self.layout_changed(pane);
                Ok(Empty {})
            })),
            Call::PaneGrow(p) => reply.send(self.grow(p)),
            Call::PaneFocus(p) => reply.send(self.find_pane(&p.target).map(|pane| {
                let layout = self.model.tab_of(pane).map(|t| &t.layout);
                let next = p.side.and_then(|s| layout?.neighbor(pane, side(s))).unwrap_or(pane);
                self.focus(next);
                self.place(next)
            })),
            Call::PaneZoom(p) => reply.send(self.find_pane(&p.target).and_then(|pane| {
                if !self.model.zoom(pane, p.zoomed) {
                    return Err(invalid("a floating pane has a place of its own; use pane.place_floating"));
                }
                self.layout_changed(pane);
                Ok(Empty {})
            })),
            Call::PaneFloat(p) => reply.send(self.float(p)),
            Call::PanePlaceFloating(p) => reply.send(self.find_pane(&p.target).and_then(|pane| {
                if !self.model.place_float(pane, spot(p.spot)) {
                    return Err(invalid("this pane does not float"));
                }
                self.layout_changed(pane);
                Ok(Empty {})
            })),
            Call::PaneReport(p) => reply.send(self.report(p)),
            Call::PaneReportResume(p) => reply.send(self.report_resume(p)),
            Call::PaneSeen(p) => reply.send(self.find_pane(&p.target).map(|id| {
                self.change_status(id, |r| r.seen(process::group_exists));
                Empty {}
            })),
            Call::PaneWrite(p) => {
                self.pane_cmd(&p.target, reply, |r| Cmd::Write { bytes: p.text.into_bytes(), permit, reply: Some(r) })
            }
            Call::PaneSendKey(p) => {
                // All keys are checked before any is pressed.
                let keys = p.keys.iter().map(|k| ottertty_vt::parse_key(k)).collect::<std::result::Result<_, _>>();
                match keys {
                    Ok(keys) => self.pane_cmd(&p.target, reply, |reply| Cmd::Keys { keys, permit, reply }),
                    Err(e) => reply.err(invalid(e.to_string())),
                }
            }
            Call::PaneRunLine(p) => self.run_line(&p, None, reply, permit),
            Call::PaneRunLineWait(p) => {
                let stream = self.next_stream(client);
                self.run_line(&p, Some(stream), reply, permit);
            }
            Call::PaneSearch(p) if p.text.is_empty() => reply.err(invalid("no text to look for")),
            Call::PaneSearch(p) => {
                self.pane_cmd(&p.target, reply, |reply| Cmd::Search { text: p.text, limit: p.limit, reply });
            }
            Call::PaneFindFile(p) => {
                match self.find_pane(&p.target).and_then(|id| self.panes.get(&id).ok_or_else(|| gone(id))) {
                    Ok(pane) => {
                        let directory = pane.handle.directory();
                        // The disk can be slow, such as one in the network.
                        tokio::task::spawn_blocking(move || {
                            let home = std::env::var_os("HOME").map(PathBuf::from);
                            let file = crate::paths::find_file(Path::new(&directory), home.as_deref(), &p.paths);
                            reply.ok(&FindFileResult { file });
                        });
                    }
                    Err(e) => reply.err(e),
                }
            }
            Call::PaneCapture(p) => {
                let stream = self.next_stream(client);
                self.pane_cmd(&p.target, reply, |reply| Cmd::Capture {
                    format: p.format,
                    unwrap: p.unwrap,
                    stream,
                    reply,
                });
            }
            Call::PaneResize(p) => {
                if let Err(e) = check_size(p.cols, p.rows) {
                    return reply.err(e);
                }
                let cell = match (p.cell_width, p.cell_height) {
                    (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
                    (None, None) => None,
                    _ => return reply.err(invalid("cell width and height must both be set, and not zero")),
                };
                if let Ok(id) = self.find_pane(&p.target)
                    && let Some(pane) = self.panes.get_mut(&id)
                {
                    pane.size = (p.cols, p.rows);
                }
                self.pane_cmd(&p.target, reply, |reply| Cmd::Resize { cols: p.cols, rows: p.rows, cell, reply });
            }
            Call::PaneClear(p) => self.pane_cmd(&p.target, reply, |reply| Cmd::Clear { reply }),
            Call::PaneAttach(p) => {
                if !self.clients.get(&client).is_some_and(|c| c.snapshots) {
                    let text = "client and server use different snapshot formats: update the older one";
                    return reply.err(ApiError::new(ErrorCode::Unsupported, text));
                }
                match self.open_stream(client, &p.target) {
                    Ok((stream, pane)) => {
                        // Whoever attaches is about to look at the session.
                        if let Some(id) = self.model.session_of(pane).map(|s| s.id) {
                            self.model.touch(id);
                        }
                        self.pane_cmd(&p.target, reply, |reply| Cmd::Attach { stream, reply })
                    }
                    Err(e) => reply.err(e),
                }
            }
            Call::PaneOpenInput(p) => {
                let opened = self.open_stream(client, &p.target);
                reply.send(opened.map(|(stream, pane)| StreamInfo { stream, pane: pane.to_string(), cut: false }));
            }
            Call::PaneDetach(p) => {
                let pane = self.clients.get_mut(&client).and_then(|c| c.streams.remove(&p.stream));
                if let Some(pane) = pane.and_then(|id| self.panes.get(&id)) {
                    pane.handle.send(Cmd::Detach { client, stream: p.stream });
                }
                reply.ok(&Empty {});
            }
            Call::PaneProcess(p) => reply.send(self.process(&p.target)),
            Call::PaneClose(p) => reply.send(self.find_pane(&p.target).map(|id| {
                self.close(self.model.remember_pane(id));
                Empty {}
            })),
            Call::ClosedList(_) => reply.ok(&ClosedInfos { closed: self.reopenable.list() }),
            Call::ClosedReopen(p) => {
                let Some(entry) = self.reopenable.find(p.id.as_deref()) else {
                    let text =
                        p.id.map_or("nothing was closed lately".into(), |id| format!("nothing closed has the ID {id}"));
                    return reply.err(ApiError::new(ErrorCode::NotFound, text));
                };
                if !entry.is_complete() {
                    entry.waiting = Some(reply);
                    return;
                }
                let id = entry.id;
                let entry = self.reopenable.take(id).expect("just found");
                reply.send(self.reopen(entry));
            }
            Call::EventsSubscribe(p) => {
                let only = match p.session.map(|s| self.find_session(&s).map(|s| s.id)).transpose() {
                    Ok(only) => only,
                    Err(e) => return reply.err(e),
                };
                reply.ok(&Subscribed { seq: self.seq });
                if let Some(c) = self.clients.get_mut(&client) {
                    c.events = Some(only);
                }
            }
            Call::ApiList(_) => {
                let summary = |m: &Method| MethodSummary { name: m.name.into(), description: m.description.into() };
                reply.ok(&MethodList { methods: METHODS.iter().map(summary).collect() });
            }
            Call::ApiDescribe(p) => {
                let method = METHODS.iter().find(|m| m.name == p.method);
                let unknown = || ApiError::new(ErrorCode::NotFound, format!("unknown method: {}", p.method));
                reply.send(method.map(Method::describe).ok_or_else(unknown));
            }
        }
    }

    fn status(&self) -> api::ServerStatus {
        api::ServerStatus {
            version: crate::VERSION.into(),
            protocol: PROTOCOL_VERSION,
            pid: std::process::id(),
            socket: self.socket.to_string_lossy().into_owned(),
            uptime_seconds: self.started.elapsed().as_secs(),
            sessions: self.model.sessions().len(),
            clients: self.clients.len(),
            build: crate::BUILD.into(),
        }
    }

    fn create(&mut self, p: CreateParams) -> Result<SessionInfo> {
        let label = check_label(p.label)?;
        let size = (p.cols.unwrap_or(DEFAULT_SIZE.0), p.rows.unwrap_or(DEFAULT_SIZE.1));
        check_size(size.0, size.1)?;
        let home = || std::env::var_os("HOME").map_or("/".into(), PathBuf::from);
        let directory = p.directory.map_or_else(home, PathBuf::from);
        let program =
            Program { directory: None, env: p.env, command: p.command, in_shell: p.in_shell, keep_open: p.keep_open };
        check_program(&program, &directory)?;

        let session = self.model.create(label.clone());
        let (id, pane) = (session.id, session.active_pane());
        if let Err(e) = self.start(pane, &program, &directory, size) {
            self.model.remove_pane(pane);
            return Err(e);
        }
        self.emit(id, EventKind::SessionCreated { label });
        self.emit(id, EventKind::PaneCreated { pane: pane.to_string() });
        Ok(self.describe(self.model.session(id).expect("just created")))
    }

    /// Starts a program for a pane that the model has, or will have if this works.
    fn start(&mut self, pane: Id, p: &Program, directory: &Path, size: (u16, u16)) -> Result<()> {
        let start = match (p.command.is_empty(), p.in_shell) {
            (true, _) => Start::Shell,
            (false, true) => Start::InShell(&p.command),
            (false, false) => Start::Command(&p.command),
        };
        self.spawn(pane, start, &p.env, directory, size, p.keep_open, None)
    }

    #[expect(clippy::too_many_arguments, reason = "two callers")]
    fn spawn(
        &mut self,
        pane: Id,
        start: Start,
        env: &BTreeMap<String, String>,
        directory: &Path,
        size: (u16, u16),
        keep_open: bool,
        history: Option<Vec<u8>>,
    ) -> Result<()> {
        let token = resume::token();
        let scripts = self.scripts.as_deref().filter(|_| self.settings.shell_integration);
        let launch = Launch {
            start,
            directory,
            env,
            pane: pane.as_str(),
            socket: &self.socket,
            token: &token,
            scripts,
            shell: self.shell.as_deref(),
        };
        let handle = pane::spawn(&launch, self.surroundings(pane, size, keep_open), history)
            .map_err(|e| ApiError::new(ErrorCode::SpawnFailed, format!("can't start the program: {e:#}")))?;
        self.running += 1;
        let (program, title) = (handle.command(), String::new());
        let mut resumes = Resumes::default();
        if let Start::InShell(c) = start {
            resumes.start(c.to_vec(), directory.into());
        }
        let new = Pane {
            handle,
            title,
            program,
            size,
            keep_open,
            exit: None,
            records: Records::default(),
            status: None,
            status_sent: None,
            status_due: false,
            command: match start {
                Start::Shell | Start::InShell(_) => vec![],
                Start::Command(c) | Start::Offer(c) => c.to_vec(),
            },
            env: env.clone(),
            last_directory: directory.into(),
            offered: matches!(start, Start::Offer(_)),
            token,
            resumes,
            shell: None,
        };
        self.panes.insert(pane, new);
        Ok(())
    }

    fn surroundings(&self, id: Id, size: (u16, u16), keep_open: bool) -> Surroundings {
        let (appearance, store, hub) = (self.appearance.clone(), self.store.clone(), self.tx.clone());
        Surroundings { id, size, appearance, keep_open, store, hub }
    }

    pub(crate) fn take_over_pane(&mut self, id: Id, p: handover::Pane, saved: store::Pane) -> anyhow::Result<()> {
        let pty = p.pty.map(handover::receive).transpose()?;
        let around = self.surroundings(id, saved.size, p.keep_open);
        let title = p.screen.title.clone();
        let handle = pane::take_over(around, p.pid, pty, p.exit.clone(), p.screen, p.shown)?;
        self.running += 1;
        let pane = Pane {
            handle,
            title,
            program: p.program,
            size: saved.size,
            keep_open: p.keep_open,
            exit: p.exit,
            status: p.records.most_urgent().map(status_info),
            records: p.records,
            status_sent: None,
            status_due: false,
            command: saved.command,
            env: saved.env,
            last_directory: saved.directory,
            offered: p.offered,
            token: p.token,
            resumes: p.resumes,
            shell: p.shell.map(|(info, directory)| Shell { info, directory }),
        };
        self.panes.insert(id, pane);
        Ok(())
    }

    /// The parameters must have been checked.
    pub(crate) fn set_appearance(&mut self, p: AppearanceParams) {
        let Ok(appearance) = to_appearance(&p) else { return };
        let appearance = Arc::new(appearance);
        for pane in self.panes.values() {
            pane.handle.send(Cmd::Appearance(appearance.clone()));
        }
        (self.appearance, self.appearance_params) = (Some(appearance), Some(p));
    }

    /// Starts a program for a new pane that belongs near `from`: by default in its
    /// directory, and in its size until a window has fitted it.
    fn spawn_near(&mut self, from: Id, p: &Program) -> Result<Id> {
        let near = self.panes.get(&from).ok_or_else(|| gone(from))?;
        let mut directory = p.directory.clone().map_or_else(|| near.handle.directory().into(), PathBuf::from);
        if p.directory.is_none() && !directory.is_dir() {
            // It was deleted under the other program.
            directory = "/".into();
        }
        check_program(p, &directory)?;
        let (pane, size) = (Id::new(Kind::Pane), near.size);
        self.start(pane, p, &directory, size)?;
        Ok(pane)
    }

    fn create_tab(&mut self, p: CreateTabParams) -> Result<PanePlace> {
        let label = check_label(p.label)?;
        let session = self.find_session(&p.session)?;
        let (id, from) = (session.id, session.active_pane());
        let pane = self.spawn_near(from, &p.program)?;
        let tab = self.model.add_tab(id, pane).expect("the session was just found");
        self.model.rename_tab(tab, label);
        Ok(self.added(pane, p.focus))
    }

    fn split(&mut self, p: SplitParams) -> Result<PanePlace> {
        let at = self.find_pane(&p.target)?;
        let pane = self.spawn_near(at, &p.program)?;
        self.model.split(at, side(p.side), pane);
        Ok(self.added(pane, p.focus))
    }

    fn float(&mut self, p: FloatParams) -> Result<PanePlace> {
        let at = self.find_pane(&p.target)?;
        let tab = self.model.tab_of(at).ok_or_else(|| gone(at))?;
        let same = |id: &Id| self.panes.get(id).is_some_and(|q| q.command == p.program.command);
        // Without a command, the one on screen is the one used last.
        let wanted = |id: &Id| p.program.command.is_empty() || same(id);
        let found = tab.floats.iter().rev().map(|f| f.pane).find(wanted).filter(|_| !p.new);
        let on = p.shown.unwrap_or(found.is_none() || tab.floating != found);
        match found {
            Some(pane) => {
                self.model.show_float(pane, on);
                self.layout_changed(pane);
                Ok(self.place(pane))
            }
            None if !on => Err(invalid("the tab has no such floating pane")),
            None => {
                let pane = self.spawn_near(at, &p.program)?;
                self.model.add_float(at, pane);
                self.model.show_float(pane, true);
                Ok(self.added(pane, false))
            }
        }
    }

    /// Announces a new pane.
    fn added(&mut self, pane: Id, focus: bool) -> PanePlace {
        if focus {
            self.model.focus(pane);
        }
        if let Some(session) = self.model.session_of(pane).map(|s| s.id) {
            self.emit(session, EventKind::PaneCreated { pane: pane.to_string() });
        }
        self.layout_changed(pane);
        self.place(pane)
    }

    fn move_pane(&mut self, p: MovePaneParams) -> Result<PanePlace> {
        let pane = self.find_pane(&p.target)?;
        let to = match (&p.beside, p.side, &p.new_tab_in) {
            (Some(at), Some(s), None) => Place::Beside(self.model.find_pane(at).map_err(find_error)?, side(s)),
            (None, None, Some(session)) => Place::NewTab(self.find_session(session)?.id),
            _ => return Err(invalid("set either \"beside\" and \"side\", or \"new_tab_in\"")),
        };
        let removed = self.model.move_pane(pane, to).ok_or_else(|| invalid("a pane can't be moved next to itself"))?;
        if p.focus {
            self.model.focus(pane);
        }
        let from = if removed.session_closed { EventKind::SessionClosed } else { EventKind::LayoutChanged };
        self.emit(removed.session, from);
        if self.model.session_of(pane).is_some_and(|s| s.id != removed.session) {
            self.layout_changed(pane);
        }
        Ok(self.place(pane))
    }

    fn swap(&mut self, p: SwapParams) -> Result<PanePlace> {
        let pane = self.find_pane(&p.target)?;
        let other = match (&p.with, p.side) {
            (Some(with), None) => self.model.find_pane(with).map_err(find_error)?,
            (None, Some(s)) => {
                let layout = self.model.tab_of(pane).map(|t| &t.layout);
                layout.and_then(|l| l.neighbor(pane, side(s))).ok_or_else(|| invalid("no pane is on that side"))?
            }
            _ => return Err(invalid("set either \"with\" or \"side\"")),
        };
        if !self.model.swap(pane, other) {
            return Err(invalid("a floating pane has no place in the layout to trade"));
        }
        self.layout_changed(pane);
        if self.model.session_of(pane).map(|s| s.id) != self.model.session_of(other).map(|s| s.id) {
            self.layout_changed(other);
        }
        Ok(self.place(pane))
    }

    fn grow(&mut self, p: GrowParams) -> Result<Empty> {
        let pane = self.find_pane(&p.target)?;
        if !self.model.grow(pane, side(p.side), f64::from(p.percent) / 100.) {
            return Err(invalid("no pane is on that side"));
        }
        self.layout_changed(pane);
        Ok(Empty {})
    }

    fn focus(&mut self, pane: Id) {
        let shown = |m: &Model| {
            m.session_of(pane).map(|s| (s.current, s.active_pane(), s.current_tab().active, s.current_tab().zoomed))
        };
        let before = shown(&self.model);
        self.model.focus(pane);
        // Windows focus a pane on every click, mostly the one that has the focus already.
        if shown(&self.model) != before {
            self.layout_changed(pane);
        }
    }

    fn change_tab(&mut self, tab: &str, change: impl FnOnce(&mut Model, Id) -> Result<()>) -> Result<Empty> {
        let tab = self.model.find_tab(tab).map_err(find_error)?;
        change(&mut self.model, tab)?;
        if let Some(session) = self.model.session_of_tab(tab).map(|s| s.id) {
            self.emit(session, EventKind::LayoutChanged);
        }
        Ok(Empty {})
    }

    fn layout_changed(&mut self, pane: Id) {
        if let Some(session) = self.model.session_of(pane).map(|s| s.id) {
            self.emit(session, EventKind::LayoutChanged);
        }
    }

    /// Where a pane is. The pane must be in the model.
    fn place(&self, pane: Id) -> PanePlace {
        let id = |id: Option<Id>| id.map(|i| i.to_string()).unwrap_or_default();
        PanePlace {
            session: id(self.model.session_of(pane).map(|s| s.id)),
            tab: id(self.model.tab_of(pane).map(|t| t.id)),
            pane: pane.to_string(),
        }
    }

    fn rename(&mut self, p: RenameParams) -> Result<SessionInfo> {
        let label = check_label(p.label)?;
        let id = self.find_session(&p.session)?.id;
        self.model.rename(id, label.clone());
        self.emit(id, EventKind::SessionRenamed { label });
        Ok(self.describe(self.model.session(id).expect("just found")))
    }

    fn process(&self, target: &Target) -> Result<ProcessInfo> {
        let id = self.find_pane(target)?;
        let pane = self.panes.get(&id).ok_or_else(|| gone(id))?;
        Ok(ProcessInfo {
            pane: id.to_string(),
            pid: pane.handle.pid().map(|p| p as u32),
            foreground_pid: pane.handle.foreground().map(|p| p as u32),
            command: pane.handle.command(),
            directory: pane.handle.directory(),
            exit: pane.exit.clone(),
        })
    }

    fn describe(&self, s: &core::Session) -> SessionInfo {
        let tab = |t: &core::Tab| TabInfo {
            id: t.id.to_string(),
            label: t.label.clone(),
            active_pane: t.focused().to_string(),
            zoomed: t.zoomed,
            layout: layout(&t.layout),
            panes: t.panes().into_iter().filter_map(|p| self.describe_pane(p)).collect(),
            floating: t.floats.iter().find(|f| Some(f.pane) == t.floating).map(|f| FloatingInfo {
                pane: f.pane.to_string(),
                spot: spot_info(f.spot),
                over: t.active.to_string(),
            }),
            floats: t.floats.iter().map(|f| f.pane.to_string()).collect(),
        };
        SessionInfo {
            id: s.id.to_string(),
            label: s.label.clone(),
            tabs: s.tabs.iter().map(tab).collect(),
            current_tab: s.current.to_string(),
            used: s.used,
        }
    }

    fn describe_pane(&self, id: Id) -> Option<PaneInfo> {
        let p = self.panes.get(&id)?;
        Some(PaneInfo {
            id: id.to_string(),
            command: p.handle.command(),
            directory: p.handle.directory(),
            title: p.title.clone(),
            cols: p.size.0,
            rows: p.size.1,
            exit: p.exit.clone(),
            status: p.records.most_urgent().map(status_info),
            resume: p
                .resumes
                .best(|pid| process::info(pid).map(|i| i.parent))
                .map(|(c, _)| ResumeInfo { command: c.to_vec(), trusted: self.is_trusted(c) }),
            shell: p.shell.as_ref().map(|s| s.info.clone()),
        })
    }

    fn find_session(&self, target: &str) -> Result<&core::Session> {
        self.model.find_session(target).map_err(find_error)
    }

    fn find_pane(&self, target: &Target) -> Result<Id> {
        match (&target.pane, &target.session) {
            (Some(p), None) => self.model.find_pane(p).map_err(find_error),
            (None, Some(s)) => Ok(self.find_session(s)?.active_pane()),
            _ => Err(invalid("set either \"pane\" or \"session\"")),
        }
    }

    /// Hands a request to the pane's thread, which will answer it.
    fn pane_cmd(&self, target: &Target, reply: Reply, cmd: impl FnOnce(Reply) -> Cmd) {
        match self.find_pane(target).and_then(|id| self.panes.get(&id).ok_or_else(|| gone(id))) {
            Ok(p) => p.handle.send(cmd(reply)),
            Err(e) => reply.err(e),
        }
    }

    /// Types a command line into a shell that waits at an empty prompt. The pane's thread checks
    /// that nothing is typed there. With a stream, the answer waits for the end of the command.
    fn run_line(&self, p: &RunLineParams, stream: Option<u32>, reply: Reply, permit: InputPermit) {
        let check = || {
            if p.line.is_empty() || p.line.chars().any(char::is_control) {
                return Err(invalid("the line must not be empty or have control characters, such as a newline"));
            }
            let id = self.find_pane(&p.target)?;
            let pane = self.panes.get(&id).ok_or_else(|| gone(id))?;
            let busy = |why: String| Err(ApiError::new(ErrorCode::Busy, why));
            match &pane.shell {
                None => busy("the pane has no shell that tells ottertty about its commands".into()),
                Some(Shell { info: ShellInfo { running: Some(line), .. }, .. }) => {
                    busy(format!("still running: {line}"))
                }
                Some(_) => Ok((id, pane)),
            }
        };
        match check() {
            Ok((id, pane)) => pane.handle.send(Cmd::RunLine {
                line: p.line.clone(),
                token: pane.token.clone(),
                place: self.place(id),
                stream,
                permit,
                reply,
            }),
            Err(e) => reply.err(e),
        }
    }

    fn next_stream(&mut self, client: ClientId) -> u32 {
        let Some(c) = self.clients.get_mut(&client) else { return 0 };
        c.next_stream += 1;
        c.next_stream - 1
    }

    /// Creates a stream that accepts input for the pane.
    fn open_stream(&mut self, client: ClientId, target: &Target) -> Result<(u32, Id)> {
        let pane = self.find_pane(target)?;
        let stream = self.next_stream(client);
        if let Some(c) = self.clients.get_mut(&client) {
            c.streams.insert(stream, pane);
        }
        Ok((stream, pane))
    }
}

pub fn layout(l: &Layout) -> LayoutInfo {
    match l {
        Layout::Pane(id) => LayoutInfo::Pane { pane: id.to_string() },
        Layout::Split { direction, children } => LayoutInfo::Split {
            direction: match direction {
                core::Direction::Row => api::Direction::Row,
                core::Direction::Column => api::Direction::Column,
            },
            children: children.iter().map(|c| layout(&c.layout)).collect(),
            weights: children.iter().map(|c| c.weight).collect(),
        },
    }
}

fn status_info(r: status::Record) -> StatusInfo {
    StatusInfo {
        state: match r.state {
            status::State::Idle => State::Idle,
            status::State::Working => State::Working,
            status::State::Done => State::Done,
            status::State::Error => State::Error,
            status::State::Blocked => State::Blocked,
        },
        kind: r.need.map(|n| match n {
            status::Need::Permission => BlockedKind::Permission,
            status::Need::Question => BlockedKind::Question,
            status::Need::Auth => BlockedKind::Auth,
        }),
        progress: r.progress,
        id: r.id,
        app: r.app,
        title: r.title,
        message: r.message,
    }
}

pub fn spot(s: Spot) -> core::Spot {
    core::Spot { x: s.x, y: s.y, width: s.width, height: s.height }
}

pub fn spot_info(s: core::Spot) -> Spot {
    Spot { x: s.x, y: s.y, width: s.width, height: s.height }
}

fn side(s: Side) -> core::Side {
    match s {
        Side::Left => core::Side::Left,
        Side::Right => core::Side::Right,
        Side::Up => core::Side::Up,
        Side::Down => core::Side::Down,
    }
}

fn check_program(p: &Program, directory: &Path) -> Result<()> {
    if !directory.is_absolute() || !directory.is_dir() {
        return Err(invalid(format!("not a directory: {}", directory.display())));
    }
    let bad = |s: &String| s.contains('\0');
    if p.command.iter().any(bad) || p.command.first().is_some_and(String::is_empty) {
        return Err(invalid("the command is empty or contains a NUL byte"));
    }
    if p.env.iter().any(|(k, v)| k.is_empty() || k.contains('=') || bad(k) || bad(v)) {
        return Err(invalid("a variable name is empty or contains \"=\", or a NUL byte is present"));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::InvalidParams, message)
}

fn gone(id: Id) -> ApiError {
    ApiError::new(ErrorCode::NotFound, format!("pane {id} is closed"))
}

fn find_error(e: FindError) -> ApiError {
    let code = match e {
        FindError::NotFound { .. } => ErrorCode::NotFound,
        FindError::Ambiguous { .. } => ErrorCode::Ambiguous,
    };
    ApiError::new(code, e.to_string())
}

fn check_size(cols: u16, rows: u16) -> Result<()> {
    let ok = 1..=MAX_SIZE;
    if ok.contains(&cols) && ok.contains(&rows) {
        return Ok(());
    }
    Err(invalid(format!("columns and rows must be between 1 and {MAX_SIZE}")))
}

fn check_label(label: Option<String>) -> Result<Option<String>> {
    match &label {
        Some(l) if l.trim().is_empty() || l.chars().any(char::is_control) || l.chars().count() > 200 => {
            Err(invalid("a label must have 1 to 200 characters, not only spaces, and no control characters"))
        }
        _ => Ok(label),
    }
}

/// The request's colors become the terminal's defaults. The palette must hold
/// exactly 16 colors: the normal ones, then the bright ones.
fn to_appearance(p: &AppearanceParams) -> Result<Appearance> {
    let rgb = |c: &Color| Rgb { r: c.0[0], g: c.0[1], b: c.0[2] };
    let palette = p.palette.iter().map(rgb).collect::<Vec<_>>();
    let Ok(palette) = <[Rgb; 16]>::try_from(palette) else {
        return Err(invalid("the palette must have exactly 16 colors: the normal ones, then the bright ones"));
    };
    Ok(Appearance {
        foreground: rgb(&p.foreground),
        background: rgb(&p.background),
        cursor: rgb(&p.cursor),
        palette,
        dark: p.dark,
    })
}
