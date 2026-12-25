//! What the programs in all sessions say about themselves, and which of it is news.
use crate::Address;
use crate::{Client, Result, sessions};
use crossbeam_channel::{Receiver, unbounded};
use ottertty_proto::api::*;
use std::{
    collections::HashMap,
    thread,
    time::{Duration, Instant},
};

/// Shorter work ends while the user still remembers it.
const LONG_WORK: Duration = Duration::from_secs(10);
/// The shortest time between two notes about one pane.
const PAUSE: Duration = Duration::from_secs(5);

/// A pane that has a status.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub session: String,
    /// The session's name.
    pub session_name: String,
    /// Counted from 1.
    pub tab: usize,
    pub pane: String,
    /// The name the program gives itself, or else its command.
    pub app: String,
    pub status: StatusInfo,
}

/// The name the program gives itself, or else the command that runs it.
pub fn app(pane: &PaneInfo, status: &StatusInfo) -> String {
    if status.app.is_empty() { pane.command.clone() } else { status.app.clone() }
}

/// What there is to say about a status, in a few words.
pub fn text(status: &StatusInfo) -> String {
    let what = match (status.state, status.kind) {
        (State::Blocked, Some(BlockedKind::Permission)) => "needs permission",
        (State::Blocked, Some(BlockedKind::Question)) => "has a question",
        (State::Blocked, Some(BlockedKind::Auth)) => "needs you to sign in",
        (State::Blocked, None) => "needs you",
        (State::Error, _) => "failed",
        (State::Done, _) => "finished",
        (State::Working, _) => "working",
        (State::Idle, _) => "idle",
    };
    let progress = status.progress.map(|p| format!(" {p}%")).unwrap_or_default();
    let more = [&status.message, &status.title].into_iter().find(|t| !t.is_empty());
    format!("{what}{progress}{}", more.map(|m| format!(": {m}")).unwrap_or_default())
}

impl Entry {
    /// What there is to say, in a few words.
    pub fn text(&self) -> String {
        text(&self.status)
    }
}

/// How much a state matters. More is more urgent.
pub fn urgency(s: State) -> u8 {
    match s {
        State::Idle => 0,
        State::Working => 1,
        State::Done => 2,
        State::Error => 3,
        State::Blocked => 4,
    }
}

/// Something for the system to show, or to take back.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Show(Entry),
    /// The note about this pane is out of date.
    Drop(String),
}

pub struct Inbox {
    /// The most urgent first, otherwise in the order of sessions and tabs.
    pub entries: Vec<Entry>,
    /// The last list of sessions from the server.
    pub sessions: Vec<SessionInfo>,
    /// When each pane got its present state, so the sidebar can say for how long.
    pub since: HashMap<String, Instant>,
    news: News,
    updates: Receiver<Vec<SessionInfo>>,
    listener: std::os::unix::net::UnixStream,
}

impl Inbox {
    /// `wake` runs on another thread whenever there is something to [`pump`](Self::pump).
    pub fn open(to: impl Into<Address>, wake: impl Fn() + Send + 'static) -> Result<Self> {
        let mut client = Client::connect(to)?;
        let listener = client.try_clone_socket()?;
        client.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams::default()))?;
        let (tx, updates) = unbounded();
        thread::Builder::new().name("inbox".into()).spawn(move || {
            // Ends with the connection. The window's own connection reports that.
            while let Ok(list) = client.call::<SessionList>(Call::SessionList(Empty {})) {
                // Whatever was announced before this answer is in it already.
                client.take_events();
                if tx.send(list.sessions).is_err() {
                    return;
                }
                wake();
                if client.event().is_err() {
                    return;
                }
            }
        })?;
        Ok(Inbox { entries: vec![], sessions: vec![], since: HashMap::new(), news: News::default(), updates, listener })
    }

    /// Takes in what the server has said. `looking` is the pane the user has in front of them.
    pub fn pump(&mut self, looking: Option<&str>) -> Vec<Note> {
        let now = Instant::now();
        let mut notes = vec![];
        // Collected first, so that `remember` can take `self`.
        let updates: Vec<Vec<SessionInfo>> = self.updates.try_iter().collect();
        for sessions in updates {
            self.remember(sessions, now);
            self.entries = entries(&self.sessions);
            notes.extend(self.news.take(&self.entries, now, looking));
        }
        notes.extend(self.news.due(now, looking));
        notes
    }

    /// Keeps the last list and the time each pane got its state. A pane's time is set
    /// when its state changes, not when its message does, and removed when it has no
    /// status any more.
    fn remember(&mut self, sessions: Vec<SessionInfo>, now: Instant) {
        let before = std::mem::replace(&mut self.sessions, sessions);
        for pane in panes(&self.sessions) {
            let Some(state) = pane.status.as_ref().map(|s| s.state) else { continue };
            let old = panes(&before).find(|p| p.id == pane.id).and_then(|p| p.status.as_ref().map(|s| s.state));
            if old != Some(state) {
                self.since.insert(pane.id.clone(), now);
            }
        }
        // A pane that closed or lost its status doesn't wait for anything.
        self.since.retain(|pane, _| panes(&self.sessions).any(|p| p.id == *pane && p.status.is_some()));
    }

    /// When to pump again even if nothing happens.
    pub fn wait(&self) -> Option<Duration> {
        self.news.wait(Instant::now())
    }
}

