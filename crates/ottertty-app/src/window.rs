//! The window: a session's tabs and panes, and everything that isn't about one terminal.
use crate::{
    ask,
    carry::{DraggedPane, Zone},
    dress::{self, Above, Colors, Dress},
    float::HeldFloat,
    hints::Hints,
    keyboard::Trail,
    logins,
    menu::*,
    moves::{self, Moves, Skin},
    palette::{Item, Outcome, Palette},
    servers::{self, Server, called},
    session,
    settings::{self, Settings},
    view::{FileAt, TerminalView, Wish},
    welcome,
    widgets::{TITLEBAR, Widgets},
    windows,
};
use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::FluentBuilder, *};
use ottertty_client::{
    Address, Client, Error, Host, Status, Workspace,
    agents::{self, Agent},
    config::{self, Current, Effect, FONT_SIZES, Job, TabBar, WindowLook},
    geometry::{Arrangement, Divider, Limits, Rect, set_weights},
    inbox::{self, Entry, Note, urgency},
    install,
    look::{Edge, Paint, Position, TabStyle},
    search, sessions, target,
    widget::{Place, Slot},
    worktree,
};
use ottertty_proto::api::*;
use ottertty_server::paths;
use ottertty_vt::Appearance;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::Duration,
};

/// How close to the edge the mouse brings back the hidden bar of tabs.
const PEEK: Pixels = px(4.);
/// How far from a divider the mouse still grabs it.
const GRAB: Pixels = px(4.);
/// The smallest pane, in cells.
const MIN_CELLS: (f32, f32) = (10., 3.);
/// How far the keyboard moves a divider, in cells.
const STEP: (f32, f32) = (4., 2.);
/// How long a message about something that didn't work stays.
const MESSAGE: Duration = Duration::from_secs(4);
pub(crate) const SHELLS: [&str; 8] = ["sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "nu"];
/// The first line of the greeting: the keys the defaults give the palette, a tab, and a split.
const GREETING: &str = if cfg!(target_os = "macos") {
    "Welcome to ottertty. Cmd+P finds every command, Cmd+T opens a tab, Cmd+D splits."
} else {
    "Welcome to ottertty. Ctrl+Shift+P finds every command, Ctrl+T opens a tab, Ctrl+Shift+D splits."
};

pub struct WindowView {
    /// The one on this computer first, then the others in the order they were added.
    pub(crate) servers: Vec<Server>,
    /// Where the shown session is.
    pub(crate) here: Address,
    pub(crate) workspace: Option<Workspace>,
    pub(crate) trail: Trail,
    pub(crate) hints: Option<Hints>,
    /// Every pane that has been shown, by ID.
    pub(crate) views: HashMap<String, Entity<TerminalView>>,
    pub(crate) arrangement: Arrangement,
    /// Where the panes are, in device pixels.
    pub(crate) float_area: Rect,
    pub(crate) held_float: Option<HeldFloat>,
    drag: Option<Drag>,
    /// The pane a held one is over, and where in it that would go.
    pub(crate) landing: Option<(String, Zone)>,
    title: String,
    /// Shown over everything when the connection is gone.
    pub(crate) notice: Option<String>,
    can_reconnect: bool,
    /// Whose server this window is replacing, so that a lost connection is no news.
    pub(crate) replacing: Option<Address>,
    /// What is wrong with the settings, until it is clicked away.
    problems: Vec<String>,
    pub(crate) message: Option<(String, Task<()>)>,
    pub(crate) palette: Option<(Entity<Palette<Pick>>, Subscription)>,
    /// A text to show in a pane once that is there.
    finding: Option<(String, String)>,
    /// The theme that was there before the theme palette previewed one.
    theme_before: Option<Option<Appearance>>,
    /// The same for the look.
    look_before: Option<Option<String>>,
    font_before: Option<Option<String>>,
    /// The bar of tabs is hidden, but the mouse is at it.
    peeking: bool,
    pub(crate) widgets: Widgets,
    pub(crate) moves: Moves,
    /// H, J, K and L move the divider until Esc.
    pub(crate) resizing: bool,
    /// Sees every key before the shortcuts do.
    _keys: Subscription,
    /// The window has no title bar of the system, which can't change later.
    pub(crate) own_titlebar: bool,
    /// What the system was told about the window's transparency.
    backing: WindowBackgroundAppearance,
    /// The agents found last time, and the settings' agents they were found from,
    /// remembered while the settings stay the same.
    agents: Option<(Vec<Agent>, Vec<Agent>)>,
    /// The agents that can learn, while the greeting of the first window is shown.
    welcome: Option<Vec<ottertty_agents::Agent>>,
    pump: Task<()>,
    /// Opening a session, until it is shown.
    showing: Task<()>,
    /// Whether the sidebar is open.
    pub(crate) sidebar: bool,
    /// Redraws now and then while the sidebar shows ages, so they keep moving.
    pub(crate) age_timer: Task<()>,
}

/// What the palette offers.
#[derive(Clone)]
pub(crate) enum Pick {
    Command(&'static str),
    Function(usize),
    /// A tab of this session, by its focused pane.
    Pane(String),
    Session(Address, String),
    /// A session to open in a window of its own.
    Window(Address, String),
    /// Another computer to connect to.
    Host(Address),
    /// A port of the shown session's computer, and the one here if it matters.
    Port(Option<u16>, u16),
    /// A computer to give a name.
    NameHost(Address),
    /// Another computer to take out of the window.
    Forget(Address),
    /// A theme by its name in the settings; None follows the system's appearance.
    Theme(Option<String>),
    /// A look by its name; None is the one in the settings.
    Look(Option<String>),
    /// A font by its name; None is the one in the settings.
    Font(Option<String>),
    /// An agent to start in a new tab.
    Agent(Agent),
    /// An agent to start in a new tab in a worktree of its own.
    AgentInWorktree {
        agent: Agent,
        /// The name of the worktree, which is also the name of its branch.
        name: String,
        /// The directory the worktree branches from.
        directory: String,
    },
    /// Something closed on that computer, to open again.
    Reopen(Address, String),
    /// A text to look for in all panes.
    Find(String),
    /// A pane that has a text.
    Found {
        pane: String,
        text: String,
    },
    /// A pane to send held text to.
    SendTo {
        pane: String,
        text: String,
    },
}

/// What a text typed into the palette is for.
#[derive(Clone)]
pub(crate) enum Naming {
    Session,
    Tab,
    Host(Address),
}

/// A tab that the mouse holds.
struct DraggedTab {
    id: String,
    name: String,
    colors: (Hsla, Hsla),
}

/// What the mouse shows meanwhile.
pub(crate) struct TabPreview(pub SharedString, pub (Hsla, Hsla));

impl Render for TabPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (fg, bg) = self.1;
        let look = div().px_3().py_1().max_w(px(240.)).rounded_md().border_1().border_color(fg.opacity(0.25));
        look.bg(bg).text_color(fg).text_size(px(12.)).overflow_hidden().whitespace_nowrap().child(self.0.clone())
    }
}

struct Drag {
    divider: Divider,
    from: Point<Pixels>,
    /// Shown while dragging. The server hears of them at the end.
    weights: Vec<u32>,
}

/// A callback for other threads and the signals it gives. One waiting signal is enough,
/// since whoever gets it takes in everything there is.
pub fn waker() -> (impl Fn() + Send + Sync + 'static, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel(0);
    let tx = Mutex::new(tx);
    let wake = move || {
        if let Ok(mut tx) = tx.lock() {
            let _ = tx.try_send(());
        }
    };
    (wake, rx)
}

/// What a window shows first.
#[derive(PartialEq)]
pub enum Start {
    Session(Address, String),
    /// Another computer, which takes a while: this session there, or the one used last.
    Far(Address, Option<String>),
}

