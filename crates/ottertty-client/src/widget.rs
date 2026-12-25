//! Widgets: functions in the settings that say what a part of the window shows. They get a
//! copy of what is going on and return a tree, which is copied into plain data.
use crate::look::{Tint, Title, Ui};
use mlua::{Function, Lua, Table};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

/// Something to show, as the settings name it.
#[derive(Clone, Debug, PartialEq)]
pub enum Widget {
    /// One of the ready ones, by name.
    Ready(String),
    Function(Function),
    /// Runs again after so many seconds, too.
    Every(u64, Function),
    /// Always the same tree.
    Fixed(Table),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    Command(String),
    Function(Function),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Row,
    Column,
    Text(String),
    /// The drawing itself.
    Icon(&'static str),
    IconFile(PathBuf),
    Button,
    /// Takes the room that is left.
    Space,
    /// From 0 to 1.
    Progress(f32),
    Image(PathBuf),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub color: Option<Tint>,
    pub background: Option<Tint>,
    pub border: Option<Tint>,
    /// At the sides, and above and below.
    pub padding: Option<(f32, f32)>,
    pub gap: Option<f32>,
    pub radius: Option<f32>,
    pub width: Option<f32>,
    pub size: Option<f32>,
    pub bold: Option<bool>,
    pub hover_color: Option<Tint>,
    pub hover_background: Option<Tint>,
    pub tooltip: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub style: Style,
    pub children: Vec<Node>,
    pub on_click: Option<Click>,
    pub on_right_click: Option<Click>,
}

/// What widgets can know. Whatever is in here makes them run again when it changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    /// "normal", "zoomed" or "floating".
    pub mode: &'static str,
    /// The name of the other computer that the session is on.
    pub host: Option<String>,
    pub waiting: usize,
    /// The ID of the shown session.
    pub session: String,
    pub sessions: Vec<SessionNote>,
    pub tabs: Vec<TabNote>,
    /// Those of the tab on screen.
    pub panes: Vec<PaneNote>,
    pub agents: Vec<AgentNote>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionNote {
    pub id: String,
    pub name: String,
    pub directory: String,
    pub host: Option<String>,
    pub status: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabNote {
    pub id: String,
    pub title: String,
    pub active: bool,
    pub zoomed: bool,
    /// It has a floating pane, on screen or hidden.
    pub floating: bool,
    pub status: Option<&'static str>,
    /// The ID of its focused pane.
    pub pane: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaneNote {
    pub id: String,
    pub command: String,
    pub directory: String,
    pub title: String,
    pub active: bool,
    pub floating: bool,
    pub status: Option<&'static str>,
    /// The git branch of the directory. Only known for the focused pane on this computer.
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentNote {
    pub app: String,
    pub title: String,
    pub message: String,
    pub status: &'static str,
    pub progress: Option<u8>,
    pub pane: String,
    pub session: String,
}

/// The tables that widgets get.
struct Tables {
    all: Table,
    sessions: HashMap<String, Table>,
    tabs: HashMap<String, Table>,
    panes: HashMap<String, Table>,
}

impl Context {
    fn tables(&self, lua: &Lua, time: u64) -> mlua::Result<Tables> {
        macro_rules! table {
            ($from:expr, $($field:ident),*) => {{
                let t = lua.create_table()?;
                $(t.set(stringify!($field), $from.$field.clone())?;)*
                t
            }};
        }
        let all = table!(self, mode, host, waiting);
        all.set("time", time)?;
        let mut tables = Tables { all, sessions: HashMap::new(), tabs: HashMap::new(), panes: HashMap::new() };
        let list = lua.create_table()?;
        for s in &self.sessions {
            let t = table!(s, id, name, directory, host, status);
            t.set("active", s.id == self.session)?;
            if s.id == self.session {
                tables.all.set("session", &t)?;
            }
            list.push(&t)?;
            tables.sessions.insert(s.id.clone(), t);
        }
        tables.all.set("sessions", list)?;
        let list = lua.create_table()?;
        for (i, tab) in self.tabs.iter().enumerate() {
            let t = table!(tab, id, title, active, zoomed, floating, status, pane);
            t.set("number", i + 1)?;
            list.push(&t)?;
            tables.tabs.insert(tab.id.clone(), t);
        }
        tables.all.set("tabs", list)?;
        let list = lua.create_table()?;
        for p in &self.panes {
            let t = table!(p, id, command, directory, title, active, floating, status, branch);
            if p.active {
                tables.all.set("pane", &t)?;
            }
            list.push(&t)?;
            tables.panes.insert(p.id.clone(), t);
        }
        tables.all.set("panes", list)?;
        let list = lua.create_table()?;
        for a in &self.agents {
            list.push(table!(a, app, title, message, status, progress, pane, session))?;
        }
        tables.all.set("agents", list)?;
        Ok(tables)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    StatusLeft,
    StatusCenter,
    StatusRight,
    TabsLeft,
    TabsRight,
    SidebarTop,
    SidebarBottom,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// A place and which of its widgets.
    At(Place, usize),
    /// Things drawn by the settings, by their IDs.
    Tab(String),
    Session(String),
    Pane(String),
}

/// What a widget came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Drawn {
    Nothing,
    Tree(Box<Node>),
    /// Why there is nothing to show.
    Broken(String),
}

struct Entry {
    drawn: Drawn,
    /// How often in a row it failed or was slow.
    strikes: u8,
    ran: u64,
}

/// A widget should not take longer. The window waits for it.
const SLOW: Duration = Duration::from_millis(20);
/// A widget with so many strikes doesn't run again until the settings are read again.
const STRIKES: u8 = 3;

/// The results, kept until something changes.
#[derive(Default)]
pub struct Shown {
    entries: HashMap<Slot, Entry>,
    last: Option<(Context, u64)>,
}

impl Ui {
    /// Every place that has widgets.
    pub fn places(&self) -> [(Place, &[Widget]); 7] {
        [
            (Place::StatusLeft, &self.status.left),
            (Place::StatusCenter, &self.status.center),
            (Place::StatusRight, &self.status.right),
            (Place::TabsLeft, &self.tabs.left),
            (Place::TabsRight, &self.tabs.right),
            (Place::SidebarTop, &self.sidebar.top),
            (Place::SidebarBottom, &self.sidebar.bottom),
        ]
    }

    /// Whether anything runs code to know what it looks like.
    pub fn has_widgets(&self) -> bool {
        self.places().iter().any(|(_, w)| !w.is_empty())
            || self.tabs.item.is_some()
            || self.sidebar.item.is_some()
            || matches!(self.panes.title, Title::Own(_))
    }

    /// How many seconds until a widget may change by itself. `now` is the time of the day.
    pub fn next_run(&self, now: u64) -> u64 {
        let minute = 60 - now % 60;
        let every = self.places().into_iter().flat_map(|(_, w)| w).filter_map(|w| match w {
            Widget::Every(s, _) => Some(s - now % s),
            _ => None,
        });
        every.min().unwrap_or(minute).min(minute)
    }
}

impl Shown {
    pub fn get(&self, slot: &Slot) -> &Drawn {
        self.entries.get(slot).map_or(&Drawn::Nothing, |e| &e.drawn)
    }

    /// Whether there is a reason to run the widgets.
    pub fn is_old(&self, ui: &Ui, c: &Context, now: u64) -> bool {
        self.last.as_ref().is_none_or(|(last, at)| last != c || *at + ui.next_run(*at) <= now)
    }

    /// Runs the widgets for which something has changed. `run` calls one with its arguments,
    /// and `ready` finds one by its name.
    pub fn update(
        &mut self,
        ui: &Ui,
        c: &Context,
        now: u64,
        lua: &Lua,
        ready: impl Fn(&str) -> Option<Function>,
        run: impl Fn(&Source, (&Table, Option<&Table>)) -> Result<Option<Node>, String>,
    ) -> mlua::Result<()> {
        let tables = c.tables(lua, now)?;
        let (all_of_them, minute) = match &self.last {
            Some((last, at)) => (last != c, at / 60 != now / 60),
            None => (true, true),
        };
        let mut wanted = vec![];
        for (place, widgets) in ui.places() {
            for (i, w) in widgets.iter().enumerate() {
                let (source, every) = match w {
                    Widget::Ready(name) => match ready(name) {
                        Some(f) => (Source::Function(f), None),
                        None => continue,
                    },
                    Widget::Function(f) => (Source::Function(f.clone()), None),
                    Widget::Every(s, f) => (Source::Function(f.clone()), Some(*s)),
                    Widget::Fixed(t) => (Source::Fixed(t.clone()), None),
                };
                wanted.push((Slot::At(place, i), source, every, None));
            }
        }
        if let Some(f) = &ui.tabs.item {
            let each = c.tabs.iter().map(|t| (Slot::Tab(t.id.clone()), tables.tabs.get(&t.id)));
            wanted.extend(each.map(|(slot, t)| (slot, Source::Function(f.clone()), None, t)));
        }
        if let Some(f) = &ui.sidebar.item {
            let each = c.sessions.iter().map(|s| (Slot::Session(s.id.clone()), tables.sessions.get(&s.id)));
            wanted.extend(each.map(|(slot, t)| (slot, Source::Function(f.clone()), None, t)));
        }
        if let Title::Own(f) = &ui.panes.title {
            let each = c.panes.iter().map(|p| (Slot::Pane(p.id.clone()), tables.panes.get(&p.id)));
            wanted.extend(each.map(|(slot, t)| (slot, Source::Function(f.clone()), None, t)));
        }
        self.entries.retain(|slot, _| wanted.iter().any(|(s, ..)| s == slot));
        for (slot, source, every, item) in wanted {
            let old = self.entries.remove(&slot);
            let due = old.as_ref().is_none_or(|e| {
                e.strikes < STRIKES && (all_of_them || minute || every.is_some_and(|s| e.ran / s != now / s))
            });
            if !due {
                self.entries.extend(old.map(|e| (slot, e)));
                continue;
            }
            let start = Instant::now();
            // What an item is about comes first, as it matters more to it.
            let result = match item {
                Some(item) => run(&source, (item, Some(&tables.all))),
                None => run(&source, (&tables.all, None)),
            };
            let slow = start.elapsed() > SLOW;
            let strikes = if slow || result.is_err() { old.map_or(0, |e| e.strikes) + 1 } else { 0 };
            let drawn = match result {
                Err(why) => Drawn::Broken(why),
                Ok(_) if slow && strikes >= STRIKES => {
                    Drawn::Broken(format!("it takes longer than {} ms", SLOW.as_millis()))
                }
                Ok(node) => node.map_or(Drawn::Nothing, |n| Drawn::Tree(Box::new(n))),
            };
            self.entries.insert(slot, Entry { drawn, strikes, ran: now });
        }
        self.last = Some((c.clone(), now));
        Ok(())
    }
}

/// Where a tree comes from.
pub enum Source {
    Function(Function),
    Fixed(Table),
}
