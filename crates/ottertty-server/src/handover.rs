//! What a server gives to the one that replaces it, in the same process and with the same
//! children: open descriptors, and a file without a name that says what they are.
use crate::store;
use anyhow::{Context, bail};
use ottertty_core::{resume::Resumes, status::Records};
use ottertty_proto::api::{AppearanceParams, ExitInfo, ShellInfo};
use ottertty_vt::{Appearance, SNAPSHOT_FORMAT, Term};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::{CString, OsStr},
    fs::{File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Raised when older servers could not take over. Fields are only added, with a default.
const VERSION: u32 = 1;
/// The first start of a program can take a while, since the system may check it.
const ASK: Duration = Duration::from_secs(15);

/// What `ottertty server takeover-info` prints.
#[derive(Debug, Serialize, Deserialize)]
pub struct Info {
    /// The newest version of [`Handover`] that this program reads.
    pub handover: u32,
    pub snapshot_format: String,
}

pub fn info() -> Info {
    Info { handover: VERSION, snapshot_format: SNAPSHOT_FORMAT.into() }
}

/// Finds out whether a program can take over.
pub fn ask(program: &Path) -> anyhow::Result<Info> {
    let shown = program.display();
    let mut child = Command::new(program)
        .args(["server", "takeover-info"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("can't start {shown}"))?;
    let end = Instant::now() + ASK;
    let status = loop {
        match child.try_wait()? {
            Some(s) => break s,
            None if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("{shown} doesn't answer");
            }
        }
    };
    let mut answer = String::new();
    // Bounded, and much less than a pipe holds.
    child.stdout.take().context("no output")?.take(4096).read_to_string(&mut answer)?;
    let info = serde_json::from_str::<Info>(&answer).ok().filter(|_| status.success());
    let info = info.with_context(|| format!("{shown} can't take over running programs"))?;
    if info.handover < VERSION {
        bail!("{shown} is older than this server and can't take over running programs");
    }
    Ok(info)
}

#[derive(Serialize, Deserialize)]
pub struct Handover {
    version: u32,
    pub listener: RawFd,
    pub lock: RawFd,
    /// Sessions, settings, and what restore needs to know about panes.
    pub state: store::State,
    #[serde(default)]
    pub appearance: Option<AppearanceParams>,
    #[serde(default)]
    pub seq: u64,
    pub panes: BTreeMap<String, Pane>,
}

#[derive(Serialize, Deserialize)]
pub struct Pane {
    pub pid: Option<i32>,
    /// None once the program has ended.
    pub pty: Option<RawFd>,
    pub keep_open: bool,
    pub exit: Option<ExitInfo>,
    /// The command and the directory to show when the system can't tell.
    pub shown: (String, String),
    pub program: String,
    pub token: String,
    #[serde(default)]
    pub offered: bool,
    #[serde(default)]
    pub records: Records,
    #[serde(default)]
    pub resumes: Resumes,
    /// What the shell said, and where its command was started.
    #[serde(default)]
    pub shell: Option<(ShellInfo, PathBuf)>,
    pub screen: Screen,
}

/// What the thread of a pane knows.
#[derive(Serialize, Deserialize)]
pub struct Screen {
    /// These two follow the JSON as they are.
    #[serde(skip)]
    pub terminal: Vec<u8>,
    /// What the program hasn't read yet.
    #[serde(skip)]
    pub input: Vec<u8>,
    /// Whether that is escape codes and not a snapshot.
    #[serde(default)]
    pub is_text: bool,
    pub size: (u16, u16),
    pub cell: (u16, u16),
    pub cut: bool,
    pub title: String,
    pub pwd: String,
    #[serde(default)]
    pub pending_clear: bool,
    #[serde(default)]
    pub unsaved: bool,
}

impl Screen {
    pub fn terminal(&self, appearance: Option<&Appearance>) -> ottertty_vt::Result<Term> {
        if self.is_text {
            Term::from_text(&self.terminal, self.size, self.cell, appearance)
        } else {
            Term::take_over(&self.terminal, self.cell, appearance)
        }
    }
}

impl Handover {
    pub fn new(listener: RawFd, lock: RawFd, state: store::State) -> Self {
        Handover { version: VERSION, listener, lock, state, appearance: None, seq: 0, panes: BTreeMap::new() }
    }

    /// Writes everything to a file that has no name, since terminals contain secrets.
    pub fn write(&self, dir: &Path) -> io::Result<File> {
        let path = dir.join("handover");
        let _ = std::fs::remove_file(&path);
        let file = OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path)?;
        std::fs::remove_file(&path)?;
        let mut w = BufWriter::new(file);
        let block = |w: &mut BufWriter<File>, bytes: &[u8]| {
            w.write_all(&(bytes.len() as u64).to_le_bytes())?;
            w.write_all(bytes)
        };
        block(&mut w, &serde_json::to_vec(self)?)?;
        for p in self.panes.values() {
            block(&mut w, &p.screen.terminal)?;
            block(&mut w, &p.screen.input)?;
        }
        let mut file = w.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.rewind()?;
        Ok(file)
    }

    pub fn read(file: File) -> anyhow::Result<Self> {
        let size = file.metadata()?.len();
        let mut r = BufReader::new(file);
        let mut block = || {
            let mut len = [0; 8];
            r.read_exact(&mut len)?;
            let len = u64::from_le_bytes(len);
            if len > size {
                bail!("a length is wrong");
            }
            let mut bytes = vec![0; len as usize];
            r.read_exact(&mut bytes)?;
            Ok(bytes)
        };
        let mut handed: Handover = serde_json::from_slice(&block()?)?;
        if handed.version > VERSION {
            bail!("it has version {}", handed.version);
        }
        for p in handed.panes.values_mut() {
            (p.screen.terminal, p.screen.input) = (block()?, block()?);
        }
        Ok(handed)
    }

    /// Every descriptor that has to stay open, besides the file itself.
    fn descriptors(&self) -> impl Iterator<Item = RawFd> {
        [self.listener, self.lock].into_iter().chain(self.panes.values().filter_map(|p| p.pty))
    }

    /// Replaces this server with `program`. Returns only if that fails, and then all is as before.
    pub fn exec(&self, file: &File, program: &Path, socket: &Path) -> io::Error {
        let descriptors: Vec<_> = self.descriptors().chain([file.as_raw_fd()]).collect();
        let kept = descriptors.iter().try_for_each(|fd| keep(*fd, true));
        let e = kept
            .err()
            .unwrap_or_else(|| exec(program, &["server", "run", "--take-over", &file.as_raw_fd().to_string()], socket));
        for fd in descriptors {
            let _ = keep(fd, false);
        }
        e
    }
}

