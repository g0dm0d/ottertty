//! What outlives the server: `state.json`, and the history of every pane as text with colors.
//!
//! One thread writes all files, in the order it was asked to.
use anyhow::Context;
use ottertty_core::{self as core, Child, Id, Kind, Layout, Model};
use ottertty_proto::api::{self, LayoutInfo, RestoreSettings, Spot};
use ottertty_vt::Term;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread,
};

/// Raised when older servers could not read the file.
const VERSION: u32 = 1;
/// This file exists while a server is starting.
const STARTING: &str = "starting";

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    version: u32,
    pub sessions: Vec<Session>,
    pub panes: BTreeMap<String, Pane>,
    #[serde(default)]
    pub settings: RestoreSettings,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    id: String,
    label: Option<String>,
    current: String,
    used: u64,
    tabs: Vec<Tab>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    id: String,
    label: Option<String>,
    active: String,
    zoomed: bool,
    layout: LayoutInfo,
    #[serde(default)]
    floats: Vec<(String, Spot)>,
    #[serde(default)]
    floating: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pane {
    pub directory: PathBuf,
    pub size: (u16, u16),
    /// What the pane was opened with. Empty for a shell.
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Continues what ran in it.
    #[serde(default)]
    pub resume: Option<Resume>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resume {
    pub command: Vec<String>,
    pub directory: PathBuf,
}

impl State {
    pub fn new(model: &Model, panes: BTreeMap<String, Pane>, settings: RestoreSettings) -> Self {
        let tab = |t: &core::Tab| Tab {
            id: t.id.to_string(),
            label: t.label.clone(),
            active: t.active.to_string(),
            zoomed: t.zoomed,
            layout: crate::hub::layout(&t.layout),
            floats: t.floats.iter().map(|f| (f.pane.to_string(), crate::hub::spot_info(f.spot))).collect(),
            floating: t.floating.map(|f| f.to_string()),
        };
        let session = |s: &core::Session| Session {
            id: s.id.to_string(),
            label: s.label.clone(),
            current: s.current.to_string(),
            used: s.used,
            tabs: s.tabs.iter().map(tab).collect(),
        };
        State { version: VERSION, sessions: model.sessions().iter().map(session).collect(), panes, settings }
    }

    /// The sessions as they were. Those that make no sense are left out.
    pub fn model(&self) -> Model {
        let tab = |t: &Tab| {
            Some(core::Tab {
                id: Id::parse(Kind::Tab, &t.id)?,
                label: t.label.clone(),
                active: Id::parse(Kind::Pane, &t.active)?,
                zoomed: t.zoomed,
                layout: layout(&t.layout)?,
                floats: t
                    .floats
                    .iter()
                    .map(|(p, s)| Some(core::Float { pane: Id::parse(Kind::Pane, p)?, spot: crate::hub::spot(*s) }))
                    .collect::<Option<_>>()?,
                floating: match &t.floating {
                    Some(f) => Some(Id::parse(Kind::Pane, f)?),
                    None => None,
                },
            })
        };
        let session = |s: &Session| {
            Some(core::Session {
                id: Id::parse(Kind::Session, &s.id)?,
                label: s.label.clone(),
                current: Id::parse(Kind::Tab, &s.current)?,
                used: s.used,
                tabs: s.tabs.iter().map(tab).collect::<Option<_>>()?,
            })
        };
        Model::restore(self.sessions.iter().filter_map(session))
    }
}

fn layout(l: &LayoutInfo) -> Option<Layout> {
    Some(match l {
        LayoutInfo::Pane { pane } => Layout::Pane(Id::parse(Kind::Pane, pane)?),
        LayoutInfo::Split { direction, children, weights } if children.len() == weights.len() => Layout::Split {
            direction: match direction {
                api::Direction::Row => core::Direction::Row,
                api::Direction::Column => core::Direction::Column,
            },
            children: children
                .iter()
                .zip(weights)
                .map(|(c, w)| Some(Child { weight: *w, layout: layout(c)? }))
                .collect::<Option<_>>()?,
        },
        LayoutInfo::Split { .. } => return None,
    })
}

enum Job {
    State(Vec<u8>),
    /// A snapshot of the pane's terminal.
    History(Id, Vec<u8>),
    Forget(Id),
    Done(mpsc::Sender<()>),
}

/// Asks for files to be written. Clones share the thread.
#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
    jobs: mpsc::Sender<Job>,
    history: Arc<AtomicBool>,
    /// The last server ended while it was starting, maybe because of what it started.
    pub careful: bool,
}

