//! How programs can be started again: the Program Resume Protocol (OSC 7577), revision 0.6.
//! <https://www.superlogical.com/rex/docs/build/program-resume>
use base64::{
    Engine,
    alphabet::STANDARD,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The longest report we take, and the most words in a command.
pub const MAX_BYTES: usize = 64 << 10;
const MAX_WORDS: usize = 1024;
/// How far a report's time may be from ours, in seconds.
const WINDOW: u64 = 60;
/// A program that ended this shortly before the terminal still counts as running.
const LAST_MOMENTS: Duration = Duration::from_secs(2);
/// How long a program that we started again may take to appear.
const STARTING: Duration = Duration::from_secs(30);
/// Records kept per pane.
const MAX_OWNERS: usize = 64;

const KEYS: &[&str] = &["pid", "time", "mac", "argv", "cwd", "clear", "need"];
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// What a report means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// As if it had never been sent.
    Ignored(&'static str),
    /// It is genuine but can't be used, so what its owner said before no longer holds either.
    Rejected {
        pid: Option<i32>,
        why: &'static str,
    },
    Set {
        pid: i32,
        time: u64,
        command: Vec<String>,
        directory: Option<PathBuf>,
    },
    Clear {
        pid: i32,
        time: u64,
    },
}

/// A secret for one pane: 128 random bits.
pub fn token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system provides random bytes");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Checks a report, given without `7577;`. `now` is in seconds since 1970.
pub fn check(body: &[u8], token: &str, now: u64) -> Checked {
    use Checked::Ignored;
    const MAC: usize = ":mac=".len() + 64;
    let Some((signed, mac)) = body.len().checked_sub(MAC).map(|at| body.split_at(at)) else {
        return Ignored("no mac at the end");
    };
    let hash = Sha256::new().chain_update(signed).chain_update(b":").chain_update(token).finalize();
    let want: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    if mac.strip_prefix(b":mac=") != Some(want.as_bytes()) {
        return Ignored("the mac is wrong");
    }
    let Ok(signed) = std::str::from_utf8(signed) else { return Ignored("not text") };
    let time = signed.split(':').find_map(|p| p.strip_prefix("time=")).and_then(number);
    let Some(time) = time.filter(|t| t.abs_diff(now) <= WINDOW) else {
        return Ignored("the time is missing or too far from ours");
    };
    let pid = signed.split(':').find_map(|p| p.strip_prefix("pid=")).and_then(number);
    let pid = pid.and_then(|p| i32::try_from(p).ok());
    match (pid, parse(signed)) {
        (_, Err(why)) => Checked::Rejected { pid, why },
        (None, _) => Checked::Rejected { pid, why: "no usable pid" },
        (Some(pid), Ok(None)) => Checked::Clear { pid, time },
        (Some(pid), Ok(Some((command, directory)))) => Checked::Set { pid, time, command, directory },
    }
}

fn number(s: &str) -> Option<u64> {
    let fine = s.bytes().all(|b| b.is_ascii_digit()) && !s.starts_with('0');
    s.parse().ok().filter(|_| fine)
}

type Command = (Vec<String>, Option<PathBuf>);

/// The command and directory, or `None` if the report clears them.
fn parse(signed: &str) -> Result<Option<Command>, &'static str> {
    let mut keys: HashMap<&str, &str> = HashMap::new();
    for pair in signed.split(':') {
        let (key, value) = pair.split_once('=').ok_or("a part without \"=\"")?;
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_lowercase()) {
            return Err("a bad key");
        }
        if !value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b)) {
            return Err("a bad value");
        }
        if key == "mac" || keys.insert(key, value).is_some() {
            return Err("a key repeats");
        }
    }
    if keys.get("need").is_some_and(|n| n.split(',').any(|k| !KEYS.contains(&k))) {
        return Err("it needs something we don't have");
    }
    let directory = keys.get("cwd").map(|v| decode(v)).transpose()?.map(PathBuf::from);
    if directory.as_ref().is_some_and(|d| !d.is_absolute()) {
        return Err("the directory is relative");
    }
    match (keys.get("argv"), keys.get("clear")) {
        (None, Some(&"1")) => Ok(None),
        (Some(argv), None) => {
            if argv.split(',').count() > MAX_WORDS {
                return Err("too many words");
            }
            let words = argv.split(',').map(decode).collect::<Result<Vec<_>, _>>()?;
            if !is_program(&words[0]) {
                return Err("the program is neither a name nor an absolute path");
            }
            Ok(Some((words, directory)))
        }
        _ => Err("it must have either argv or clear=1"),
    }
}

/// A name to look up in `PATH`, or an absolute path.
pub fn is_program(word: &str) -> bool {
    word.starts_with('/') || !(word.is_empty() || word.starts_with('-') || word.contains(['/', '\\']))
}