/// Takes a descriptor that the server before this one left open.
pub fn receive(fd: RawFd) -> io::Result<OwnedFd> {
    keep(fd, false)?;
    // SAFETY: it's open, as the call above has shown, and nothing else here knows of it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Whether a descriptor stays open in a program that replaces this one.
fn keep(fd: RawFd, on: bool) -> io::Result<()> {
    // SAFETY: plain calls that fail if the descriptor isn't open.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        let new = if on { flags & !libc::FD_CLOEXEC } else { flags | libc::FD_CLOEXEC };
        if flags == -1 || libc::fcntl(fd, libc::F_SETFD, new) == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Unlike the one of the standard library, this changes nothing in this process if it fails.
fn exec(program: &Path, args: &[&str], socket: &Path) -> io::Error {
    let text = |s: &OsStr| CString::new(s.as_bytes()).map_err(io::Error::from);
    let run = || {
        let args = [program.as_os_str()].into_iter().chain(args.iter().map(OsStr::new));
        let args = args.map(text).collect::<io::Result<Vec<_>>>()?;
        let env = std::env::vars_os().filter(|(k, _)| k != crate::paths::SOCKET_ENV);
        let env = env.chain([(crate::paths::SOCKET_ENV.into(), socket.into())]).map(|(mut k, v)| {
            k.push("=");
            k.push(v);
            text(&k)
        });
        let env = env.collect::<io::Result<Vec<_>>>()?;
        let list = |v: &[CString]| v.iter().map(|s| s.as_ptr()).chain([std::ptr::null()]).collect::<Vec<_>>();
        let (args, env) = (list(&args), list(&env));
        // SAFETY: both lists end with a null pointer, and their strings live until here.
        unsafe { libc::execve(args[0], args.as_ptr(), env.as_ptr()) };
        Err::<(), _>(io::Error::last_os_error())
    };
    run().expect_err("it returned")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What version 1 writes. It stays here: every later version has to read it.
    const FIRST: &str = r#"{"version":1,"listener":9,"lock":8,"state":{"version":1,"sessions":[{"id":"s_0123456789",
        "label":"api","current":"t_0123456789","used":3,"tabs":[{"id":"t_0123456789","label":null,
        "active":"p_0123456789","zoomed":false,"layout":{"type":"pane","pane":"p_0123456789"}}]}],"panes":{"p_0123456789":{
        "directory":"/tmp","size":[80,24],"command":[],"env":{},"resume":null}},"settings":SETTINGS},
        "appearance":null,"seq":7,"panes":{"p_0123456789":{"pid":42,"pty":11,"keep_open":false,"exit":null,
        "shown":["zsh","/tmp"],"program":"claude","token":"t0","offered":false,
        "records":{"entries":{"":{"record":{"id":"","state":"Blocked","need":"Question","progress":null,
        "app":"claude","title":"","message":"well?"},"group":42,"changed":1,"reported":1}},"clock":1},
        "resumes":{"owners":{"43":{"command":["claude","--resume","x"],"directory":"/tmp","started":5,
        "own_words":false,"order":1}},"times":{},"starting":null,"order":1},
        "shell":[{"running":"claude","exit":0},"/tmp"],
        "screen":{"is_text":true,"size":[80,24],"cell":[8,16],"cut":false,"title":"T","pwd":"","pending_clear":false,
        "unsaved":true}}},"of_tomorrow":1}"#;

    #[test]
    fn a_handover_is_read_by_later_versions() {
        let settings = serde_json::to_string(&ottertty_proto::api::RestoreSettings::default()).unwrap();
        let mut h: Handover = serde_json::from_str(&FIRST.replace("SETTINGS", &settings)).unwrap();
        let pane = h.panes.get_mut("p_0123456789").unwrap();
        assert_eq!(pane.records.most_urgent().unwrap().message, "well?");
        (pane.screen.terminal, pane.screen.input) = (b"hello".to_vec(), b"typed".to_vec());

        let dir = std::env::temp_dir().join(format!("ottertty-handover-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = h.write(&dir).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "it must have no name");
        std::fs::remove_dir(&dir).unwrap();
        let again = Handover::read(file).unwrap();
        let pane = &again.panes["p_0123456789"];
        assert_eq!((&pane.screen.terminal[..], &pane.screen.input[..]), (&b"hello"[..], &b"typed"[..]));
        assert_eq!(pane.screen.terminal(None).unwrap().view_text().unwrap()[0], "hello");
        assert_eq!((again.seq, pane.pid, again.state.model().sessions().len()), (7, Some(42), 1));
        assert_eq!(pane.resumes.best(|_| None).unwrap().0, ["claude", "--resume", "x"]);
    }
}