impl WindowView {
    pub fn new(
        start: Start,
        problems: Vec<String>,
        (first, own_titlebar): (bool, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The window must know whether what is behind it shows through.
        window.set_background_appearance(background(&cx.global::<Settings>().config.window));
        cx.observe_window_activation(window, |this, window, cx| {
            // It may have been changed in the system's settings meanwhile.
            moves::follow_system(cx);
            windows::note(this, window, cx);
            this.see(window, cx);
            for at in this.servers.iter().map(|s| s.address.clone()).collect::<Vec<_>>() {
                this.take_statuses(&at, window, cx);
            }
        })
        .detach();
        cx.observe_pending_input(window, Self::keys_pending).detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        cx.observe_window_bounds(window, |this, window, cx| windows::note(this, window, cx)).detach();
        // The first window greets the user once. The look at the disk takes a moment, so it
        // happens off the main thread, like the lookup of the agents. The greeting offers to
        // change this computer's agents' settings through a tab of the server, which makes no
        // sense when the server is far away, so there the disk is not even looked at.
        let due = if !first || matches!(start, Start::Far(..)) {
            Task::ready(None)
        } else {
            cx.background_executor().spawn(async move {
                let file = paths::socket().ok().map(|s| paths::welcome_file(&s))?;
                welcome::is_due(&file).then(|| {
                    ottertty_agents::Homes::from_env()
                        .map(|homes| ottertty_agents::without_skill(&homes))
                        .unwrap_or_default()
                })
            })
        };
        cx.spawn_in(window, async move |this, cx| {
            if let Some(agents) = due.await {
                let _ = this.update(cx, |this, cx| {
                    this.welcome = Some(agents);
                    cx.notify();
                });
            }
        })
        .detach();
        let (here, home) = match &start {
            Start::Session(at, _) => (at.clone(), at.clone()),
            // Without a home there would be no settings either, so any path will do.
            Start::Far(at, _) => (at.clone(), Address::local().unwrap_or(Address::Local(PathBuf::new()))),
        };
        let mut this = WindowView {
            servers: vec![Server::new(home.clone())],
            here,
            workspace: None,
            trail: Trail::default(),
            hints: None,
            resizing: false,
            _keys: Self::watch_keys(window, cx),
            views: HashMap::new(),
            arrangement: Arrangement::default(),
            float_area: Rect::default(),
            held_float: None,
            drag: None,
            landing: None,
            title: String::new(),
            notice: None,
            can_reconnect: false,
            replacing: None,
            problems,
            message: None,
            palette: None,
            finding: None,
            theme_before: None,
            look_before: None,
            font_before: None,
            peeking: false,
            widgets: Widgets::default(),
            moves: Moves::default(),
            own_titlebar,
            backing: background(&cx.global::<Settings>().config.window),
            agents: None,
            welcome: None,
            pump: Task::ready(()),
            showing: Task::ready(()),
            sidebar: cx.global::<Settings>().config.sidebar,
            age_timer: Task::ready(()),
        };
        // Also without a session: ssh may have a question before there is one.
        cx.defer_in(window, |this, window, cx| windows::note(this, window, cx));
        this.listen(&home, window, cx);
        for at in servers::remembered().all() {
            this.add_server(&at, window, cx);
            // Otherwise nothing would say that there is more than what is shown.
            this.sidebar = true;
        }
        match start {
            Start::Session(at, id) => this.show(&at, &id, window, cx),
            Start::Far(at, wanted) => {
                this.notice = servers::called(&at, cx).map(|h| format!("Connecting to {h}…"));
                let to = at.clone();
                this.open(at, move || session::reopen(&to, wanted.as_deref()), "Can't open a session", window, cx);
            }
        }
        this
    }

    /// The settings file has changed, and all that was made with the old one is void. `sidebar` is set if it says something new about that.
    pub(crate) fn settings_changed(
        &mut self,
        problems: Vec<String>,
        sidebar: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.problems = problems;
        self.widgets = Widgets::default();
        if let Some(open) = sidebar {
            self.sidebar = open;
            self.tick_ages(window, cx);
        }
        cx.notify();
    }

    /// Shows a session instead of the current one.
    pub(crate) fn show(&mut self, at: &Address, session: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.unpreview(cx);
        self.palette = None;
        self.drag = None;
        let (wake, rx) = waker();
        let session = session.to_owned();
        let (at, to) = (at.clone(), at.clone());
        // The server can be far away, so the old session stays until the new one is there.
        let opening = cx.background_executor().spawn(async move { Workspace::open(&to, &session, wake) });
        self.showing = cx.spawn_in(window, async move |this, cx| {
            let opened = opening.await;
            let _ = this.update_in(cx, |this, window, cx| match opened {
                Ok(w) => this.shown(at, w, rx, window, cx),
                Err(e) => this.failed(&at, format!("Can't open the session: {e:#}."), window, cx),
            });
        });
    }

    /// What to do when a session didn't open.
    fn failed(&mut self, at: &Address, why: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_ended() {
            // The one before has ended as well.
            window.remove_window();
        } else if self.workspace.is_none() && at.host().is_some() {
            // Nothing is shown yet. That computer stays in the sidebar for when it is back.
            self.here = self.local();
            self.sidebar = true;
            self.say_for(why, Duration::from_secs(12), cx);
            self.go_home(window, cx);
        } else if self.workspace.is_none() || (self.notice.is_some() && self.here == *at) {
            self.lose(why, cx);
            if at.host().is_some() {
                self.wait_for_server(window, cx);
            }
        } else {
            self.say(why, cx);
        }
    }

    fn shown(
        &mut self,
        at: Address,
        w: Workspace,
        mut rx: mpsc::Receiver<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace = Some(w);
        self.views.clear();
        self.notice = None;
        self.can_reconnect = false;
        if self.here != at || self.message.as_ref().is_some_and(|(m, _)| m.starts_with("Connecting")) {
            self.message = None;
        }
        self.here = at.clone();
        self.add_server(&at, window, cx);
        if self.server(&at).is_some_and(|s| !s.live) {
            // It can be reached, so there is no need to wait for the next try.
            self.listen(&at, window, cx);
        }
        let now = at.clone();
        self.remember(move |h| h.shown(&now), cx);
        self.offer_update(window, cx);
        self.pump = cx.spawn_in(window, async move |this, cx| {
            while rx.next().await.is_some() {
                if this.update_in(cx, |this, window, cx| this.take_in(window, cx)).is_err() {
                    return;
                }
            }
        });
        self.sync(window, cx);
    }

    /// The focused pane, if the user has this window in front of them.
    fn looking(&self, window: &Window) -> Option<String> {
        window.is_window_active().then(|| self.workspace.as_ref().map(|w| w.pane().to_owned())).flatten()
    }

    pub(crate) fn take_statuses(&mut self, at: &Address, window: &mut Window, cx: &mut Context<Self>) {
        let looking = windows::looking(cx);
        // Every window hears everything, and one of them tells.
        let speaks = windows::speaks(window, cx);
        // Where the sessions are, so that a notice says it; once for all of them.
        let host = servers::called(at, cx);
        let Some(server) = self.server(at) else { return };
        let Some(inbox) = &mut server.inbox else { return };
        let notes = inbox.pump(looking.as_deref());
        if let Some(wait) = inbox.wait() {
            let at = at.clone();
            server.note_timer = cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update_in(cx, |this, window, cx| this.take_statuses(&at, window, cx));
            });
        }
        for note in notes.into_iter().filter(|_| speaks) {
            match note {
                Note::Show(e) if cx.global::<Settings>().config.notifications => {
                    tracing::debug!(pane = %e.pane, "notification");
                    cx.show_system_notification(SystemNotification {
                        tag: e.pane.clone().into(),
                        // Programs choose the rest of the text, so where it comes from is said first.
                        title: with_host(host.as_deref(), " · ", &format!("{} · {}", e.session_name, e.app)).into(),
                        body: match e.status.state {
                            State::Idle => "finished".into(),
                            _ => e.text().into(),
                        },
                        actions: vec![],
                    });
                }
                Note::Show(_) => {}
                Note::Drop(pane) => cx.dismiss_system_notification(&pane).detach(),
            }
        }
        self.tick_ages(window, cx);
        cx.notify();
    }

    /// Tells the server that the user has seen how the focused pane's work ended.
    fn see(&self, window: &Window, cx: &App) {
        let Some(pane) = self.looking(window) else { return };
        let panes = self.workspace.iter().flat_map(|w| &w.tab().panes);
        let status = panes.filter(|p| p.id == pane).find_map(|p| p.status.as_ref());
        if !status.is_some_and(|s| matches!(s.state, State::Done | State::Error)) {
            return;
        }
        let here = self.here.clone();
        // Not as a change of the workspace: if the pane has just closed, nobody needs to know.
        cx.background_executor()
            .spawn(async move {
                let mut client = Client::connect(&here).ok()?;
                client.call::<ottertty_proto::api::Empty>(Call::PaneSeen(PaneParams { target: target(&pane) })).ok()
            })
            .detach();
    }

    /// Shows a pane, which may be in another session.
    pub fn go(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_ref().is_some_and(|w| w.session.panes().any(|p| p.id == pane)) {
            return self.focus(pane, window, cx);
        }
        let at = self.server_of(pane);
        let (pane, to) = (pane.to_owned(), at.clone());
        let find = move || {
            let mut client = Client::connect(&to)?;
            let focus = FocusParams { target: target(&pane), side: None };
            let place: PanePlace = client.call(Call::PaneFocus(focus))?;
            client.call(Call::SessionGet(SessionParams { session: place.session }))
        };
        self.open(at, find, "Can't go there", window, cx);
    }

    fn next_waiting(&mut self, _: &NextWaiting, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.workspace.as_ref().map(|w| w.pane().to_owned());
        match inbox::next(&self.entries(), current.as_deref()).map(|e| e.pane.clone()) {
            Some(pane) => self.go(&pane, window, cx),
            None => self.say("Nothing else waits for you.".into(), cx),
        }
    }

    fn find_everywhere(&mut self, _: &FindEverywhere, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let item = |text: &str| {
            let title = format!("Find “{text}” in all panes");
            (!text.is_empty()).then(|| Item { title, note: String::new(), value: Pick::Find(text.into()) })
        };
        self.ask_or_typed("Text to find in the panes of all sessions", vec![], item, window, cx);
    }

    /// Asks every connected computer, and lists the panes that have the text.
    fn search_everywhere(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let servers: Vec<Address> = self.servers.iter().filter(|s| s.live).map(|s| s.address.clone()).collect();
        let what = text.clone();
        let search = cx.background_executor().spawn(async move {
            let ask = |at: Address| {
                let text = what.clone();
                std::thread::spawn(move || {
                    let hits = Client::connect(&at).and_then(|mut c| search::everywhere(&mut c, &text, 1));
                    (at, hits)
                })
            };
            let asked: Vec<_> = servers.into_iter().map(ask).collect();
            asked.into_iter().filter_map(|t| t.join().ok()).collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let answers = search.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let mut items = vec![];
                for (at, hits) in answers {
                    let place = servers::called_short(&at, cx);
                    match hits {
                        Ok(hits) => items.extend(hits.into_iter().map(|h| Item {
                            title: h.lines.into_iter().next().unwrap_or_default(),
                            note: format!("{} · {}", with_host(place.as_deref(), ": ", &h.session_name), h.total),
                            value: Pick::Found { pane: h.pane, text: text.clone() },
                        })),
                        Err(e) => this.say(
                            format!("Can't search{}: {e:#}.", place.map(|p| format!(" on {p}")).unwrap_or_default()),
                            cx,
                        ),
                    }
                }
                if items.is_empty() {
                    return this.say(format!("No pane has “{text}”."), cx);
                }
                // Something else may have been opened meanwhile.
                if this.palette.is_none() {
                    this.ask("The newest line of each pane that has it", String::new(), Some(items), None, window, cx);
                }
            });
        })
        .detach();
    }

    fn open_inbox(&mut self, _: &OpenInbox, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let item = |e: &Entry| Item {
            title: format!("{}  {}  {}", sign(e.status.state), e.app, e.text()),
            note: format!("{} · {}", e.session_name, e.tab),
            value: Pick::Pane(e.pane.clone()),
        };
        let items = self.entries().into_iter().map(item).collect();
        self.ask("Inbox: what programs say", String::new(), Some(items), None, window, cx);
    }

    /// Starts an agent in a new tab in the focused pane's directory.
    fn new_agent(&mut self, _: &NewAgent, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        self.agent_palette(agent_items, window, cx);
    }

    /// Opens the palette with the agents that are found. The lookup of what is installed
    /// takes a moment, so the palette opens at once and the agents are added when they are
    /// there; the result is kept while the settings stay the same. `items` says what
    /// choosing an agent leads to.
    fn agent_palette(
        &mut self,
        items: impl Fn(&[Agent]) -> Vec<Item<Pick>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let want = cx.global::<Settings>().config.agents.clone();
        // What is installed on the far computer is unknown, and a wrong one just ends in
        // its pane, so every agent the settings ask for is offered at once.
        if self.here.host().is_some() {
            if want.is_empty() {
                return self.say("No agent was found.".into(), cx);
            }
            return self.ask("New Agent", String::new(), Some(items(&want)), None, window, cx);
        }
        let cached = self.agents.as_ref().filter(|(same, _)| same == &want).map(|(_, found)| found.clone());
        if let Some(found) = cached {
            if found.is_empty() {
                return self.say("No agent was found.".into(), cx);
            }
            return self.ask("New Agent", String::new(), Some(items(&found)), None, window, cx);
        }
        self.ask("New Agent", String::new(), Some(vec![]), None, window, cx);
        let asked = self.palette.as_ref().map(|(p, _)| p.entity_id());
        let own = cx.global::<Settings>().config.restore.shell.as_deref().and_then(ottertty_server::find_shell);
        let shell = own.or_else(|| std::env::var("SHELL").ok()).unwrap_or_else(|| "/bin/sh".into());
        let lookup = cx.background_executor().spawn(async move {
            let found = agents::installed(&shell, want.clone());
            (want, found)
        });
        cx.spawn(async move |this, cx| {
            let (want, found) = lookup.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.agents = Some((want, found.clone()));
                // The user may have closed the palette, or opened another one.
                if asked.is_none() || this.palette.as_ref().map(|(p, _)| p.entity_id()) != asked {
                    return;
                }
                if found.is_empty() {
                    this.close_palette(window, cx);
                    this.say("No agent was found.".into(), cx);
                    return;
                }
                let items = items(&found);
                if let Some((palette, _)) = &this.palette {
                    palette.update(cx, |p, cx| p.add(items, cx));
                }
            });
        })
        .detach();
    }

    /// Starts an agent in a new tab, in the focused pane's directory, in a shell that stays.
    fn start_agent(&mut self, agent: &Agent, _: &mut Window, _: &mut Context<Self>) {
        self.change(|w| {
            let directory = w.session.panes().find(|p| p.id == w.pane()).map(|p| p.directory.clone());
            let program = Program { command: agent.command.clone(), directory, in_shell: true, ..Program::default() };
            let session = w.session.id.clone();
            Some(Call::TabCreate(CreateTabParams { session, label: None, program, focus: true }))
        });
    }

    /// Asks for the name of a worktree, then for the agent, and starts the agent in a new
    /// tab in a git worktree of the focused pane's directory.
    fn new_agent_in_worktree(&mut self, _: &NewAgentInWorktree, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let Some(w) = &self.workspace else { return };
        let focused = w.session.panes().find(|p| p.id == w.pane()).map(|p| p.directory.clone());
        let Some(directory) = focused else { return };
        self.unpreview(cx);
        let look = settings::appearance(window, cx);
        let colors = (crate::rows::color(look.foreground), crate::rows::color(look.background));
        let palette = cx.new(|cx| Palette::new("Name of the worktree", String::new(), None, colors, 0, cx));
        let done = cx.subscribe_in(&palette, window, move |this, _, outcome: &Outcome<Pick>, window, cx| {
            if let Outcome::Moved(_) = outcome {
                return;
            }
            this.close_palette(window, cx);
            let Outcome::Named(name) = outcome else {
                return;
            };
            if name.is_empty() {
                return this.say("The name is empty.".into(), cx);
            }
            let (directory, name) = (directory.clone(), name.to_owned());
            this.agent_palette(move |found| worktree_agent_items(found, &name, &directory), window, cx);
        });
        self.palette = Some((palette, done));
        self.sync(window, cx);
    }

    /// Makes the worktree off the main thread and starts the agent in a tab in it. When the
    /// tab doesn't open, the worktree goes away again; the branch stays, for it may have
    /// existed before.
    fn start_agent_in_worktree(&mut self, agent: &Agent, name: &str, directory: &str, cx: &mut Context<Self>) {
        let Some(session) = self.workspace.as_ref().map(|w| w.session.id.clone()) else { return };
        let command = agent.command.clone();
        let name = name.to_owned();
        let directory = directory.to_owned();
        let here = self.here.clone();
        let start = move || -> ottertty_client::Result<()> {
            if let Some(host) = here.host() {
                // Only the ottertty there can make a folder there.
                let args = ["worktree", "add", &name, "--session", &session, "--focus", "--"];
                let args: Vec<&str> = args.into_iter().chain(command.iter().map(String::as_str)).collect();
                host.ottertty(&directory, &args)?;
                return Ok(());
            }
            let mut client = Client::connect(&here)?;
            let wt = worktree::add(Path::new(&directory), &name)?;
            let program = Program {
                command,
                directory: Some(wt.directory.to_string_lossy().into_owned()),
                in_shell: true,
                ..Program::default()
            };
            let tab = CreateTabParams { session, label: Some(name.clone()), program, focus: true };
            if let Err(e) = client.call::<PanePlace>(Call::TabCreate(tab)) {
                // The branch stays; the worktree was new, so nothing else can be in it.
                let _ = worktree::remove(Path::new(&directory), &name);
                return Err(e);
            }
            Ok(())
        };
        let starting = cx.background_executor().spawn(async move { start() });
        cx.spawn(async move |this, cx| {
            let result = starting.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if let Err(e) = result {
                    this.say(format!("Can't start the agent in a worktree: {e:#}."), cx);
                }
            });
        })
        .detach();
    }

    /// Pastes the focused pane's selection into an agent's pane, without pressing Enter.
    fn send_selection(&mut self, _: &SendSelection, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let Some(w) = &self.workspace else { return };
        let from = w.pane().to_owned();
        let text = self
            .views
            .get(&from)
            .and_then(|view| view.read(cx).screen.as_ref())
            .and_then(|screen| screen.selected_text().ok().flatten());
        let Some(text) = text else { return self.say("Select some text first.".into(), cx) };
        // A pane with a status runs an agent; the focused one is no destination for itself.
        let agents: Vec<(String, String, String)> = w
            .session
            .panes()
            .filter(|p| p.id != from)
            .filter_map(|p| Some((p.id.clone(), inbox::app(p, p.status.as_ref()?), p.directory.clone())))
            .collect();
        match agents.as_slice() {
            [(pane, _, _)] => self.send_to(pane, &text, window, cx),
            many if many.len() > 1 => {
                let items = many
                    .iter()
                    .map(|(pane, app, directory)| Item {
                        title: app.clone(),
                        note: directory.clone(),
                        value: Pick::SendTo { pane: pane.clone(), text: text.clone() },
                    })
                    .collect();
                self.ask("Send the selection to which agent", String::new(), Some(items), None, window, cx);
            }
            _ => self.say("There is no agent to send to.".into(), cx),
        }
    }

    /// Pastes text into a pane, as a paste, and gives that pane the focus.
    fn send_to(&mut self, pane: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Bracketed paste, since agents support it. No escape inside, as it could end it early.
        let text = text.replace('\u{1b}', "");
        let text = format!("\u{1b}[200~{text}\u{1b}[201~");
        self.change(|_| Some(Call::PaneWrite(WriteParams { target: target(pane), text })));
        self.focus(pane, window, cx);
    }

    /// Opens the changes in a split at the right, which stays after a command that only prints them.
    fn review_changes(&mut self, _: &ReviewChanges, _: &mut Window, cx: &mut Context<Self>) {
        let (command, keep_open) = cx.global::<Settings>().config.review();
        self.change(|w| {
            let directory = w.session.panes().find(|p| p.id == w.pane()).map(|p| p.directory.clone());
            let program = Program { command, directory, in_shell: false, keep_open, ..Program::default() };
            Some(Call::PaneSplit(SplitParams { target: target(w.pane()), side: Side::Right, program, focus: true }))
        });
    }

    /// Opens a tab that sets the skill up for the agents; the action and the greeting use it.
    fn install_skill(&mut self, _: &InstallSkill, _: &mut Window, _: &mut Context<Self>) {
        self.change(|w| {
            let command = ["/bin/sh", "-c", r#""$OTTERTTY_BIN" skill setup"#].map(String::from).into();
            let program = Program { command, keep_open: true, ..Program::default() };
            let (session, label) = (w.session.id.clone(), Some("skill".into()));
            Some(Call::TabCreate(CreateTabParams { session, label, program, focus: true }))
        });
    }

    /// Ends the greeting and writes the marker on the disk, so that no window shows it again.
    fn end_welcome(&mut self, cx: &mut Context<Self>) {
        self.welcome = None;
        cx.notify();
        let file = paths::socket().ok().map(|s| paths::welcome_file(&s));
        cx.background_executor()
            .spawn(async move {
                if let Some(file) = file
                    && let Err(e) = welcome::remember(&file)
                {
                    eprintln!("ottertty-app: can't remember the welcome: {e}");
                }
            })
            .detach();
    }

    /// Panes that can't go on without the user, except the one in front of them.
    pub(crate) fn waiting(&self) -> usize {
        let current = self.workspace.as_ref().map(|w| w.pane());
        self.entries().iter().filter(|e| e.status.state == State::Blocked && Some(e.pane.as_str()) != current).count()
    }

    /// Takes in what the server has said about the session.
    fn take_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &mut self.workspace else { return };
        if let Some(why) = w.pump().pop() {
            self.say(why, cx);
        }
        match self.workspace.as_ref().map(Workspace::status) {
            Some(Status::Closed) => self.leave_closed(window, cx),
            Some(Status::Lost) if self.notice.is_none() && !self.can_reconnect => {
                if self.here.host().is_some() && self.replacing.as_ref() != Some(&self.here) {
                    self.say_lost(cx);
                } else {
                    // It may only be replaced, and then nothing needs to be said.
                    self.can_reconnect = true;
                }
                self.wait_for_server(window, cx);
            }
            Some(Status::Lost) => {}
            _ => self.sync(window, cx),
        }
    }

    /// Makes the terminals match the session: which exist, which are visible, which has the focus.
    pub(crate) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &self.workspace else { return };
        self.trail.note(w.pane());
        self.views.retain(|id, _| w.session.panes().any(|p| p.id == *id));
        let tab = w.tab();
        let seen = |p: &str| tab.shows(p);
        for p in tab.panes.iter().filter(|p| seen(&p.id)) {
            self.views.entry(p.id.clone()).or_insert_with(|| {
                let here = self.here.clone();
                let view = cx.new(|cx| TerminalView::new(here, p.id.clone(), window, cx));
                let id = p.id.clone();
                cx.subscribe_in(&view, window, move |this, _, wish: &Wish, window, cx| match wish {
                    // The search bar of a pane has the focus as a part of it.
                    Wish::Focus if this.palette.is_some() || this.workspace.as_ref().is_none_or(|w| w.pane() == id) => {
                    }
                    Wish::Focus => this.focus(&id, window, cx),
                    Wish::Follow(url) => this.follow_link(url, cx),
                    Wish::Edit(file) => this.edit_file(file, cx),
                    Wish::Say(text) => this.say(text.clone(), cx),
                })
                .detach();
                view
            });
        }
        for (id, view) in &self.views {
            view.update(cx, |v, cx| v.set_visible(seen(id), cx));
        }
        if window.has_active_prompt() {
            // A question keeps the keyboard until it is answered.
        } else if let Some((palette, _)) = &self.palette {
            let focus = palette.read(cx).focus.clone();
            window.focus(&focus, cx);
        } else if let Some(view) = self.views.get(w.pane()) {
            let focus = view.read(cx).focus.clone();
            // Its search bar may have it.
            if !focus.contains_focused(window, cx) {
                window.focus(&focus, cx);
            }
        }
        let free = self.palette.is_none() && !window.has_active_prompt();
        if let Some((pane, text)) = self.finding.take_if(|(pane, _)| w.pane() == pane && free)
            && let Some(view) = self.views.get(&pane)
        {
            view.update(cx, |v, cx| v.find_text(&text, window, cx));
        }
        windows::note(self, window, cx);
        self.see(window, cx);
        let named = |s: &String| (!s.is_empty()).then(|| s.clone());
        let title = tab.panes.iter().find(|p| p.id == tab.active_pane).and_then(|p| named(&p.title));
        // Without a title from the program, the session's name says which session this is.
        let title = title.unwrap_or_else(|| sessions::name(&w.session));
        // The window says which computer the session is on.
        let title = with_host(self.host(cx).as_deref(), ": ", &title);
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        cx.notify();
    }

    fn say_lost(&mut self, cx: &mut Context<Self>) {
        let why = match self.host(cx) {
            Some(host) => {
                format!("The connection to {host} is lost. Programs there go on, and the window comes back by itself.")
            }
            None => "The server has stopped.".into(),
        };
        self.lose(why, cx);
    }

    fn lose(&mut self, why: String, cx: &mut Context<Self>) {
        self.can_reconnect = true;
        let enter = if self.here.host().is_some() { "try now" } else { "start again" };
        self.notice = Some(format!("{why} Press Enter to {enter}."));
        cx.notify();
    }

    /// The server may only be restarting, and then the session is back in a moment.
    fn wait_for_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.workspace.as_ref().map(|w| w.session.id.clone()) else { return };
        let at = self.here.clone();
        self.pump = cx.spawn_in(window, async move |this, cx| {
            // A network can be away for hours.
            let far = at.host().is_some();
            // A server that is replaced is back at once.
            let quiet = if far { 10 } else { 50 };
            for i in 0..if far { u32::MAX } else { quiet + 60 } {
                let pause = match (far, i < quiet) {
                    (false, true) => 30,
                    (false, false) | (true, true) => 250,
                    (true, false) => 2000,
                };
                if i == quiet {
                    let _ = this.update(cx, |this, cx| {
                        if this.can_reconnect && this.notice.is_none() {
                            this.say_lost(cx);
                        }
                    });
                }
                cx.background_executor().timer(Duration::from_millis(pause)).await;
                let (id, to, at) = (id.clone(), at.clone(), at.clone());
                let found = cx.background_executor().spawn(async move { session::returned(&to, &id) }).await;
                let done = this.update_in(cx, |this, window, cx| match found {
                    // Unless the user was faster.
                    Some(s) if this.can_reconnect => {
                        this.can_reconnect = false;
                        // Not from inside: showing a session ends this task.
                        cx.defer_in(window, move |this, window, cx| this.show(&at, &s.id, window, cx));
                        true
                    }
                    _ => !this.can_reconnect,
                });
                if done.unwrap_or(true) {
                    return;
                }
            }
        });
    }

    fn restart_server(&mut self, _: &RestartServer, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_server(self.here.clone(), window, cx);
    }

    fn replace_server(&mut self, at: Address, window: &mut Window, cx: &mut Context<Self>) {
        self.replacing = Some(at.clone());
        cx.spawn_in(window, async move |this, cx| {
            let to = at.clone();
            let done = cx.background_executor().spawn(async move { ottertty_client::update(&to) }).await;
            let done = match done {
                // A server that can't keep programs yet.
                Err(Error::Api(e)) if e.code == ErrorCode::UnknownMethod => {
                    let to = at.clone();
                    let list = cx.background_executor().spawn(async move { session::list(&to) });
                    let list = SessionList { sessions: list.await.unwrap_or_default() };
                    let lost: Vec<String> = ottertty_client::lost(&list).into_iter().map(|(_, text)| text).collect();
                    let mut text = String::from(
                        "The running server is older and ends all programs this one time. Sessions, history and agents come back.",
                    );
                    if !lost.is_empty() {
                        text += &format!("\n\nThese don't come back by themselves:\n{}", lost.join("\n"));
                    }
                    let answer = cx.update(|window, cx| {
                        let buttons = ["Restart", "Cancel"];
                        window.prompt(PromptLevel::Warning, "Restart the server?", Some(&text), &buttons, cx)
                    });
                    let Ok(answer) = answer else { return };
                    if answer.await != Ok(0) {
                        let _ = this.update(cx, |this, _| this.replacing = None);
                        return;
                    }
                    cx.background_executor().spawn(async move { ottertty_client::end_and_restart(&at) }).await
                }
                done => done,
            };
            let text = match done {
                Ok(()) => "The server is up to date.".into(),
                Err(e) => format!("Can't restart the server: {e:#}."),
            };
            let _ = this.update(cx, |this, cx| {
                this.replacing = None;
                this.say(text, cx);
            });
        })
        .detach();
    }

    /// Says once for every computer if its server was built from other sources than this window.
    fn offer_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        static ASKED: Mutex<Vec<Address>> = Mutex::new(vec![]);
        let at = self.here.clone();
        {
            let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
            if asked.contains(&at) {
                return;
            }
            asked.push(at.clone());
        }
        let to = at.clone();
        let build = cx.background_executor().spawn(async move { session::build(&to) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(build) = build.await else { return };
            if build == ottertty_server::BUILD {
                return;
            }
            let handle = cx.window_handle();
            if ask::is_free(handle, cx).await.is_err() {
                return;
            }
            if let Some(host) = at.host().cloned() {
                let _ = this.update_in(cx, |this, window, cx| this.offer_host_update(at, host, window, cx));
                return;
            }
            if build.is_empty() {
                let text = "The server is from an older version. \"Restart Server\" in the palette replaces it.";
                let _ = this.update(cx, |this, cx| this.say_for(text.into(), Duration::from_secs(12), cx));
                return;
            }
            let answer = cx.update(|window, cx| {
                let text = "It is from another version than this window. All programs go on.";
                window.prompt(PromptLevel::Info, "Update the server?", Some(text), &["Update", "Later"], cx)
            });
            let Ok(answer) = answer else { return };
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| this.replace_server(at, window, cx));
            }
        })
        .detach();
    }

    /// Asks whether to put this window's version on another computer, and lets its server follow.
    fn offer_host_update(&mut self, at: Address, host: Host, window: &mut Window, cx: &mut Context<Self>) {
        let name = called(&at, cx).unwrap_or_else(|| host.to_string());
        let title = format!("Update ottertty on {name}?");
        let text = "It is another version than this window. If programs there can't go on, you are asked again.";
        let answer = window.prompt(PromptLevel::Info, &title, Some(text), &["Update", "Later"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            // Some megabytes can take minutes on a slow line.
            let text = format!("Updating ottertty on {name}…");
            let _ = this.update(cx, |this, cx| this.say_for(text, Duration::from_secs(3600), cx));
            let done = cx.background_executor().spawn(async move { install::install(&host, None) }).await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok(_) => this.replace_server(at, window, cx),
                Err(e) => this.say_for(format!("{e:#}"), Duration::from_secs(12), cx),
            });
        })
        .detach();
    }

    /// Finds or creates another session after the connection was lost.
    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.can_reconnect = false;
        logins::want(&self.here, window, cx);
        self.notice = Some("Starting…".into());
        let id = self.workspace.as_ref().map(|w| w.session.id.clone()).unwrap_or_default();
        let (at, to) = (self.here.clone(), self.here.clone());
        self.open(at, move || session::reopen(&to, Some(&id)), "Can't start a session", window, cx);
    }

    /// Shows the session that `find` returns, which runs on another thread.
    pub(crate) fn open(
        &mut self,
        at: Address,
        find: impl FnOnce() -> ottertty_client::Result<SessionInfo> + Send + 'static,
        failure: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opening = cx.background_executor().spawn(async move { find() });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let opened = opening.await;
            let _ = this.update_in(cx, |this, window, cx| match opened {
                Ok(s) => this.show(&at, &s.id, window, cx),
                Err(e) => this.failed(&at, format!("{failure}: {e:#}."), window, cx),
            });
        })
        .detach();
    }

    /// Shows a message for a moment.
    pub(crate) fn say(&mut self, text: String, cx: &mut Context<Self>) {
        self.say_for(text, MESSAGE, cx);
    }

    pub(crate) fn say_for(&mut self, text: String, time: Duration, cx: &mut Context<Self>) {
        let hide = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| {
                this.message = None;
                cx.notify();
            });
        });
        self.message = Some((text, hide));
        cx.notify();
    }

    /// Asks the server for a change, made from the focused pane's ID.
    pub(crate) fn change(&mut self, call: impl FnOnce(&Workspace) -> Option<Call>) {
        if let Some(w) = &self.workspace
            && let Some(call) = call(w)
        {
            w.change(call);
        }
    }

    pub(crate) fn focus(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = &mut self.workspace {
            w.focus(pane);
        }
        self.sync(window, cx);
    }

    fn focus_side(&mut self, side: Side) {
        self.change(|w| Some(Call::PaneFocus(FocusParams { target: target(w.pane()), side: Some(side) })));
    }

    /// Trades places with the neighbor on that side. A floating pane has none.
    fn swap_side(&mut self, side: Side) {
        self.change(|w| {
            let params = SwapParams { target: target(w.pane()), with: None, side: Some(side) };
            w.tab().floating.is_none().then_some(Call::PaneSwap(params))
        });
    }

    pub(crate) fn limits(&self, window: &Window, cx: &App) -> Limits {
        let scale = window.scale_factor();
        // All panes have the same font.
        let cell = self.views.values().next().map_or(size(px(8.), px(16.)), |v| v.read(cx).fonts.cell);
        Limits {
            gap: (cx.global::<Settings>().config.ui.panes.gap_in * scale).round().max(scale.round().max(1.)) as i32,
            min_width: (f32::from(cell.width) * scale * MIN_CELLS.0) as i32,
            min_height: (f32::from(cell.height) * scale * MIN_CELLS.1) as i32,
        }
    }

    fn split(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let direction = if matches!(side, Side::Left | Side::Right) { Direction::Row } else { Direction::Column };
        let Some(w) = &self.workspace else { return };
        // A zoomed pane covers more than it will have.
        let room = w.tab().zoomed
            || self.arrangement.pane(w.tab().under()).is_some_and(|r| self.limits(window, cx).can_split(r, direction));
        if !room {
            return self.say("This pane is too small to split.".into(), cx);
        }
        self.change(|w| {
            let program = Program::default();
            Some(Call::PaneSplit(SplitParams { target: target(w.pane()), side, program, focus: true }))
        });
    }

    /// Closes the focused pane. Asks first if that would end more than an idle shell.
    fn close_pane(&mut self, _: &ClosePane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.workspace.as_ref().map(|w| w.pane().to_owned()) else { return window.remove_window() };
        let call = Call::PaneClose(PaneParams { target: target(&pane) });
        self.close_all("pane", vec![pane], call, window, cx);
    }

    /// Shows the tab `by` places away, going around at the ends.
    fn step_tab(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &self.workspace else { return };
        let tabs = &w.session.tabs;
        let now = tabs.iter().position(|t| t.id == w.tab().id).unwrap_or(0) as isize;
        self.select_tab((now + by).rem_euclid(tabs.len() as isize) as usize, window, cx);
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.workspace.as_ref().and_then(|w| w.session.tabs.get(index)).map(|t| t.active_pane.clone());
        if let Some(pane) = pane {
            self.focus(&pane, window, cx);
        }
    }

    /// The color that marks this window's session: the accent from the settings, else
    /// the one the sidebar gives it, else one of the theme's.
    fn accent(&self, basic: &[Hsla; 16], cx: &App) -> Hsla {
        if let Some(accent) = cx.global::<Settings>().config.accent {
            return crate::rows::color(accent);
        }
        let id = self.workspace.as_ref().map(|w| w.session.id.as_str()).unwrap_or_default();
        let place = self.places().get(id).copied().unwrap_or_else(|| sessions::color(id));
        basic[place]
    }

    /// Shows the session `by` places away, going around at the ends.
    fn step_session(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.workspace.as_ref().map(|w| w.session.id.clone()) else { return };
        let all = self.sessions();
        let next = {
            let sessions: Vec<_> = all.iter().map(|(_, s)| s.clone()).collect();
            sessions::neighbor(&sessions, &current, by).map(|s| s.id.clone())
        };
        self.show_listed(all.into_iter().find(|(_, s)| Some(&s.id) == next.as_ref()), window, cx);
    }

    /// Shows the session at `index`, counting from 0.
    fn pick_session(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.show_listed(self.sessions().into_iter().nth(index), window, cx);
    }

    fn show_listed(&mut self, found: Option<(Address, SessionInfo)>, window: &mut Window, cx: &mut Context<Self>) {
        match found {
            Some((at, s)) => self.show(&at, &s.id, window, cx),
            None => self.say("There is no such session.".into(), cx),
        }
    }

    pub(crate) fn new_session(&mut self, at: Address, window: &mut Window, cx: &mut Context<Self>) {
        logins::want(&at, window, cx);
        let to = at.clone();
        self.open(at, move || session::create(&to), "Can't start a session", window, cx);
    }

    /// Moves a divider next to the focused pane by some cells.
    pub(crate) fn push_divider(
        &mut self,
        direction: Direction,
        forward: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let cells = self.limits(window, cx);
        let by = match direction {
            Direction::Row => cells.min_width as f32 / MIN_CELLS.0 * STEP.0,
            Direction::Column => cells.min_height as f32 / MIN_CELLS.1 * STEP.1,
        };
        let step = if forward { by } else { -by } as i32;
        let both = if direction == Direction::Row { (step, 0) } else { (0, step) };
        if self.push_floating(both, &cells, cx) {
            return;
        }
        let Some(w) = &self.workspace else { return };
        let Some(d) = self.arrangement.divider_of(&w.tab().layout, w.pane(), direction) else { return };
        let (path, weights) = (d.path.clone(), d.moved(step));
        self.set_weights(path, weights, cx);
    }

    fn set_weights(&mut self, path: Vec<usize>, weights: Vec<u32>, cx: &mut Context<Self>) {
        if let Some(w) = &mut self.workspace {
            w.set_weights(path, weights);
        }
        cx.notify();
    }

    fn drag_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.float_dragged(e, window, cx) {
            return;
        }
        let Some(drag) = &mut self.drag else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            // It was released outside of the window.
            return self.drag_end(cx);
        }
        let by = match drag.divider.direction {
            Direction::Row => e.position.x - drag.from.x,
            Direction::Column => e.position.y - drag.from.y,
        };
        drag.weights = drag.divider.moved((f32::from(by) * window.scale_factor()).round() as i32);
        cx.notify();
    }

    fn drag_end(&mut self, cx: &mut Context<Self>) {
        self.float_dropped(cx);
        if let Some(d) = self.drag.take()
            && d.weights != d.divider.moved(0)
        {
            self.set_weights(d.divider.path, d.weights, cx);
        }
    }

    fn resize_font(&mut self, change: impl FnOnce(&Settings) -> Pixels, cx: &mut Context<Self>) {
        let size = change(cx.global::<Settings>()).clamp(px(FONT_SIZES.start), px(FONT_SIZES.end));
        cx.global_mut::<Settings>().font_size = size;
        cx.refresh_windows();
    }

    fn tab_bar(
        &self,
        w: &Workspace,
        colors: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let Colors { fg, bg, accent, muted, hover, .. } = *colors;
        let ui = &cx.global::<Settings>().config.ui;
        let (look, text) = (ui.tabs.clone(), px(ui.font.size));
        let round = px(look.radius);
        let lights = self.lights(&look, window, cx);
        let gap = match (self.own_titlebar, look.fill) {
            (true, true) => Some(self.grip().w(px(40.)).h_full().flex_shrink_0()),
            (true, false) => Some(self.grip().flex_1().h_full()),
            (false, false) if !look.right.is_empty() => Some(div().flex_1()),
            _ => None,
        };
        let chip = {
            let name = sessions::name(&w.session);
            // The chip says which computer the session is on.
            let name = match servers::called_short(&self.here, cx) {
                // The name first: it is what differs, and a long host would push it out.
                Some(host) => format!("{name} · {host}"),
                None => name,
            };
            let toggle = cx.listener(|this, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.toggle_sidebar(&ToggleSidebar, window, cx);
            });
            div()
                .id(("session", 0usize))
                .flex()
                .flex_shrink_0()
                .items_center()
                .mx_2()
                .px_2()
                .map(|d| match look.style {
                    TabStyle::Line => d.my_1().rounded_md().bg(accent).text_color(bg),
                    TabStyle::Pill => d.my(px(5.)).px_3().rounded(round).bg(accent).text_color(bg),
                    TabStyle::Block => d.mx_0().rounded(round).bg(accent).text_color(bg),
                    TabStyle::Plain => d.mx_0().text_color(accent),
                })
                .font_weight(FontWeight::SEMIBOLD)
                .max_w(px(200.))
                .on_mouse_down(MouseButton::Left, toggle)
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(name))
        };
        let tabs = w.session.tabs.iter().enumerate().map(|(i, t)| {
            let current = t.id == w.tab().id;
            let pane = t.active_pane.clone();
            let states = t.panes.iter().filter_map(|p| Some(p.status.as_ref()?.state));
            let state = states.max_by_key(|s| urgency(*s)).filter(|s| *s != State::Idle);
            // A command that failed while the tab was hidden shows ✕ until the tab is shown;
            // the pane's own status says more and comes first.
            let state = state.or_else(|| t.panes.iter().any(|p| w.failed(&p.id)).then_some(State::Error));
            let held = DraggedTab { id: t.id.clone(), name: tab_name(t), colors: (fg, bg) };
            let dropped = cx.listener(move |this, tab: &DraggedTab, _, cx| {
                if let Some(w) = &mut this.workspace {
                    w.move_tab(&tab.id, i);
                }
                cx.notify();
            });
            div()
                .id(("tab", i))
                .flex()
                .min_w_0()
                .when(!look.fill, |d| d.max_w(px(240.)))
                .px_3()
                .items_center()
                .gap_2()
                .text_color(if current { fg } else { muted })
                .map(|d| match look.style {
                    // A line along the edge at the panes marks the session the bar belongs to.
                    TabStyle::Line => d.flex_1().h_full().rounded(round).when(current, |d| {
                        let d = d.bg(bg).border_color(accent);
                        if look.position == Position::Bottom { d.border_t_2() } else { d.border_b_2() }
                    }),
                    TabStyle::Pill => {
                        let paint = if current { accent.opacity(0.25) } else { fg.opacity(0.05) };
                        d.flex_1().my(px(5.)).rounded(round).bg(paint)
                    }
                    TabStyle::Block => {
                        d.flex_1().h_full().rounded(round).when(current, |d| d.bg(accent).text_color(bg))
                    }
                    TabStyle::Plain => d
                        .when(look.fill, |d| d.flex_1())
                        .h_full()
                        .px_2()
                        .gap_1()
                        .when(current, |d| d.text_color(accent).font_weight(FontWeight::BOLD)),
                })
                .when_some(hover.filter(|_| !current), |d, hover| d.hover(move |d| d.bg(hover)))
                .on_drag(held, |tab, _, _, cx| cx.new(|_| TabPreview(tab.name.clone().into(), tab.colors)))
                .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(fg.opacity(0.15)))
                .on_drop(dropped)
                .when(!current, |d| {
                    let beside = t.active_pane.clone();
                    d.drag_over::<DraggedPane>(move |style, _, _, _| style.bg(accent.opacity(0.3))).on_drop(
                        cx.listener(move |this, held: &DraggedPane, _, _| {
                            this.put_beside(&held.id, beside.clone(), Side::Right)
                        }),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.focus(&pane, window, cx);
                    }),
                )
                .map(|d| match &look.item {
                    Some(_) => {
                        let drawn = self.widgets.shown.get(&Slot::Tab(t.id.clone()));
                        d.child(self.drawn(drawn, &format!("tab {}", t.id), colors, cx))
                    }
                    None => d
                        .when(look.numbers, |d| d.child(div().flex_shrink_0().opacity(0.6).child((i + 1).to_string())))
                        .children(state.map(|s| div().flex_shrink_0().text_color(colors.state(s)).child(sign(s))))
                        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(tab_name(t)))
                        .when(t.zoomed, |d| d.child(div().flex_shrink_0().child("⤢")))
                        // A hidden one is easy to forget.
                        .when(t.floats.len() > usize::from(t.floating.is_some()), |d| {
                            d.child(div().flex_shrink_0().child("❐"))
                        }),
                })
        });
        let new = cx.listener(|this, _: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            this.new_tab(&NewTab, window, cx);
        });
        // Widgets say this in their own way.
        let waiting = Some(self.waiting()).filter(|n| *n > 0 && look.right.is_empty()).map(|n| {
            let open = cx.listener(|this, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_inbox(&OpenInbox, window, cx);
            });
            div()
                .flex()
                .flex_1()
                .flex_shrink_0()
                .items_center()
                .justify_end()
                .px_3()
                .whitespace_nowrap()
                .text_color(colors.state(State::Blocked))
                .on_mouse_down(MouseButton::Left, open)
                .child(format!("{n} waiting"))
        });
        div()
            .flex()
            .w_full()
            .h(px(look.height))
            .flex_shrink_0()
            .gap(px(look.gap))
            .text_size(text)
            .text_color(fg)
            .bg(colors.bar)
            .children(lights)
            .children(self.place(Place::TabsLeft, colors, cx))
            .child(chip)
            .children(tabs)
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .text_color(muted)
                    .on_mouse_down(MouseButton::Left, new)
                    .drag_over::<DraggedPane>(move |style, _, _, _| style.bg(accent.opacity(0.3)))
                    .on_drop(cx.listener(|this, held: &DraggedPane, _, _| this.put_in_new_tab(&held.id, None)))
                    .child("+"),
            )
            // An empty part of the bar moves the window, if there is nothing else to take it by.
            .children(gap)
            .children(waiting)
            .children(self.place(Place::TabsRight, colors, cx).map(|w| div().flex_shrink_0().px_2().child(w)))
    }

    fn new_tab(&mut self, _: &NewTab, _: &mut Window, _: &mut Context<Self>) {
        self.change(|w| {
            let (session, program) = (w.session.id.clone(), Program::default());
            Some(Call::TabCreate(CreateTabParams { session, label: None, program, focus: true }))
        });
    }

    fn open_palette(&mut self, _: &OpenPalette, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let commands = COMMANDS.iter().filter(|c| c.name != "command_palette");
        let mut items: Vec<_> = commands
            .map(|c| Item {
                title: c.title.into(),
                note: shortcut(&*(c.action)(), window, cx),
                value: Pick::Command(c.name),
            })
            .collect();
        // Functions without a label have no name to show.
        for (_, job) in &cx.global::<Settings>().loaded.binds {
            if let Job::Function(index, Some(label)) = job {
                let note = shortcut(&RunFunction { index: *index }, window, cx);
                items.push(Item { title: label.clone(), note, value: Pick::Function(*index) });
            }
        }
        let session = self.workspace.as_ref().map(|w| w.session.id.clone());
        for t in self.workspace.iter().flat_map(|w| &w.session.tabs) {
            items.push(Item { title: tab_name(t), note: "tab".into(), value: Pick::Pane(t.active_pane.clone()) });
        }
        for (at, s) in self.sessions().into_iter().filter(|(_, s)| Some(&s.id) != session.as_ref()) {
            let note = servers::called_short(&at, cx).map_or("session".into(), |h| format!("session on {h}"));
            items.push(Item { title: sessions::name(&s), note, value: Pick::Session(at, s.id) });
        }
        self.ask("Type a command, a tab or a session", String::new(), Some(items), None, window, cx);
    }

    /// Opens the palette, with a list or to ask for a name.
    pub(crate) fn ask(
        &mut self,
        prompt: impl Into<SharedString>,
        text: String,
        items: Option<Vec<Item<Pick>>>,
        naming: Option<Naming>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The palette that was open ends, and a theme it previewed goes back.
        self.unpreview(cx);
        let look = settings::appearance(window, cx);
        let colors = (crate::rows::color(look.foreground), crate::rows::color(look.background));
        let palette = cx.new(|cx| Palette::new(prompt, text, items, colors, 0, cx));
        let done = cx.subscribe_in(&palette, window, move |this, _, outcome: &Outcome<Pick>, window, cx| {
            // Only the themes show something while the list is moved through.
            if let Outcome::Moved(_) = outcome {
                return;
            }
            this.close_palette(window, cx);
            match (outcome, &naming) {
                (Outcome::Chosen(pick), _) => this.pick(pick.clone(), window, cx),
                (Outcome::Named(name), Some(naming)) => this.rename(naming.clone(), name, cx),
                _ => {}
            }
        });
        self.palette = Some((palette, done));
        self.sync(window, cx);
    }

    pub(crate) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unpreview(cx);
        self.palette = None;
        self.sync(window, cx);
    }

    /// Brings back the theme that was there before a preview that was not kept.
    fn unpreview(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.theme_before.take() {
            cx.global_mut::<Settings>().theme = before;
            cx.refresh_windows();
        }
        if let Some(before) = self.font_before.take() {
            Self::use_font(before, cx);
        }
        if let Some(before) = self.look_before.take() {
            settings::wear(before, cx);
        }
    }

    /// Opens the palette with every theme; each one shows while the list is moved through.
    fn choose_theme(&mut self, _: &ChooseTheme, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let current = settings::appearance(window, cx);
        let mut items = vec![Item { title: "Follow the system".into(), note: String::new(), value: Pick::Theme(None) }];
        // The current theme is the one selected; the themes come in the order of the settings.
        let current_at = cx.global::<Settings>().loaded.themes.values().position(|t| *t == current);
        for (name, theme) in &cx.global::<Settings>().loaded.themes {
            let note = if theme.dark { "dark" } else { "light" };
            items.push(Item { title: name.clone(), note: note.into(), value: Pick::Theme(Some(name.clone())) });
        }
        // "Follow the system" is the first item, so the themes start at 1.
        let selected = current_at.map_or(0, |at| at + 1);
        let colors = (crate::rows::color(current.foreground), crate::rows::color(current.background));
        let palette = cx.new(|cx| Palette::new("Choose a theme", String::new(), Some(items), colors, selected, cx));
        // What was there before comes back when the palette closes without a choice.
        self.theme_before = Some(cx.global::<Settings>().theme.clone());
        let done = cx.subscribe_in(&palette, window, move |this, _, outcome: &Outcome<Pick>, window, cx| {
            match outcome {
                // Each theme shows in the panes and in the palette while the list is moved through.
                Outcome::Moved(Pick::Theme(name)) => this.preview(name.as_deref(), window, cx),
                Outcome::Moved(_) => {}
                // The choice is kept, so what was there before is dropped.
                Outcome::Chosen(Pick::Theme(name)) => {
                    this.theme_before = None;
                    this.close_palette(window, cx);
                    this.keep(name.as_deref(), cx);
                }
                _ => this.close_palette(window, cx),
            }
        });
        self.palette = Some((palette, done));
        self.sync(window, cx);
    }

    /// The same for looks.
    fn use_font(name: Option<String>, cx: &mut App) {
        cx.global_mut::<Settings>().font = name;
        cx.refresh_windows();
    }

    fn choose_font(&mut self, _: &ChooseFont, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let theme = settings::appearance(window, cx);
        let colors = (crate::rows::color(theme.foreground), crate::rows::color(theme.background));
        let names = settings::terminal_fonts(cx);
        let s = cx.global::<Settings>();
        let before = s.font.clone();
        let own = s.config.font_family.clone().unwrap_or_default();
        let at = before.as_ref().and_then(|b| names.iter().position(|n| n == b)).map_or(0, |i| i + 1);
        let mut items = vec![Item { title: "As in config.lua".into(), note: own, value: Pick::Font(None) }];
        items.extend(names.into_iter().map(|n| Item {
            title: n.clone(),
            note: String::new(),
            value: Pick::Font(Some(n)),
        }));
        self.font_before = Some(before);
        let palette = cx.new(|cx| Palette::new("Choose a font", String::new(), Some(items), colors, at, cx));
        let done =
            cx.subscribe_in(&palette, window, move |this, _, outcome: &Outcome<Pick>, window, cx| match outcome {
                Outcome::Moved(Pick::Font(name)) => Self::use_font(name.clone(), cx),
                Outcome::Moved(_) => {}
                Outcome::Chosen(Pick::Font(name)) => {
                    this.font_before = None;
                    this.close_palette(window, cx);
                    this.pick(Pick::Font(name.clone()), window, cx);
                }
                _ => this.close_palette(window, cx),
            });
        self.palette = Some((palette, done));
        self.sync(window, cx);
    }

    fn choose_look(&mut self, _: &ChooseLook, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let theme = settings::appearance(window, cx);
        let colors = (crate::rows::color(theme.foreground), crate::rows::color(theme.background));
        let s = cx.global::<Settings>();
        let (own, before) = (s.config.look.clone(), s.look.clone());
        let mut items = vec![Item { title: "As in config.lua".into(), note: own.clone(), value: Pick::Look(None) }];
        let names = s.loaded.looks.keys();
        items.extend(names.map(|n| Item { title: n.clone(), note: String::new(), value: Pick::Look(Some(n.clone())) }));
        let at = before.as_ref().and_then(|b| s.loaded.looks.keys().position(|n| n == b)).map_or(0, |i| i + 1);
        self.look_before = Some(before);
        let palette = cx.new(|cx| Palette::new("Choose a look", String::new(), Some(items), colors, at, cx));
        let done =
            cx.subscribe_in(&palette, window, move |this, _, outcome: &Outcome<Pick>, window, cx| match outcome {
                Outcome::Moved(Pick::Look(name)) => settings::wear(name.clone(), cx),
                Outcome::Moved(_) => {}
                Outcome::Chosen(Pick::Look(name)) => {
                    this.look_before = None;
                    this.close_palette(window, cx);
                    this.pick(Pick::Look(name.clone()), window, cx);
                }
                _ => this.close_palette(window, cx),
            });
        self.palette = Some((palette, done));
        self.sync(window, cx);
    }

    /// Shows a theme in all the panes and in the palette while the list is moved through.
    fn preview(&mut self, name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let theme = name.and_then(|name| cx.global::<Settings>().loaded.themes.get(name).cloned());
        cx.global_mut::<Settings>().theme = theme;
        let look = settings::appearance(window, cx);
        let colors = (crate::rows::color(look.foreground), crate::rows::color(look.background));
        if let Some((palette, _)) = &self.palette {
            palette.update(cx, |palette, cx| palette.set_colors(colors, cx));
        }
        cx.refresh_windows();
    }

    /// Keeps the chosen theme and says which line of the settings keeps it for good.
    fn keep(&mut self, name: Option<&str>, cx: &mut Context<Self>) {
        let Some(name) = name else {
            // Following the system needs no line in the settings.
            cx.global_mut::<Settings>().theme = None;
            return;
        };
        let Some(theme) = cx.global::<Settings>().loaded.themes.get(name).cloned() else { return };
        let slot = if theme.dark { "dark" } else { "light" };
        cx.global_mut::<Settings>().theme = Some(theme);
        self.say(format!("To keep it: ottertty.theme.{slot} = \"{name}\" in config.lua"), cx);
    }

    pub(crate) fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            // The focus is back in the terminal once this has been drawn.
            Pick::Command(name) => self.run_command(name, window, cx),
            Pick::Function(index) => self.run_function(&RunFunction { index }, window, cx),
            Pick::Pane(pane) => self.go(&pane, window, cx),
            Pick::Session(at, id) => self.show(&at, &id, window, cx),
            Pick::Window(at, id) => windows::present(at, id, cx),
            Pick::Host(at) => self.connect(at, window, cx),
            Pick::Port(local, remote) => self.add_port(local, remote, None, cx),
            Pick::NameHost(at) => self.ask_host_name(&at, window, cx),
            Pick::Forget(at) => self.forget(&at, window, cx),
            Pick::Theme(name) => self.keep(name.as_deref(), cx),
            Pick::Font(name) => {
                Self::use_font(name.clone(), cx);
                if let Some(name) = name {
                    self.say(format!("To keep it: ottertty.font.family = \"{name}\" in config.lua"), cx);
                }
            }
            Pick::Look(name) => {
                settings::wear(name.clone(), cx);
                if let Some(name) = name {
                    self.say(format!("To keep it: ottertty.look = \"{name}\" in config.lua"), cx);
                }
            }
            Pick::Agent(agent) => self.start_agent(&agent, window, cx),
            Pick::AgentInWorktree { agent, name, directory } => {
                self.start_agent_in_worktree(&agent, &name, &directory, cx)
            }
            Pick::Reopen(at, id) => self.reopen(at, Some(id), window, cx),
            Pick::Find(text) => self.search_everywhere(text, window, cx),
            Pick::Found { pane, text } => {
                self.finding = Some((pane.clone(), text));
                self.go(&pane, window, cx);
                self.sync(window, cx);
            }
            Pick::SendTo { pane, text } => self.send_to(&pane, &text, window, cx),
        }
    }

    fn run_command(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(action) = action(name) {
            window.dispatch_action(action, cx);
        }
    }

    fn rename(&mut self, naming: Naming, name: &str, cx: &mut Context<Self>) {
        if let Naming::Host(at) = naming {
            return self.name_host(at, name, cx);
        }
        let label = (!name.is_empty()).then(|| name.to_owned());
        self.change(|w| {
            Some(match naming {
                Naming::Session => Call::SessionRename(RenameParams { session: w.session.id.clone(), label }),
                Naming::Tab => Call::TabRename(RenameTabParams { tab: w.tab().id.clone(), label }),
                Naming::Host(_) => return None,
            })
        });
    }

    fn ask_name(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &self.workspace else { return };
        let (prompt, label) = match naming {
            Naming::Session => ("Name of the session", &w.session.label),
            Naming::Tab => ("Name of the tab", &w.tab().label),
            Naming::Host(at) => return self.ask_host_name(&at, window, cx),
        };
        self.ask(prompt, label.clone().unwrap_or_default(), None, Some(naming), window, cx);
    }

    /// Runs a function from the settings and does what it asked for.
    fn run_function(&mut self, run: &RunFunction, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current();
        let effects = cx.global::<Settings>().loaded.call(run.index, current);
        self.take_effects(effects, window, cx);
    }

    /// What code in the settings may know about the focused pane.
    pub(crate) fn current(&self) -> Current {
        let pane = self.workspace.as_ref().and_then(|w| w.tab().panes.iter().find(|p| p.id == w.pane()));
        let current = pane.map(|p| Current {
            id: p.id.clone(),
            command: p.command.clone(),
            directory: p.directory.clone(),
            title: p.title.clone(),
        });
        current.unwrap_or_default()
    }

    /// Does what code in the settings asked for.
    pub(crate) fn take_effects(
        &mut self,
        effects: Result<Vec<Effect>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let effects = match effects {
            Ok(effects) => effects,
            Err(e) => return self.say(format!("config.lua: {e}"), cx),
        };
        for effect in effects {
            match effect {
                Effect::Command(name) => self.run_command(&name, window, cx),
                Effect::Split { side, program, focus } => self
                    .change(|w| Some(Call::PaneSplit(SplitParams { target: target(w.pane()), side, program, focus }))),
                Effect::Tab { label, program, focus } => self.change(|w| {
                    let session = w.session.id.clone();
                    Some(Call::TabCreate(CreateTabParams { session, label, program, focus }))
                }),
                Effect::Focus(pane) => self.go(&pane, window, cx),
                Effect::Float(program) => self.float(program, false),
                Effect::Send(text) => {
                    self.change(|w| Some(Call::PaneWrite(WriteParams { target: target(w.pane()), text })));
                }
            }
        }
    }

    /// Opens a file of the shown session's computer in the user's editor, in a new tab.
    fn edit_file(&mut self, file: &FileAt, cx: &mut Context<Self>) {
        let command = cx.global::<Settings>().config.edit_at(&file.path, file.line, file.column);
        let label = file.path.rsplit('/').next().map(Into::into);
        self.change(|w| {
            let directory = w.session.panes().find(|p| p.id == w.pane()).map(|p| p.directory.clone());
            let program = Program { command, directory, ..Program::default() };
            Some(Call::TabCreate(CreateTabParams { session: w.session.id.clone(), label, program, focus: true }))
        });
    }

    /// Opens the settings in the user's editor, in a new tab.
    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = config::path() else { return };
        let create = || {
            std::fs::create_dir_all(path.parent()?).ok()?;
            use std::io::Write;
            // Only if there is none, even one that appears right now.
            let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path);
            file.and_then(|mut f| f.write_all(include_bytes!("default.lua"))).ok()
        };
        create();
        if !path.exists() {
            return self.say(format!("Can't create {}.", path.display()), cx);
        }
        let command = cx.global::<Settings>().config.edit(&path.to_string_lossy());
        let program = Program { command, ..Program::default() };
        let tab = |session| CreateTabParams { session, label: Some("settings".into()), program, focus: true };
        if self.here.host().is_none() {
            return self.change(|w| Some(Call::TabCreate(tab(w.session.id.clone()))));
        }
        // The file is this computer's, so the window goes to a session here.
        let home = self.local();
        let to = home.clone();
        let params = tab(String::new());
        let open = move || {
            let s = session::open(&to, None)?;
            let params = CreateTabParams { session: s.id.clone(), ..params };
            Client::connect(&to)?.call::<PanePlace>(Call::TabCreate(params))?;
            Ok(s)
        };
        self.open(home, open, "Can't open the settings", window, cx);
    }

    /// The panes of the current tab and the dividers between them, below the tab bar.
    fn panes(
        &mut self,
        around: Edges<Pixels>,
        colors: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let limits = self.limits(window, cx);
        let mut moves = std::mem::take(&mut self.moves);
        if let Some((scene, known)) = self.scene() {
            let motion = &cx.global::<Settings>().config.motion;
            moves.begin(scene, known, motion, self.drag.is_some(), window, cx);
        }
        let Some(w) = &self.workspace else { return vec![] };
        let (tab, scale, view) = (w.tab(), window.scale_factor(), window.viewport_size());
        let look = cx.global::<Settings>().config.ui.panes.clone();
        let accent = colors.accent;
        let device = |p: Pixels| (f32::from(p) * scale).round() as i32;
        let area = Rect {
            x: device(around.left),
            y: device(around.top),
            width: (device(view.width) - device(around.left) - device(around.right)).max(0),
            height: (device(view.height) - device(around.top) - device(around.bottom)).max(0),
        };
        let gap = device(px(look.gap_out));
        let tiled = Rect {
            x: area.x + gap,
            y: area.y + gap,
            width: (area.width - gap * 2).max(0),
            height: (area.height - gap * 2).max(0),
        };
        let mut layout = tab.layout.clone();
        if tab.zoomed {
            layout = LayoutInfo::Pane { pane: tab.under().to_owned() };
        } else if let Some(d) = &self.drag {
            set_weights(&mut layout, &d.divider.path, &d.weights);
        }
        let arrangement = Arrangement::new(&layout, tiled, &limits);
        let logical = |v: i32| px(v as f32 / scale);
        let place =
            |r: Rect| div().absolute().left(logical(r.x)).top(logical(r.y)).w(logical(r.width)).h(logical(r.height));
        let mut out = moves.ghosts(false, colors);
        // With nowhere to carry a pane to, it needs no handle.
        let handles = arrangement.panes.len() > 1 || w.session.tabs.len() > 1 || self.sidebar;
        for (id, r) in &arrangement.panes {
            let Some(view) = self.views.get(id) else { continue };
            let Some(info) = tab.panes.iter().find(|p| p.id == *id) else { continue };
            let handle = handles.then(|| Self::handle(id, tab_name_of(info), group(id), colors));
            let worn = self.worn(info, tab, (false, arrangement.panes.len() == 1), colors, cx);
            let under = worn.dress.theme.as_ref().map_or(colors.bg, |t| crate::rows::color(t.background));
            let (over, on, area) = (id.clone(), id.clone(), *r);
            let carried = cx.listener(move |this, e: &DragMoveEvent<DraggedPane>, _, cx| {
                this.carried_over(&over, area, &limits, e, cx);
            });
            let landed = cx.listener(move |this, held: &DraggedPane, _, cx| this.land(held, &on, cx));
            let mark = self.landing_mark(id, accent, cx);
            let (grouped, id) = (group(id), id.clone());
            let focus = cx.listener(move |this, _: &MouseDownEvent, window, cx| this.focus(&id, window, cx));
            let radius = px(look.radius);
            let shade = (worn.dim > 0.).then(|| div().absolute().inset_0().rounded(radius).bg(under.opacity(worn.dim)));
            // A line along the top edge marks the focused pane when the tab shows more than one.
            let marked = worn.line.then(|| div().absolute().top_0().left_0().right_0().h(px(2.)).bg(accent));
            let drawn = |b: &(Paint, f32)| colors.border(&b.0, b.1, look.radius);
            let whole = size(logical(r.width), logical(r.height));
            let edge = px(worn.inset);
            let within = size(whole.width - edge * 2., whole.height - edge * 2.);
            let spot = moves.spot(
                &info.id,
                *r,
                Skin { view: view.clone(), inside: Bounds::new(point(edge, edge), within), under, radius: look.radius },
            );
            let (before, share) = moves.border(&info.id, worn.border.as_ref());
            let before = before.as_ref().map(drawn).map(|b| div().absolute().inset_0().opacity(1. - share).child(b));
            let border = worn
                .border
                .as_ref()
                .map(drawn)
                .map(|b| div().absolute().inset_0().when(share < 1., |d| d.opacity(share)).child(b));
            let title = worn.title.as_ref().map(|t| {
                let inside = match t {
                    Above::Text(text) => div().child(text.clone()).into_any_element(),
                    Above::Widget(drawn) => self.drawn(drawn, &format!("title {}", info.id), colors, cx),
                };
                pane_title(inside, px(look.radius - worn.inset).max(px(0.)), colors)
            });
            let inside = div()
                .absolute()
                .map(|d| match spot.moving {
                    // As large as it will be, while the frame around it is on its way.
                    true => d.left(edge).top(edge).w(within.width).h(within.height),
                    false => d.inset(edge),
                })
                .flex()
                .flex_col()
                .children(title)
                .child(div().flex_1().min_h_0().relative().child(div().absolute().inset_0().child(view.clone())));
            dress_up(view, worn.dress, cx);
            out.push(
                place(spot.rect)
                    .when(spot.moving, |d| d.bg(under))
                    .overflow_hidden()
                    .rounded(radius)
                    .when(look.shadow, |d| d.shadow_lg())
                    .when(worn.opacity * spot.opacity < 1., |d| d.opacity(worn.opacity * spot.opacity))
                    .capture_any_mouse_down(focus)
                    .child(inside)
                    .children(shade)
                    .children(marked)
                    .children(before)
                    .children(border)
                    .children(handle)
                    .children(mark)
                    .group(grouped)
                    .on_drag_move(carried)
                    .on_drop(landed)
                    .into_any_element(),
            );
        }
        for d in &arrangement.dividers {
            if look.gap_in == 0. {
                out.push(place(d.area).bg(colors.border).into_any_element());
            }
            let (cursor, grab) = match d.direction {
                Direction::Row => (CursorStyle::ResizeLeftRight, size(GRAB, px(0.))),
                Direction::Column => (CursorStyle::ResizeUpDown, size(px(0.), GRAB)),
            };
            let divider = d.clone();
            let press = cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if e.click_count == 2 {
                    this.drag = None;
                    return this.set_weights(divider.path.clone(), divider.even(), cx);
                }
                this.drag = Some(Drag { weights: divider.moved(0), divider: divider.clone(), from: e.position });
            });
            out.push(
                div()
                    .absolute()
                    .left(logical(d.area.x) - grab.width)
                    .top(logical(d.area.y) - grab.height)
                    .w(logical(d.area.width) + grab.width * 2.)
                    .h(logical(d.area.height) + grab.height * 2.)
                    .occlude()
                    .cursor(cursor)
                    .on_mouse_down(MouseButton::Left, press)
                    .into_any_element(),
            );
        }
        self.arrangement = arrangement;
        self.moves = moves;
        out.extend(self.floating(area, colors, window, cx));
        out
    }
}