fn decode(value: &str) -> Result<String, &'static str> {
    // Padding may be missing, but not in part. The decoder lets that pass.
    if value.contains('=') && !value.len().is_multiple_of(4) {
        return Err("bad padding");
    }
    let bytes = BASE64.decode(value).map_err(|_| "bad base64")?;
    let text = String::from_utf8(bytes).map_err(|_| "not UTF-8")?;
    if text.chars().any(char::is_control) {
        return Err("a control character");
    }
    Ok(text)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Owner {
    command: Vec<String>,
    directory: PathBuf,
    /// When the process started, to tell it from a later one with the same pid.
    started: u64,
    /// Said by the program itself and not by our hook.
    own_words: bool,
    order: u64,
    #[serde(skip)]
    gone: Option<Instant>,
}

/// What the programs of one pane said about starting them again.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Resumes {
    owners: HashMap<i32, Owner>,
    /// The time of the last report of every process: an earlier one is out of date.
    times: HashMap<i32, u64>,
    /// A program we have started again. It hasn't said anything yet.
    starting: Option<Starting>,
    order: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Starting {
    command: Vec<String>,
    directory: PathBuf,
    #[serde(skip, default = "Instant::now")]
    since: Instant,
}

impl Resumes {
    /// Whether a report of this process comes before one that was accepted.
    pub fn is_late(&mut self, pid: i32, time: u64) -> bool {
        let last = self.times.entry(pid).or_insert(time);
        let late = time < *last;
        *last = (*last).max(time);
        late
    }

    /// `own_words` is whether the program said so itself. That counts more than our hook.
    pub fn set(&mut self, pid: i32, started: u64, command: Vec<String>, directory: PathBuf, own_words: bool) -> bool {
        let known = self.owners.get(&pid).filter(|o| o.started == started);
        if known.is_some_and(|o| o.own_words && !own_words) || (known.is_none() && self.owners.len() >= MAX_OWNERS) {
            return false;
        }
        self.starting = None;
        self.order += 1;
        self.owners.insert(pid, Owner { command, directory, started, own_words, order: self.order, gone: None });
        true
    }

    pub fn clear(&mut self, pid: i32) {
        self.owners.remove(&pid);
        self.starting = None;
    }

    /// We are starting this command again. It counts as what the program said, until it does.
    pub fn start(&mut self, command: Vec<String>, directory: PathBuf) {
        self.starting = Some(Starting { command, directory, since: Instant::now() });
    }

    pub fn needs_check(&self) -> bool {
        !self.owners.is_empty() || self.starting.is_some()
    }

    /// Forgets programs that have ended. `started` tells when a process that exists began, and
    /// `job` is what the pane's shell runs in the foreground. Returns whether anything changed.
    pub fn check(&mut self, started: impl Fn(i32) -> Option<u64>, job: Option<i32>) -> bool {
        let before = self.owners.len();
        if let Some(Starting { command, directory, since }) = self.starting.take() {
            match job.and_then(|j| Some((j, started(j)?))) {
                Some((pid, start)) => drop(self.set(pid, start, command, directory, false)),
                None if since.elapsed() < STARTING => self.starting = Some(Starting { command, directory, since }),
                None => return true,
            }
        }
        let mut ended = false;
        self.owners.retain(|pid, o| {
            if o.gone.is_none() && started(*pid) != Some(o.started) {
                o.gone = Some(Instant::now());
                ended = true;
            }
            o.gone.is_none_or(|t| t.elapsed() < LAST_MOMENTS)
        });
        self.times.retain(|pid, _| self.owners.contains_key(pid) || started(*pid).is_some());
        ended || self.owners.len() != before
    }

