//! What the programs in one pane say about themselves: the records of OSC 7501, revision 0.4.
//! <https://www.superlogical.com/rex/docs/build/program-status>
//!
//! The rules for keeping records and their test are ported from kitty's `program_status.py`,
//! Copyright 2026 Kovid Goyal, GPL-3.0-only.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MAX_RECORDS: usize = 256;
const MAX_SEGMENT: usize = 32;
const MAX_DEPTH: usize = 8;
const MAX_APP: usize = 32;
const MAX_TITLE: usize = 192;
const MAX_MESSAGE: usize = 2048;

/// Later ones are more urgent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum State {
    #[default]
    Idle,
    Working,
    Done,
    Error,
    Blocked,
}

impl State {
    /// Ends with its program. The others stay until the user has seen them.
    fn is_transient(self) -> bool {
        matches!(self, State::Idle | State::Working | State::Blocked)
    }
}

/// What a blocked program needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Need {
    Permission,
    Question,
    Auth,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Names separated by slashes. Empty for the program itself.
    pub id: String,
    pub state: State,
    pub need: Option<Need>,
    /// In percent.
    pub progress: Option<u8>,
    pub app: String,
    pub title: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    /// Replaces the record with the same ID completely.
    Set(Record),
    /// Removes a record and those beneath it. An empty ID removes all.
    Clear(String),
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("{0}")]
pub struct Invalid(&'static str);

impl Report {
    /// Checks the limits of the specification, and removes what could make a text misleading.
    pub fn check(self) -> Result<Self, Invalid> {
        let name = |s: &str| {
            let ok = |c: char| c.is_ascii_alphanumeric() || "_.+-".contains(c);
            (1..=MAX_SEGMENT).contains(&s.len()) && s.chars().all(ok)
        };
        let id_ok = |id: &str| id.is_empty() || (id.split('/').count() <= MAX_DEPTH && id.split('/').all(name));
        let bad_id = Invalid("an ID is up to 8 names of 1 to 32 letters, digits, _, ., + or -, separated by slashes");
        let r = match self {
            Report::Clear(id) => return if id_ok(&id) { Ok(Report::Clear(id)) } else { Err(bad_id) },
            Report::Set(r) => r,
        };
        if !id_ok(&r.id) {
            return Err(bad_id);
        }
        if r.title.len() > MAX_TITLE || r.message.len() > MAX_MESSAGE {
            return Err(Invalid("a title has up to 192 bytes, and a message up to 2048"));
        }
        if r.title.chars().chain(r.message.chars()).any(char::is_control) {
            return Err(Invalid("a title or message can't contain control characters"));
        }
        let running = matches!(r.state, State::Working | State::Blocked);
        Ok(Report::Set(Record {
            need: r.need.filter(|_| r.state == State::Blocked),
            progress: r.progress.filter(|p| running && *p <= 100),
            app: if r.app.len() <= MAX_APP && name(&r.app) { r.app } else { String::new() },
            title: visible(&r.title),
            message: visible(&r.message),
            ..r
        }))
    }
}

/// Without characters that are invisible or change the direction of the text around them.
fn visible(text: &str) -> String {
    let hidden = |c: char| {
        matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    text.chars().filter(|c| !hidden(*c)).collect()
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    record: Record,
    /// The process group that was in the foreground when the report came.
    group: Option<i32>,
    /// When it last changed, for choosing between equally urgent ones.
    changed: u64,
    /// When it was last reported, even without a change, for making room.
    reported: u64,
}

/// The records of one pane.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Records {
    entries: HashMap<String, Entry>,
    clock: u64,
}

impl Records {
    /// Takes a checked report, and the process group in the foreground when it came. Like all
    /// changes here, returns whether anything is different now.
    pub fn apply(&mut self, report: Report, group: Option<i32>) -> bool {
        let record = match report {
            Report::Clear(id) => return self.retain(|e| !is_beneath(&e.record.id, &id)),
            Report::Set(r) => r,
        };
        self.clock += 1;
        let now = self.clock;
        if let Some(e) = self.entries.get_mut(&record.id) {
            (e.reported, e.group) = (now, group);
            if e.record == record {
                return false;
            }
            (e.changed, e.record) = (now, record);
            return true;
        }
        if self.entries.len() >= MAX_RECORDS {
            let oldest = self.entries.values().min_by_key(|e| e.reported).map(|e| e.record.id.clone());
            oldest.map(|id| self.entries.remove(&id));
        }
        self.entries.insert(record.id.clone(), Entry { record, group, changed: now, reported: now });
        true
    }

    /// A shell shows its prompt again, or the pane's program has ended.
    pub fn ended(&mut self) -> bool {
        self.retain(|e| !e.record.state.is_transient())
    }

    /// Forgets what programs that no longer exist were doing.
    pub fn check_groups(&mut self, exists: impl Fn(i32) -> bool) -> bool {
        self.retain(|e| !e.record.state.is_transient() || e.group.is_none_or(&exists))
    }

    /// Whether [`check_groups`](Self::check_groups) could change anything.
    pub fn needs_check(&self) -> bool {
        self.entries.values().any(|e| e.group.is_some() && e.record.state.is_transient())
    }

    /// The user has looked at the pane. What has ended is forgotten, but a program that gave its
    /// name and still runs, such as an agent, now waits for the user.
    pub fn seen(&mut self, exists: impl Fn(i32) -> bool) -> bool {
        let mut waits = false;
        if let Some(e) = self.entries.get_mut("")
            && !e.record.state.is_transient()
            && !e.record.app.is_empty()
            && e.group.is_some_and(exists)
        {
            self.clock += 1;
            e.changed = self.clock;
            e.record = Record {
                app: std::mem::take(&mut e.record.app),
                title: std::mem::take(&mut e.record.title),
                ..Record::default()
            };
            waits = true;
        }
        self.retain(|e| e.record.state.is_transient()) || waits
    }

    /// The record to show for the pane, with the app it may have from a record above it.
    pub fn most_urgent(&self) -> Option<Record> {
        let e = self.entries.values().max_by_key(|e| (e.record.state, e.changed))?;
        Some(Record { app: self.app(&e.record), ..e.record.clone() })
    }

    fn app(&self, record: &Record) -> String {
        let mut id = record.id.as_str();
        let mut app = &record.app;
        while app.is_empty() && !id.is_empty() {
            id = id.rsplit_once('/').map_or("", |(above, _)| above);
            app = self.entries.get(id).map_or(app, |e| &e.record.app);
        }
        app.clone()
    }

    fn retain(&mut self, keep: impl Fn(&Entry) -> bool) -> bool {
        let before = self.entries.len();
        self.entries.retain(|_, e| keep(e));
        self.entries.len() != before
    }
}

fn is_beneath(id: &str, above: &str) -> bool {
    above.is_empty() || id.strip_prefix(above).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, state: State) -> Record {
        Record { id: id.into(), state, ..Record::default() }
    }

    fn set(r: &mut Records, id: &str, state: State) -> bool {
        r.apply(Report::Set(record(id, state)), None)
    }

    fn clear(r: &mut Records, id: &str) -> bool {
        r.apply(Report::Clear(id.into()), None)
    }

    fn ids(r: &Records) -> Vec<&str> {
        let mut all: Vec<_> = r.entries.values().collect();
        all.sort_by_key(|e| e.changed);
        all.iter().map(|e| e.record.id.as_str()).collect()
    }

    /// kitty's test_program_status_records.
    #[test]
    fn records_follow_the_specification() {
        let mut r = Records::default();
        let app = |id: &str, state, app: &str| Report::Set(Record { app: app.into(), ..record(id, state) });
        assert!(r.apply(app("", State::Working, "deploy"), None));
        assert!(!r.apply(app("", State::Working, "deploy"), None));
        assert!(set(&mut r, "us-east", State::Working));
        assert!(set(&mut r, "eu-west", State::Blocked));
        assert!(r.apply(app("eu-west/db", State::Working, "psql"), None));
        assert_eq!(ids(&r), ["", "us-east", "eu-west", "eu-west/db"]);
        let apps = |r: &Records, id: &str| r.app(&r.entries[id].record);
        assert_eq!(
            ["", "us-east", "eu-west", "eu-west/db"].map(|i| apps(&r, i)),
            ["deploy", "deploy", "deploy", "psql"]
        );
        assert_eq!(r.most_urgent().unwrap().id, "eu-west");
        // A report replaces its record completely.
        set(&mut r, "", State::Working);
        assert_eq!(apps(&r, ""), "");
        assert!(!clear(&mut r, "eu"));
        assert!(clear(&mut r, "eu-west"));
        assert_eq!(ids(&r), ["us-east", ""]);
        clear(&mut r, "");
        assert_eq!(r.most_urgent(), None);

        for (id, s) in
            [("", State::Working), ("a", State::Blocked), ("b", State::Idle), ("c", State::Done), ("d", State::Error)]
        {
            set(&mut r, id, s);
        }
        assert_eq!(r.most_urgent().unwrap().id, "a");
        assert!(r.ended());
        assert_eq!(ids(&r), ["c", "d"]);
        assert_eq!(r.most_urgent().unwrap().id, "d");
        assert!(!r.ended());
        assert!(r.seen(|_| true));
        assert_eq!(r.most_urgent(), None);

        for i in 0..MAX_RECORDS {
            set(&mut r, &format!("r{i}"), State::Idle);
        }
        set(&mut r, "r0", State::Working);
        set(&mut r, "new", State::Idle);
        assert_eq!(r.entries.len(), MAX_RECORDS);
        assert!(!r.entries.contains_key("r1") && r.entries.contains_key("r0"));
        // An identical report still counts as recent.
        assert!(!set(&mut r, "r2", State::Idle));
        set(&mut r, "newer", State::Idle);
        assert!(r.entries.contains_key("r2") && !r.entries.contains_key("r3"));
    }

    #[test]
    fn records_end_with_their_process_group() {
        let mut r = Records::default();
        r.apply(Report::Set(record("", State::Working)), Some(7));
        r.apply(Report::Set(record("x", State::Done)), Some(7));
        r.apply(Report::Set(record("y", State::Working)), None);
        assert!(r.needs_check() && !r.check_groups(|g| g == 7));
        assert!(r.check_groups(|_| false));
        assert_eq!(ids(&r), ["x", "y"]);
        assert!(!r.needs_check());
    }

    #[test]
    fn a_named_program_that_still_runs_waits_after_it_was_seen() {
        let agent = |state| Record { app: "agent".into(), message: "end".into(), ..record("", state) };
        for state in [State::Done, State::Error] {
            let mut r = Records::default();
            r.apply(Report::Set(agent(state)), Some(7));
            r.apply(Report::Set(record("task", State::Done)), Some(7));
            assert!(r.seen(|g| g == 7));
            assert_eq!(ids(&r), [""]);
            assert_eq!(r.most_urgent(), Some(Record { message: String::new(), ..agent(State::Idle) }));
            assert!(!r.seen(|_| true));
            assert!(r.check_groups(|_| false));

            r.apply(Report::Set(agent(state)), Some(7));
            assert!(r.seen(|_| false));
            assert_eq!(r.most_urgent(), None);
        }
    }

    #[test]
    fn reports_are_checked_and_cleaned() {
        let check = |r: Record| Report::Set(r).check();
        let long = vec!["a".repeat(32); 8].join("/");
        for (id, ok) in
            [("", true), ("a/b.c", true), (long.as_str(), true), ("/a", false), ("a//b", false), ("a b", false)]
        {
            assert_eq!(check(record(id, State::Idle)).is_ok(), ok, "{id}");
            assert_eq!(Report::Clear(id.into()).check().is_ok(), ok, "{id}");
        }
        assert!(check(record(&format!("{long}/a"), State::Idle)).is_err());
        assert!(check(Record { message: "a\nb".into(), ..Record::default() }).is_err());
        assert!(check(Record { title: "é".repeat(97), ..Record::default() }).is_err());
        let odd = Record {
            message: "safe\u{202e}txt.exe 👩‍💻".into(),
            app: "not a name".into(),
            need: Some(Need::Auth),
            progress: Some(5),
            ..record("", State::Done)
        };
        let clean = Record { message: "safetxt.exe 👩‍💻".into(), ..record("", State::Done) };
        assert_eq!(check(odd), Ok(Report::Set(clean)));
    }
}