/// Tells a terminal how to fit its frame, before it draws itself.
pub(crate) fn dress_up(view: &Entity<TerminalView>, dress: Dress, cx: &mut App) {
    if view.read(cx).dress != dress {
        view.update(cx, |v, _| v.dress = dress);
    }
}

/// The line above a pane that says what is in it.
fn pane_title(title: AnyElement, radius: Pixels, colors: &Colors) -> Div {
    div()
        .flex_shrink_0()
        .h(px(20.))
        .px_2()
        .flex()
        .items_center()
        .rounded_t(radius)
        .text_size(px(11.))
        .text_color(colors.muted)
        .bg(colors.bar)
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(title))
}

/// What a pane is called: its title, or else its program.
pub(crate) fn tab_name_of(p: &PaneInfo) -> String {
    if p.title.is_empty() { &p.command } else { &p.title }.clone()
}

/// The name under which the parts of a pane know that the mouse is on it.
fn group(pane: &str) -> SharedString {
    format!("pane {pane}").into()
}

/// The palette's items for agents, in their order.
fn agent_items(found: &[Agent]) -> Vec<Item<Pick>> {
    found
        .iter()
        .map(|agent| Item {
            title: agent.name.clone(),
            note: agent.command.join(" "),
            value: Pick::Agent(agent.clone()),
        })
        .collect()
}