/// Programs of several servers in one list, the most urgent first.
pub fn merge<'a>(all: impl IntoIterator<Item = &'a Inbox>) -> Vec<&'a Entry> {
    let mut entries: Vec<_> = all.into_iter().flat_map(|i| &i.entries).collect();
    entries.sort_by_key(|e| std::cmp::Reverse(urgency(e.status.state)));
    entries
}

/// The pane to go to next: the first one that waits, or the one after `current`.
pub fn next<'a>(entries: &[&'a Entry], current: Option<&str>) -> Option<&'a Entry> {
    let waiting: Vec<_> = entries.iter().filter(|e| urgency(e.status.state) >= 2).collect();
    let at = waiting.iter().position(|e| Some(e.pane.as_str()) == current);
    let next = waiting.get(at.map_or(0, |i| (i + 1) % waiting.len()))?;
    (Some(next.pane.as_str()) != current).then_some(**next)
}

/// The panes of all the sessions, in the order of the list.
fn panes(list: &[SessionInfo]) -> impl Iterator<Item = &PaneInfo> {
    list.iter().flat_map(|s| s.panes())
}

impl Drop for Inbox {
    fn drop(&mut self) {
        let _ = self.listener.shutdown(std::net::Shutdown::Both);
    }
}

fn entries(sessions: &[SessionInfo]) -> Vec<Entry> {
    let mut all = vec![];
    for s in sessions {
        for (i, t) in s.tabs.iter().enumerate() {
            for p in &t.panes {
                let Some(status) = p.status.clone() else { continue };
                all.push(Entry {
                    session: s.id.clone(),
                    session_name: sessions::name(s),
                    tab: i + 1,
                    pane: p.id.clone(),
                    app: app(p, &status),
                    status,
                });
            }
        }
    }
    all.sort_by_key(|e| std::cmp::Reverse(urgency(e.status.state)));
    all
}

/// Decides what is worth a note.
#[derive(Default)]
struct News {
    /// What there was at the start is not news.
    started: bool,
    panes: HashMap<String, Known>,
}

#[derive(Default)]
struct Known {
    status: Option<StatusInfo>,
    working_since: Option<Instant>,
    /// Waits until the last note is old enough.
    pending: Option<Entry>,
    noted: Option<Instant>,
    /// The state the visible note is about.
    showing: Option<State>,
}

impl News {
    fn take(&mut self, entries: &[Entry], now: Instant, looking: Option<&str>) -> Vec<Note> {
        let started = std::mem::replace(&mut self.started, true);
        let mut notes = vec![];
        for e in entries {
            let k = self.panes.entry(e.pane.clone()).or_default();
            let old = k.status.replace(e.status.clone());
            let state = e.status.state;
            if state == State::Working {
                k.working_since.get_or_insert(now);
            }
            let same = |a: &StatusInfo| (a.state, &a.id, &a.message) == (state, &e.status.id, &e.status.message);
            let news = match state {
                State::Blocked | State::Error => !old.as_ref().is_some_and(same),
                // OpenCode goes back to "idle" instead of saying "done".
                State::Done | State::Idle => k.working_since.is_some_and(|t| now - t >= LONG_WORK),
                State::Working => false,
            };
            if !matches!(state, State::Working | State::Blocked) {
                k.working_since = None;
            }
            if news && started && looking != Some(e.pane.as_str()) {
                k.pending = Some(e.clone());
            } else if k.pending.as_ref().is_some_and(|p| p.status.state != state) {
                k.pending = None;
            }
        }
        self.panes.retain(|pane, k| {
            let now = entries.iter().find(|e| e.pane == *pane).map(|e| e.status.state);
            if k.showing.is_some() && k.showing != now {
                k.showing = None;
                notes.push(Note::Drop(pane.clone()));
            }
            if now.is_none() {
                (k.status, k.pending, k.working_since) = (None, None, None);
            }
            // Kept for a moment, so that a status that comes and goes can't avoid the pause.
            now.is_some() || k.noted.is_some_and(|t| t.elapsed() < PAUSE)
        });
        notes
    }