impl Store {
    /// The folder with the scripts for shells.
    pub fn scripts(&self) -> PathBuf {
        self.dir.join("shell")
    }

    /// Opens the folder and reads the state in it, if there is any.
    pub fn open(dir: &Path) -> anyhow::Result<(Self, State)> {
        for d in [dir, &dir.join("history")] {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(d)
                .and_then(|()| fs::set_permissions(d, fs::Permissions::from_mode(0o700)))
                .with_context(|| format!("can't use {}", d.display()))?;
        }
        let state = read_state(&dir.join("state.json"))?;
        forget_others(dir, &state);
        let careful = dir.join(STARTING).exists();
        write(&dir.join(STARTING), b"")?;
        let (jobs, todo) = mpsc::channel();
        let history = Arc::new(AtomicBool::new(state.settings.save_history));
        let store = Store { dir: dir.into(), jobs, history, careful };
        let files = store.dir.clone();
        thread::Builder::new().name("store".into()).spawn(move || work(&files, &todo))?;
        Ok((store, state))
    }

    pub fn state(&self, state: &State) {
        self.send(Job::State(serde_json::to_vec_pretty(state).expect("the state is plain data")));
    }

    /// The start went well, whatever comes later.
    pub fn started(&self) {
        let _ = fs::remove_file(self.dir.join(STARTING));
    }

    /// Whether to keep history. The caller has to forget what is there.
    pub fn keep_history(&self, on: bool) {
        self.history.store(on, Relaxed);
    }

    pub fn history(&self, pane: Id, snapshot: Vec<u8>) {
        if !self.history.load(Relaxed) {
            return;
        }
        self.send(Job::History(pane, snapshot));
    }

    pub fn forget(&self, pane: Id) {
        self.send(Job::Forget(pane));
    }

    pub fn read_history(&self, pane: Id) -> Option<Vec<u8>> {
        match fs::read(history_file(&self.dir, pane)) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::warn!(%pane, "can't read the history: {e}");
                None
            }
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Waits until everything asked for so far is on the disk.
    pub fn finish(&self) {
        let (tx, rx) = mpsc::channel();
        self.send(Job::Done(tx));
        let _ = rx.recv();
    }

    fn send(&self, job: Job) {
        // The thread ends only with the last store.
        let _ = self.jobs.send(job);
    }
}

fn history_file(dir: &Path, pane: Id) -> PathBuf {
    dir.join("history").join(pane.as_str())
}

/// A state that can't be read is set aside, so that nothing is lost for good.
fn read_state(path: &Path) -> anyhow::Result<State> {
    let bytes = match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
        r => r.with_context(|| format!("can't read {}", path.display()))?,
    };
    let problem = match serde_json::from_slice::<State>(&bytes) {
        Ok(s) if s.version == VERSION => return Ok(s),
        Ok(s) => format!("it has version {}", s.version),
        Err(e) => e.to_string(),
    };
    let aside = path.with_extension("json.unreadable");
    tracing::error!("can't restore from {}: {problem}. It is now {}", path.display(), aside.display());
    fs::rename(path, &aside).with_context(|| format!("can't rename {}", path.display()))?;
    // Its history is still worth something to whoever repairs it.
    let history = path.with_file_name("history");
    let _ = fs::rename(&history, path.with_file_name("history.unreadable"));
    DirBuilder::new().recursive(true).mode(0o700).create(history)?;
    Ok(State::default())
}

/// Deletes the history of panes that were closed while the server was going away.
fn forget_others(dir: &Path, state: &State) {
    let known: HashSet<&str> = state.panes.keys().map(String::as_str).collect();
    for f in fs::read_dir(dir.join("history")).into_iter().flatten().flatten() {
        if f.file_name().to_str().is_none_or(|n| !known.contains(n)) {
            let _ = fs::remove_file(f.path());
        }
    }
}