/// The palette's items for agents in a worktree of their own, in their order.
fn worktree_agent_items(found: &[Agent], name: &str, directory: &str) -> Vec<Item<Pick>> {
    found
        .iter()
        .map(|agent| Item {
            title: agent.name.clone(),
            note: agent.command.join(" "),
            value: Pick::AgentInWorktree { agent: agent.clone(), name: name.into(), directory: directory.into() },
        })
        .collect()
}

/// The label, or what the focused pane shows.
pub fn tab_name(t: &TabInfo) -> String {
    let pane = t.panes.iter().find(|p| p.id == t.under());
    let shown = pane.map(|p| if p.title.is_empty() { &p.command } else { &p.title });
    t.label.as_ref().or(shown).cloned().unwrap_or_default()
}

/// Shapes differ, not only colors.
pub(crate) fn sign(s: State) -> &'static str {
    match s {
        State::Blocked => "▲",
        State::Error => "✕",
        State::Done => "✓",
        State::Working => "●",
        State::Idle => "○",
    }
}

pub(crate) fn blend(a: Hsla, b: Hsla, share: f32) -> Hsla {
    a.blend(b.opacity(share))
}

/// What shows through the window: nothing when it is opaque, else what is behind
/// it, blurred when the settings ask for it.
fn background(look: &WindowLook) -> WindowBackgroundAppearance {
    match (look.opacity >= 1., look.blur) {
        (true, _) => WindowBackgroundAppearance::Opaque,
        (false, true) => WindowBackgroundAppearance::Blurred,
        (false, false) => WindowBackgroundAppearance::Transparent,
    }
}

