//! What was closed and can be opened again. It is only kept in memory: closing a pane removes
//! its history from the disk.
use crate::{outbox::Reply, store};
use ottertty_core::{self as core, Id};
use ottertty_proto::api::{ClosedInfo, ClosedKind};
use std::time::{Duration, Instant};

const MOST: usize = 20;
const MOST_HISTORY: usize = 64 << 20;
/// How long a server without sessions stays for someone who closed the last one by mistake.
pub const REGRET: Duration = Duration::from_secs(300);

pub struct SavedPane {
    /// The one it had.
    pub id: Id,
    pub pane: store::Pane,
    pub title: String,
    pub program: String,
    /// None until its thread has sent it, or has ended without.
    pub history: Option<Vec<u8>>,
}

pub struct Entry {
    pub id: u64,
    when: Instant,
    pub place: core::Closed,
    pub panes: Vec<SavedPane>,
    /// Who wants it back but came before the history.
    pub waiting: Option<Reply>,
}

impl Entry {
    pub fn is_complete(&self) -> bool {
        self.panes.iter().all(|p| p.history.is_some())
    }

    pub fn describe(&self) -> ClosedInfo {
        let focused = self.place.focused();
        let main = self.panes.iter().find(|p| p.id == focused).or(self.panes.first());
        let kind = if self.place.is_pane() {
            ClosedKind::Pane
        } else if self.place.is_tab() {
            ClosedKind::Tab
        } else {
            ClosedKind::Session
        };
        ClosedInfo {
            id: self.id.to_string(),
            kind,
            session: self.place.session.to_string(),
            session_label: self.place.label.clone(),
            tab_label: self.place.tab_label().map(Into::into),
            title: main.map(|p| p.title.clone()).unwrap_or_default(),
            command: main.map(|p| p.program.clone()).unwrap_or_default(),
            directory: main.map(|p| p.pane.directory.to_string_lossy().into_owned()).unwrap_or_default(),
            panes: self.panes.len(),
            seconds_ago: self.when.elapsed().as_secs(),
        }
    }
}

/// The newest at the end.
#[derive(Default)]
pub struct ClosedList {
    entries: Vec<Entry>,
    last_id: u64,
}

impl ClosedList {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn add(&mut self, place: core::Closed, panes: Vec<SavedPane>) {
        self.last_id += 1;
        self.entries.push(Entry { id: self.last_id, when: Instant::now(), place, panes, waiting: None });
        self.trim();
    }

    pub fn list(&self) -> Vec<ClosedInfo> {
        self.entries.iter().rev().filter(|e| e.waiting.is_none()).map(Entry::describe).collect()
    }

    /// The one with this ID, or the newest.
    pub fn find(&mut self, id: Option<&str>) -> Option<&mut Entry> {
        let free = self.entries.iter_mut().filter(|e| e.waiting.is_none());
        free.rev().find(|e| id.is_none_or(|id| e.id.to_string() == id))
    }

    pub fn take(&mut self, id: u64) -> Option<Entry> {
        self.entries.iter().position(|e| e.id == id).map(|i| self.entries.remove(i))
    }

    pub fn put_back(&mut self, entry: Entry) {
        let at = self.entries.partition_point(|e| e.id < entry.id);
        self.entries.insert(at, entry);
    }

    /// Takes in the history of a pane. Without one, the pane's thread has ended, so none will
    /// come. Returns the entry that somebody waits for, if it is complete now.
    pub fn history(&mut self, pane: Id, history: Option<Vec<u8>>) -> Option<Entry> {
        let e = self.entries.iter_mut().find(|e| e.panes.iter().any(|p| p.id == pane))?;
        let p = e.panes.iter_mut().find(|p| p.id == pane)?;
        p.history = Some(p.history.take().or(history).unwrap_or_default());
        let (id, ready) = (e.id, e.waiting.is_some() && e.is_complete());
        if ready {
            return self.take(id);
        }
        self.trim();
        None
    }

    /// Tells the others about a new ID.
    pub fn rename(&mut self, old: Id, new: Id) {
        self.entries.iter_mut().for_each(|e| e.place.rename(old, new));
    }

    /// Forgets the oldest, but never the newest or one that somebody waits for.
    fn trim(&mut self) {
        let size = |e: &Entry| e.panes.iter().filter_map(|p| p.history.as_ref()).map(Vec::len).sum::<usize>();
        let mut total: usize = self.entries.iter().map(size).sum();
        while self.entries.len() > 1 && (self.entries.len() > MOST || total > MOST_HISTORY) {
            let last = self.entries.len() - 1;
            let Some(i) = self.entries[..last].iter().position(|e| e.waiting.is_none()) else { return };
            total -= size(&self.entries.remove(i));
        }
    }
}