fn work(dir: &Path, todo: &mpsc::Receiver<Job>) {
    let mut last = vec![];
    for job in todo {
        let (what, done) = match job {
            Job::State(s) if s == last => continue,
            Job::State(s) => {
                let done = write(&dir.join("state.json"), &s);
                last = s;
                ("the state", done)
            }
            Job::History(pane, snapshot) => {
                let text = Term::restore(&snapshot).and_then(|mut t| t.main_history());
                let text = text.map_err(io::Error::other);
                ("a history", text.and_then(|t| write(&history_file(dir, pane), &t)))
            }
            Job::Forget(pane) => match fs::remove_file(history_file(dir, pane)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                r => ("that a pane is closed", r),
            },
            Job::Done(tx) => {
                let _ = tx.send(());
                continue;
            }
        };
        if let Err(e) = done {
            tracing::error!("can't save {what}: {e}");
        }
    }
}

/// Replaces a file in one step, so a crash leaves the old or the new one.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_added_extension("new");
    let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ottertty_core::Side;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ottertty-store-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn pane() -> Pane {
        Pane { directory: "/".into(), size: (80, 24), command: vec![], env: BTreeMap::new(), resume: None }
    }

    #[test]
    fn sessions_come_back_as_they_were() {
        let dir = folder("back");
        let mut m = Model::default();
        let s = m.create(Some("api".into())).clone();
        let (a, b, c) = (s.active_pane(), Id::new(Kind::Pane), Id::new(Kind::Pane));
        m.split(a, Side::Down, b);
        m.zoom(b, Some(true));
        m.add_tab(s.id, c);
        let floats = [Id::new(Kind::Pane), Id::new(Kind::Pane)];
        for f in floats {
            assert!(m.add_float(a, f));
        }
        m.show_float(floats[0], true);
        m.place_float(floats[1], core::Spot { x: 1, y: 2, width: 3000, height: 4000 });
        let panes = m.sessions()[0].panes().iter().map(|p| (p.to_string(), pane())).collect();
        let state = State::new(&m, panes, RestoreSettings::default());
        let (store, before) = Store::open(&dir).unwrap();
        assert_eq!(before, State::default());
        store.state(&state);
        store.finish();
        assert!(!store.careful);
        let (again, after) = Store::open(&dir).unwrap();
        assert!(again.careful);
        again.started();
        assert!(!Store::open(&dir).unwrap().0.careful);
        assert_eq!(after, state);
        assert_eq!(format!("{:?}", after.model().sessions()), format!("{:?}", m.sessions()));
        assert_eq!(fs::metadata(dir.join("state.json")).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn history_keeps_colors_and_leaves_out_full_screen_programs() {
        let dir = folder("history");
        let (store, _) = Store::open(&dir).unwrap();
        let id = Id::new(Kind::Pane);
        let mut t = Term::new(20, 4).unwrap();
        t.feed(b"\x1b[31mred\x1b[0m\r\nhalf \x1b[?1049h\x1b[2J\x1b[HFULLSCREEN").unwrap();
        store.history(id, t.snapshot().unwrap());
        store.finish();
        let text = String::from_utf8(store.read_history(id).unwrap()).unwrap();
        assert!(text.contains("red") && text.contains("half") && text.contains("\x1b["), "{text:?}");
        assert!(!text.contains("FULL") && !text.contains("1049"), "{text:?}");
        // The state doesn't know this pane, so the next start cleans up.
        let (store, _) = Store::open(&dir).unwrap();
        assert_eq!(store.read_history(id), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_state_is_set_aside() {
        let dir = folder("damaged");
        drop(Store::open(&dir).unwrap());
        for bad in ["{", r#"{"version":99,"sessions":[],"panes":{}}"#] {
            fs::write(dir.join("state.json"), bad).unwrap();
            assert_eq!(Store::open(&dir).unwrap().1, State::default());
            assert_eq!(fs::read_to_string(dir.join("state.json.unreadable")).unwrap(), bad);
            assert!(!dir.join("state.json").exists());
            let _ = fs::remove_dir_all(dir.join("history.unreadable"));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