/// Puts the host's name in front of `text`, joined by `sep`, so that a title, a chip or a
/// notice says where it comes from. A local server changes nothing.
fn with_host(host: Option<&str>, sep: &str, text: &str) -> String {
    match host {
        Some(host) => format!("{host}{sep}{text}"),
        None => text.to_string(),
    }
}

fn strip(color: u32) -> Div {
    div().absolute().bottom_0().w_full().p_2().occlude().bg(rgb(color)).text_color(white()).text_sm()
}

/// A button of the greeting: it has to read as a button and take the pointer.
fn welcome_button(
    colors: &Colors,
    label: &'static str,
    press: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(colors.fg.opacity(0.25))
        .bg(blend(colors.bg, colors.fg, 0.2))
        .text_color(colors.fg)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, press)
        .child(label)
}

impl Render for WindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = settings::appearance(window, cx);
        let settings = cx.global::<Settings>();
        let (opacity, ui) = (settings.config.window.opacity, settings.config.ui.clone());
        let (backing, font) = (background(&settings.config.window), dress::family(settings));
        if self.backing != backing {
            self.backing = backing;
            window.set_background_appearance(backing);
        }
        let colors = Colors::new(&look, &ui.colors, |basic| self.accent(basic, cx));
        self.run_widgets(&ui, window, cx);
        let waiting = self.waiting() > 0;
        // The bar is always there, unless the settings ask it to hide with one tab.
        let auto = matches!(cx.global::<Settings>().config.tab_bar, TabBar::Auto);
        let hidden = ui.tabs.position == Position::Hidden;
        let bar = self.workspace.as_ref().filter(|w| !auto || w.session.tabs.len() > 1 || waiting);
        let bar = bar.filter(|_| !hidden || self.peeking).map(|w| self.tab_bar(w, &colors, window, cx));
        // The sidebar takes a strip at one side; the bar and the panes sit beside it.
        let mut around = Edges::<Pixels>::default();
        if self.sidebar {
            let side = if ui.sidebar.side == Edge::Left { &mut around.left } else { &mut around.right };
            *side = px(ui.sidebar.width);
        }
        let (left, right) = (around.left, around.right);
        match ui.tabs.position {
            _ if bar.is_none() => {}
            Position::Top => around.top = px(ui.tabs.height),
            Position::Bottom => around.bottom = px(ui.tabs.height),
            // It comes over the panes, so that nothing moves.
            Position::Hidden => {}
        }
        // Without tabs at the top there is still a place to take the window by.
        let own = self.has_lights(window);
        let bare = (own && around.top.is_zero()).then(|| {
            around.top = TITLEBAR;
            self.grip().absolute().top_0().left(left).right(right).h(TITLEBAR).bg(colors.bg)
        });
        if own {
            self.center_lights(around.top, window);
        }
        let status = self.status_bar(&ui.status, &colors, cx).map(|line| {
            let place = div().absolute().left(left).right(right).h(px(ui.status.height));
            if ui.status.position == Position::Top {
                let at = around.top;
                around.top += px(ui.status.height);
                place.top(at).child(line)
            } else {
                let at = around.bottom;
                around.bottom += px(ui.status.height);
                place.bottom(at).child(line)
            }
        });
        let hints = self.key_hints(around, &colors, cx);
        let panes = self.panes(around, &colors, window, cx);
        let bar = bar.map(|bar| {
            let place = div().absolute().left(left).right(right);
            let place = if ui.tabs.position == Position::Bottom { place.bottom_0() } else { place.top_0() };
            place.when(hidden, |d| d.occlude().shadow_lg()).child(bar)
        });
        let (over, bar) = if hidden { (bar, None) } else { (None, bar) };
        let notice = self.notice.clone().map(|text| {
            div()
                .absolute()
                // The sidebar stays free: other sessions may still be there.
                .left(left)
                .top_0()
                .right(right)
                .bottom_0()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .occlude()
                .bg(hsla(0., 0., 0., 0.7))
                .text_color(white())
                .child(div().max_w_full().text_center().child(text))
        });
        let problems = (!self.problems.is_empty()).then(|| {
            let dismiss = cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.problems.clear();
                cx.stop_propagation();
                cx.notify();
            });
            strip(0x8c2f39)
                .on_mouse_down(MouseButton::Left, dismiss)
                .child("There are problems in config.lua. Click to dismiss.")
                .children(self.problems.iter().cloned())
        });
        // The greeting sits above everything but the palette, and takes no focus, so the
        // keyboard stays with the terminal.
        let greeting = self.welcome.as_ref().map(|agents| {
            let done = cx.listener(|this, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.end_welcome(cx);
            });
            let teach = cx.listener(|this, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.install_skill(&InstallSkill, window, cx);
                this.end_welcome(cx);
            });
            let offer = welcome::offer(agents);
            let buttons = div()
                .flex()
                .justify_end()
                .gap_2()
                .pt_2()
                .when(offer.is_some(), |d| d.child(welcome_button(&colors, "Set Up", teach)))
                .child(welcome_button(&colors, if offer.is_some() { "Not Now" } else { "OK" }, done));
            div()
                .absolute()
                .bottom_3()
                .left_3()
                .right_3()
                .flex()
                .flex_col()
                .occlude()
                .rounded_md()
                .border_1()
                .border_color(colors.fg.opacity(0.25))
                .bg(blend(colors.bg, colors.fg, 0.1))
                .p_3()
                .text_sm()
                .text_color(colors.fg)
                .child(GREETING)
                .child("Closing the window leaves your programs running.")
                .children(offer.map(|text| div().child(text)))
                .child(buttons)
        });
        let (down, share) = self.moves.palette(self.palette.is_some());
        if cx.global::<Settings>().stats {
            self.moves.count();
        }
        if self.moves.is_busy() {
            window.request_animation_frame();
        }
        let palette = self.palette.as_ref().map(|(p, _)| {
            let close = cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_palette(window, cx));
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(60.) + down)
                .when(share < 1., |d| d.opacity(share))
                .on_mouse_down(MouseButton::Left, close)
                .child(p.clone())
        });
        let message = self.message.as_ref().map(|(text, _)| strip(0x3b4252).child(text.clone()));
        div()
            .size_full()
            .relative()
            // Below 1 the background lets what is behind the window show through.
            .bg(colors.backdrop.opacity(opacity))
            .when_some(font, |d, font| d.font_family(font))
            .map(|d| Self::keyboard(d, cx))
            // The mouse can be over a pane that doesn't have the focus.
            .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, _, cx| {
                for view in this.views.values() {
                    view.update(cx, |v, cx| v.point_at_link(e.modifiers, cx));
                }
            }))
            .on_action(cx.listener(|_, _: &CloseWindow, window, _| window.remove_window()))
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::open_palette))
            .on_action(cx.listener(Self::choose_theme))
            .on_action(cx.listener(Self::choose_look))
            .on_action(cx.listener(Self::choose_font))
            .on_action(cx.listener(Self::open_inbox))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::next_waiting))
            .on_action(cx.listener(Self::new_agent))
            .on_action(cx.listener(Self::new_agent_in_worktree))
            .on_action(cx.listener(Self::send_selection))
            .on_action(cx.listener(Self::review_changes))
            .on_action(cx.listener(Self::install_skill))
            .on_action(cx.listener(Self::connect_host))
            .on_action(cx.listener(Self::new_window))
            .on_action(cx.listener(Self::session_in_window))
            .on_action(cx.listener(Self::find_everywhere))
            .on_action(cx.listener(Self::forget_host))
            .on_action(cx.listener(Self::rename_host))
            .on_action(cx.listener(Self::forward_port))
            .on_action(cx.listener(Self::restart_server))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::run_function))
            .on_action(cx.listener(|this, _: &RenameTab, window, cx| this.ask_name(Naming::Tab, window, cx)))
            .on_action(cx.listener(|this, _: &RenameSession, window, cx| this.ask_name(Naming::Session, window, cx)))
            .on_action(cx.listener(|this, _: &MoveToNewTab, _, _| {
                if let Some(pane) = this.workspace.as_ref().map(|w| w.pane().to_owned()) {
                    this.put_in_new_tab(&pane, None);
                }
            }))
            .on_action(cx.listener(Self::close_pane))
            .on_action(cx.listener(Self::reopen_last))
            .on_action(cx.listener(Self::ask_reopen))
            .on_action(cx.listener(|this, _: &NewSession, window, cx| this.new_session(this.here.clone(), window, cx)))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| this.split(Side::Right, window, cx)))
            .on_action(cx.listener(|this, _: &SplitLeft, window, cx| this.split(Side::Left, window, cx)))
            .on_action(cx.listener(|this, _: &SplitUp, window, cx| this.split(Side::Up, window, cx)))
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| this.split(Side::Down, window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.step_tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| this.step_tab(-1, window, cx)))
            .on_action(cx.listener(|this, a: &SelectTab, window, cx| this.select_tab(a.index, window, cx)))
            .on_action(cx.listener(|this, _: &NextSession, window, cx| this.step_session(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousSession, window, cx| this.step_session(-1, window, cx)))
            .on_action(cx.listener(|this, a: &SelectSession, window, cx| this.pick_session(a.index, window, cx)))
            .on_action(cx.listener(|this, _: &LastTab, window, cx| {
                let last = this.workspace.as_ref().map_or(0, |w| w.session.tabs.len() - 1);
                this.select_tab(last, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusLeft, _, _| this.focus_side(Side::Left)))
            .on_action(cx.listener(|this, _: &FocusRight, _, _| this.focus_side(Side::Right)))
            .on_action(cx.listener(|this, _: &FocusUp, _, _| this.focus_side(Side::Up)))
            .on_action(cx.listener(|this, _: &FocusDown, _, _| this.focus_side(Side::Down)))
            .on_action(cx.listener(|this, _: &MoveLeft, _, _| this.swap_side(Side::Left)))
            .on_action(cx.listener(|this, _: &MoveRight, _, _| this.swap_side(Side::Right)))
            .on_action(cx.listener(|this, _: &MoveUp, _, _| this.swap_side(Side::Up)))
            .on_action(cx.listener(|this, _: &MoveDown, _, _| this.swap_side(Side::Down)))
            .on_action(cx.listener(|this, _: &DividerLeft, w, cx| this.push_divider(Direction::Row, false, w, cx)))
            .on_action(cx.listener(|this, _: &DividerRight, w, cx| this.push_divider(Direction::Row, true, w, cx)))
            .on_action(cx.listener(|this, _: &DividerUp, w, cx| this.push_divider(Direction::Column, false, w, cx)))
            .on_action(cx.listener(|this, _: &DividerDown, w, cx| this.push_divider(Direction::Column, true, w, cx)))
            .on_action(cx.listener(Self::toggle_floating))
            .on_action(cx.listener(Self::new_floating))
            .on_action(cx.listener(Self::put_in_layout))
            .on_action(cx.listener(|this, _: &TurnLayout, _, _| {
                // With one pane there is nothing to turn.
                this.change(|w| {
                    let split = matches!(w.tab().layout, LayoutInfo::Split { .. });
                    split.then(|| Call::PaneTurn(PaneParams { target: target(w.pane()) }))
                });
            }))
            .on_action(cx.listener(|this, _: &ZoomPane, _, cx| {
                if this.zoom_floating(cx) {
                    return;
                }
                this.change(|w| Some(Call::PaneZoom(ZoomParams { target: target(w.pane()), zoomed: None })));
            }))
            .on_action(cx.listener(|this, _: &LargerFont, _, cx| this.resize_font(|s| s.font_size + px(1.), cx)))
            .on_action(cx.listener(|this, _: &SmallerFont, _, cx| this.resize_font(|s| s.font_size - px(1.), cx)))
            .on_action(cx.listener(|this, _: &DefaultFont, _, cx| this.resize_font(|s| px(s.config.font_size), cx)))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.can_reconnect && e.keystroke.key == "enter" {
                    this.reconnect(window, cx);
                }
            }))
            .on_mouse_move(cx.listener(Self::drag_move))
            .when(hidden, |d| {
                let edge = px(ui.tabs.height) + PEEK * 2.;
                d.on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                    let peeking = e.position.y < if this.peeking { edge } else { PEEK };
                    if this.peeking != peeking {
                        this.peeking = peeking;
                        cx.notify();
                    }
                }))
            })
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.drag_end(cx)))
            .children(bare)
            .children(bar)
            .children(status)
            .children(panes)
            .children(over)
            // Above the panes, so that the divider grabs under it don't take its clicks.
            .children(self.sidebar.then(|| self.sidebar(&colors, window, cx)))
            .children(greeting)
            .children(notice)
            .children(palette)
            .children(hints)
            .children(message)
            .children(problems)
            .children(self.edges(window))
    }
}

#[cfg(test)]
mod tests {
    use super::with_host;

    #[test]
    fn it_says_where_text_comes_from() {
        assert_eq!(with_host(None, " · ", "api"), "api");
        assert_eq!(with_host(Some("dev"), " · ", "api"), "dev · api");
        assert_eq!(with_host(Some("me@dev"), ": ", "api"), "me@dev: api");
    }
}
