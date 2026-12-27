//! A real server and the real CLI. Every test has its own server, so they run in parallel.
#![allow(dead_code, reason = "each test file uses a part of this")]
use ottertty_client::Client;
use ottertty_proto::{
    api::*,
    frame::{FrameKind, decode_size},
};
use ottertty_vt::Term;
use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Output, Stdio},
    thread::{self, sleep},
    time::{Duration, Instant},
};

/// For what always comes in the end. The machines that check changes can be many times slower than
/// a developer's, and a test that passes doesn't wait for it.
pub const LONG: Duration = Duration::from_secs(120);

pub struct Env {
    pub dir: PathBuf,
}

impl Env {
    pub fn new(name: &str) -> Self {
        // Short, since a socket path has a limit of about 100 bytes.
        let dir = PathBuf::from(format!("/tmp/ottertty-{}-{name}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        Env { dir: dir.canonicalize().unwrap() }
    }

    pub fn socket(&self) -> PathBuf {
        self.dir.join("s")
    }

    pub fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ottertty"));
        c.args(args).current_dir(&self.dir).env("OTTERTTY_SOCKET", self.socket()).env_remove("OTTERTTY_PANE");
        // The developer's own shell and profile must not change results.
        c.env("SHELL", "/bin/sh").env("HOME", &self.dir);
        c
    }

    pub fn output(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    pub fn ok(&self, args: &[&str]) -> String {
        let o = self.output(args);
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    }

    pub fn fails(&self, status: i32, args: &[&str]) -> String {
        let o = self.output(args);
        let err = String::from_utf8(o.stderr).unwrap();
        assert_eq!(o.status.code(), Some(status), "{args:?}: {err}");
        err
    }

    /// Starts a session with an `sh -c` script and returns its ID.
    pub fn script(&self, label: &str, script: &str) -> String {
        let out = self.ok(&["new", label, "--keep-open", "--", "/bin/sh", "-c", script]);
        out.split_whitespace().next().unwrap().into()
    }

    pub fn client(&self) -> Client {
        let c = Client::connect(&self.socket()).unwrap();
        c.set_timeout(LONG).unwrap();
        c
    }

    pub fn wait_for(&self, session: &str, text: &str) -> String {
        let mut last = String::new();
        until(&format!("{text:?} in {session}"), || {
            last = self.ok(&["capture", "-s", session]);
            last.contains(text)
        });
        last
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("{}", end(&self.output(&["--json", "ls"]).stdout));
            eprintln!("the end of x: {}", end(&self.output(&["capture", "-s", "x"]).stdout));
        }
        let _ = self.output(&["server", "stop", "--force"]);
        if thread::panicking() {
            eprintln!("the end of the log: {}", end(&std::fs::read(self.dir.join("s.log")).unwrap_or_default()));
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The last lines of what may be a history of many megabytes, which nobody can read in a report.
fn end(text: &[u8]) -> String {
    let text = String::from_utf8_lossy(&text[text.len().saturating_sub(8 << 10)..]).into_owned();
    let lines: Vec<_> = text.lines().collect();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

pub fn until(what: &str, mut check: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !check() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(Duration::from_millis(20));
    }
}

pub fn alive(pid: u32) -> bool {
    Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().unwrap().success()
}

pub fn on(session: &str) -> Target {
    Target { session: Some(session.into()), pane: None }
}

/// Follows a stream until `done` appears on the copy's screen, then returns the copy.
pub struct Follower {
    pub client: Client,
    pub stream: u32,
    pub term: Option<Term>,
    pub snapshots: usize,
    pub partial: Vec<u8>,
}

impl Follower {
    pub fn new(env: &Env, session: &str) -> Self {
        let mut client = env.client();
        let s: StreamInfo = client.call(Call::PaneAttach(PaneParams { target: on(session) })).unwrap();
        Follower { client, stream: s.stream, term: None, snapshots: 0, partial: vec![] }
    }

    /// Handles one frame. Returns false at the end of the stream.
    pub fn step(&mut self) -> bool {
        let f = self.client.frame().unwrap();
        if f.stream != self.stream {
            return true;
        }
        match f.kind {
            FrameKind::Snapshot => self.partial.extend(f.payload),
            FrameKind::SnapshotEnd => {
                self.term = Some(Term::restore(&std::mem::take(&mut self.partial)).unwrap());
                self.snapshots += 1;
            }
            FrameKind::Output => drop(self.term.as_mut().unwrap().feed(&f.payload).unwrap()),
            FrameKind::Resized => {
                let s = decode_size(&f.payload).unwrap();
                self.term.as_mut().unwrap().follow_size(s.cols, s.rows, s.cell).unwrap();
            }
            FrameKind::Exit => return false,
            other => panic!("unexpected {other:?}"),
        }
        true
    }

    pub fn digest(&self) -> String {
        self.term.as_ref().unwrap().digest().unwrap()
    }
}

/// Styled, wide and wrapped text: about 10 MB.
pub const BUSY: &str = r#"awk 'BEGIN { for (i = 0; i < 120000; i++)
    printf "\033[38;5;%dm%06d\033[0m \033[1;48;2;%d;40;90mпривет\033[0m 你好 %s\r\n", i % 256, i, i % 255, substr("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", 1, i % 67) }'"#;