    /// The command to start again if the server ended now. A program that was started by another
    /// one here is that one's business.
    pub fn best(&self, parent: impl Fn(i32) -> Option<i32>) -> Option<(&[String], &Path)> {
        if let Some(Starting { command, directory, .. }) = &self.starting {
            return Some((command, directory));
        }
        let live = |o: &Owner| o.gone.is_none_or(|t| t.elapsed() < LAST_MOMENTS);
        let has_boss = |pid: i32| {
            let mut seen = HashSet::from([pid]);
            let mut at = pid;
            while let Some(p) = parent(at).filter(|p| seen.insert(*p)) {
                if self.owners.contains_key(&p) {
                    return true;
                }
                at = p;
            }
            false
        };
        let top = self.owners.iter().filter(|(pid, o)| live(o) && !has_boss(**pid));
        top.max_by_key(|(_, o)| o.order).map(|(_, o)| (&*o.command, &*o.directory))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "dummy-token-replace-me";
    const NOW: u64 = 1795543200;

    /// A report with the right mac.
    fn sign(body: &str) -> Vec<u8> {
        let hash = Sha256::digest(format!("{body}:{TOKEN}"));
        format!("{body}:mac={}", hash.iter().map(|b| format!("{b:02x}")).collect::<String>()).into_bytes()
    }

    fn report(rest: &str) -> Checked {
        check(&sign(&format!("pid=74877:time={NOW}:{rest}")), TOKEN, NOW)
    }

    #[test]
    fn examples_from_the_specification() {
        let clear =
            "pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93";
        assert_eq!(check(clear.as_bytes(), TOKEN, NOW), Checked::Clear { pid: 74877, time: NOW });
        let wrapped = "pid=90412:time=1795543200:argv=cmVzdW1lLXdyYXA=,c3No,ZGV2Ym94:mac=e76149d0ba54a83570ffab0583867dacdfa23928ba9d18604f0badea88b62b65";
        let Checked::Set { pid: 90412, command, directory: None, .. } = check(wrapped.as_bytes(), TOKEN, NOW) else {
            panic!("{:?}", check(wrapped.as_bytes(), TOKEN, NOW))
        };
        assert_eq!(command, ["resume-wrap", "ssh", "devbox"]);
        let lazygit = "pid=74877:time=1795543200:argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1";
        let Checked::Set { command, directory, .. } = check(lazygit.as_bytes(), TOKEN, NOW) else { panic!() };
        assert_eq!((command, directory), (vec!["lazygit".into()], Some("/home/user/src/project".into())));
    }

    #[test]
    fn what_is_not_genuine_is_ignored() {
        let ignored = |body: &[u8], now| matches!(check(body, TOKEN, now), Checked::Ignored(_));
        let good = sign(&format!("pid=1:time={NOW}:clear=1"));
        assert!(!ignored(&good, NOW + 60) && ignored(&good, NOW + 61) && ignored(&good, NOW - 61));
        assert!(matches!(check(&good, "another", NOW), Checked::Ignored(_)));
        let mut more = good.clone();
        more.extend(b":x=1");
        assert!(ignored(&more, NOW), "mac is not last");
        assert!(ignored(&sign("pid=1:clear=1"), NOW), "no time");
        assert!(ignored(&sign("pid=1:time=99999999999999999999999:clear=1"), NOW));
        assert!(ignored(b"?", NOW) && ignored(b"", NOW));
        assert!(ignored(format!("pid=1:time={NOW}:clear=1").as_bytes(), NOW), "no mac");
    }

    #[test]
    fn what_can_not_be_used_is_rejected() {
        for bad in [
            "argv=Li9ydW4uc2g=",              // ./run.sh
            "argv=bnZpbQ==:clear=1",          // both
            "argv=bnZpbQ==:cwd=cHJvamVjdA==", // project
            "argv=bnZpbQ==:need=later",
            "argv=",
            "clear=2",
            "x=1",
            "argv=bnZpbQ==:argv=bnZpbQ==",
            "argv=bnZpbQ=", // wrong padding
            "argv=LXg=",    // -x
            "argv=YQpi",    // a, newline, b
            "argv=/w==",    // not UTF-8
            "argv=bnZpbQ==:Bad=1",
            "argv=bnZpbQ==:nothing",
        ] {
            assert!(matches!(report(bad), Checked::Rejected { pid: Some(74877), .. }), "{bad}: {:?}", report(bad));
        }
        let huge = check(&sign(&format!("pid=99999999999:time={NOW}:clear=1")), TOKEN, NOW);
        assert!(matches!(huge, Checked::Rejected { pid: None, .. }));
    }

    #[test]
    fn optional_parts() {
        // No padding, an empty argument, an unknown key, and a need that is met.
        let Checked::Set { command, .. } = report("later=1:need=cwd,argv:argv=bnZpbQ,,YQ") else { panic!() };
        assert_eq!(command, ["nvim", "", "a"]);
        let words = format!("argv=bnZpbQ{}", ",YQ".repeat(63));
        assert!(matches!(report(&words), Checked::Set { command, .. } if command.len() == 64));
    }

    #[test]
    fn records_follow_their_processes() {
        let mut r = Resumes::default();
        let words = |w: &str| vec![w.to_owned()];
        let none = |_| None;
        assert!(r.set(10, 1, words("pi"), "/".into(), true));
        assert!(!r.set(10, 1, words("hook"), "/".into(), false), "the program knows better");
        assert!(r.set(20, 1, words("nvim"), "/".into(), true));
        // The editor was started by the agent.
        assert_eq!(r.best(|p| (p == 20).then_some(10)).unwrap().0, ["pi"]);
        assert_eq!(r.best(none).unwrap().0, ["nvim"], "unrelated: the latest");
        assert!(!r.is_late(10, 5) && r.is_late(10, 4) && !r.is_late(10, 5));
        // Another process with the pid of the editor.
        assert!(r.check(|p| Some(if p == 20 { 2 } else { 1 }), None));
        assert_eq!(r.best(none).unwrap().0, ["nvim"], "it ended just now");
        r.owners.get_mut(&20).unwrap().gone = Instant::now().checked_sub(LAST_MOMENTS);
        assert_eq!(r.best(none).unwrap().0, ["pi"]);
        r.clear(10);
        assert_eq!(r.best(none), None);
    }

    #[test]
    fn a_program_started_again_keeps_its_command() {
        let mut r = Resumes::default();
        r.start(vec!["claude".into()], "/".into());
        assert!(r.needs_check() && r.best(|_| None).is_some());
        r.check(|_| Some(1), None);
        assert!(r.best(|_| None).is_some(), "the shell is still starting");
        r.check(|_| Some(1), Some(30));
        assert_eq!(r.owners[&30].command, ["claude"]);
        assert!(r.set(30, 1, vec!["new".into()], "/".into(), false));
        assert_eq!(r.best(|_| None).unwrap().0, ["new"]);
    }
}