    fn due(&mut self, now: Instant, looking: Option<&str>) -> Vec<Note> {
        let mut notes = vec![];
        for (pane, k) in &mut self.panes {
            if looking == Some(pane.as_str()) {
                k.pending = None;
                if k.showing.take().is_some() {
                    notes.push(Note::Drop(pane.clone()));
                }
            } else if k.noted.is_none_or(|t| now - t >= PAUSE)
                && let Some(e) = k.pending.take()
            {
                (k.noted, k.showing) = (Some(now), Some(e.status.state));
                notes.push(Note::Show(e));
            }
        }
        notes
    }

    fn wait(&self, now: Instant) -> Option<Duration> {
        let pending = self.panes.values().filter(|k| k.pending.is_some());
        pending.filter_map(|k| Some((k.noted? + PAUSE).saturating_duration_since(now))).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::slice::from_ref;

    fn entry(pane: &str, state: State, message: &str) -> Entry {
        let status = StatusInfo {
            state,
            kind: None,
            progress: None,
            id: String::new(),
            app: String::new(),
            title: String::new(),
            message: message.into(),
        };
        let [session, session_name, app] = ["s", "api", "x"].map(String::from);
        Entry { session, session_name, tab: 1, pane: pane.into(), app, status }
    }

    struct Test {
        news: News,
        now: Instant,
    }

    impl Test {
        fn new() -> Self {
            let mut t = Test { news: News::default(), now: Instant::now() };
            assert_eq!(t.step(0, &[entry("old", State::Blocked, "")], None), [""; 0]);
            t
        }

        /// What is said `secs` later about these panes.
        fn step(&mut self, secs: u64, entries: &[Entry], looking: Option<&str>) -> Vec<String> {
            self.now += Duration::from_secs(secs);
            let mut notes = self.news.take(entries, self.now, looking);
            notes.extend(self.news.due(self.now, looking));
            let show = |n| match n {
                Note::Show(e) => format!("{} {}", e.pane, e.text()),
                Note::Drop(p) => format!("-{p}"),
            };
            notes.into_iter().map(show).collect()
        }
    }

    #[test]
    fn only_long_work_is_worth_a_note() {
        let mut t = Test::new();
        let (work, done) = (entry("p", State::Working, ""), entry("p", State::Done, "ok"));
        assert_eq!(t.step(0, from_ref(&work), None), [""; 0]);
        assert_eq!(t.step(9, from_ref(&done), None), [""; 0]);
        assert_eq!(t.step(1, from_ref(&work), None), [""; 0]);
        // Being asked something in between is part of the work.
        assert_eq!(t.step(6, &[entry("p", State::Blocked, "?")], None), ["p needs you: ?"]);
        assert_eq!(t.step(1, from_ref(&work), None), ["-p"]);
        assert_eq!(t.step(6, from_ref(&done), None), ["p finished: ok"]);
        assert_eq!(t.step(6, &[done], None), [""; 0]);
        // OpenCode's way to finish. A program that starts idle has not finished anything.
        assert_eq!(t.step(0, &[work, entry("q", State::Idle, "")], None), ["-p"]);
        assert_eq!(t.step(20, &[entry("p", State::Idle, "")], None), ["p idle"]);
    }

    #[test]
    fn what_the_user_looks_at_is_not_news() {
        let mut t = Test::new();
        let ask = |m| [entry("p", State::Blocked, m)];
        assert_eq!(t.step(0, &ask("a"), Some("p")), [""; 0]);
        assert_eq!(t.step(1, &ask("a"), None), [""; 0]);
        assert_eq!(t.step(1, &ask("b"), None), ["p needs you: b"]);
        // Looking at it takes the note away.
        assert_eq!(t.step(1, &ask("b"), Some("p")), ["-p"]);
    }

    #[test]
    fn notes_about_a_pane_keep_a_distance_and_the_last_one_counts() {
        let mut t = Test::new();
        let ask = |m| [entry("p", State::Blocked, m)];
        assert_eq!(t.step(0, &ask("a"), None), ["p needs you: a"]);
        assert_eq!(t.step(1, &ask("b"), None), [""; 0]);
        assert_eq!(t.step(1, &ask("c"), None), [""; 0]);
        assert_eq!(t.news.wait(t.now), Some(Duration::from_secs(3)));
        assert_eq!(t.step(3, &ask("c"), None), ["p needs you: c"]);
        assert_eq!(t.news.wait(t.now), None);
        // Resolved before its time came: nothing to say any more.
        assert_eq!(t.step(1, &ask("d"), None), [""; 0]);
        assert_eq!(t.step(1, &[], None), ["-p"]);
        assert_eq!(t.step(9, &[], None), [""; 0]);
    }
}
