//! A server behind ssh. The ssh here is a script that runs the command on this computer,
//! with a home and a socket of its own.
mod common;
use common::*;
use ottertty_proto::api::*;
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    process::{Command, Output, Stdio},
};

/// `there` is the server on the other computer.
struct Remote {
    there: Env,
}

impl Remote {
    fn new(name: &str) -> Self {
        let there = Env::new(name);
        fs::create_dir_all(there.dir.join("bin")).unwrap();
        fs::create_dir_all(there.dir.join("home/.local/bin")).unwrap();
        let ottertty = there.dir.join("home/.local/bin/ottertty");
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_ottertty"), ottertty).unwrap();
        there.ssh(
            r#"while [ "$1" != -- ]; do shift; done
[ "$2" = me@there ] || { echo "no route to $2" >&2; exit 255; }
exec env -i HOME="$DIR/home" PATH=/usr/bin:/bin SHELL=/bin/sh OTTERTTY_SOCKET="$DIR/s" /bin/sh -c "$3""#,
        );
        Remote { there }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = self.there.cmd(&["-S", "ssh://me@there:2222"]);
        c.args(args).env("PATH", format!("{}:/usr/bin:/bin", self.there.dir.join("bin").display()));
        // What is around us must not matter.
        c.env("OTTERTTY_SOCKET", "/nowhere/s").env("OTTERTTY_PANE", "p_local");
        c
    }

    fn output(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.output(args);
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    }
}

impl Env {
    /// Replaces ssh. The script has its folder in $DIR and notes its arguments.
    fn ssh(&self, script: &str) {
        let path = self.dir.join("bin/ssh");
        let text = format!("#!/bin/sh\nDIR='{0}'\necho \"$*\" >> \"$DIR/ssh.log\"\n{script}\n", self.dir.display());
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn error(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn sessions_live_on_the_other_computer() {
    let r = Remote::new("rem-live");
    // Nothing runs there yet, and asking about it starts nothing.
    let o = r.output(&["server", "status"]);
    assert_eq!((o.status.code(), r.there.socket().exists()), (Some(4), false), "{}", error(&o));
    r.ok(&["new", "far", "--", "/bin/sh", "-c", "echo \"in $PWD\"; read a; echo \"got $a\"; sleep 30"]);
    // It started in the home there, not in the directory here.
    let home = r.there.dir.join("home");
    r.there.wait_for("far", &format!("in {}", home.display()));
    r.ok(&["send", "-s", "far", "привет"]);
    r.ok(&["send-key", "-s", "far", "enter"]);
    until("the answer", || r.ok(&["capture", "-s", "far"]).contains("got привет"));
    // Every client has gone, and the session is still there.
    assert!(r.ok(&["ls"]).contains("far"));
    let log = fs::read_to_string(r.there.dir.join("ssh.log")).unwrap();
    assert!(log.contains("-p 2222 -- me@there"), "{log}");
}

#[test]
fn output_and_exit_codes_come_through() {
    let r = Remote::new("rem-run");
    r.ok(&["new", "x", "--", "/bin/sh"]);
    let o = r.output(&["run", "--wait", "-s", "x", "--", "/bin/sh", "-c", "seq 1 20000; exit 7"]);
    let lines: Vec<_> = std::str::from_utf8(&o.stdout).unwrap().lines().map(str::trim_end).collect();
    assert_eq!((o.status.code(), lines.len(), lines.last()), (Some(7), 20000, Some(&"20000")), "{}", error(&o));
    // Much input, through a stream of raw bytes.
    r.ok(&["new", "sink", "--keep-open", "--", "/bin/sh", "-c", "stty raw -echo; echo ready; head -c 300000 | wc -c"]);
    r.there.wait_for("sink", "ready");
    let mut c = r.cmd(&["send", "-s", "sink", "-"]).stdin(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(&vec![b'x'; 300_000]).unwrap();
    assert!(c.wait().unwrap().success());
    r.there.wait_for("sink", "300000");
}

#[test]
fn what_is_here_is_not_there() {
    let r = Remote::new("rem-here");
    r.ok(&["new", "x"]);
    // The pane around us is one of another server.
    let o = r.output(&["capture"]);
    assert_eq!(o.status.code(), Some(2), "{}", error(&o));
    let o = r.output(&["new", "y", "-c", "some/folder"]);
    assert!(o.status.code() == Some(2) && error(&o).contains("absolute"), "{}", error(&o));
    for args in [&["worktree", "add", "w", "-s", "x"][..], &["skill", "status"], &["server", "run"]] {
        let o = r.output(args);
        assert!(o.status.code() == Some(2) && error(&o).contains("only on this computer"), "{args:?} {}", error(&o));
    }
}

#[test]
fn failures_say_what_happened() {
    let r = Remote::new("rem-fail");
    let o = r.there.cmd(&["-S", "ssh://elsewhere", "ls"]);
    let run = |mut c: Command| {
        let path = format!("{}:/usr/bin:/bin", r.there.dir.join("bin").display());
        c.env("PATH", path).output().unwrap()
    };
    let o = run(o);
    assert!(
        o.status.code() == Some(1) && error(&o).contains("elsewhere failed: no route to elsewhere"),
        "{}",
        error(&o)
    );
    fs::remove_file(r.there.dir.join("home/.local/bin/ottertty")).unwrap();
    let o = r.output(&["ls"]);
    assert!(error(&o).contains("not installed on me@there"), "{}", error(&o));
    // Something that talks, but isn't ottertty.
    r.there.ssh("echo Welcome to the machine; exit 0");
    let o = r.output(&["ls"]);
    assert!(!o.status.success(), "{}", error(&o));
}

#[test]
fn nothing_is_left_running() {
    let r = Remote::new("rem-left");
    r.ok(&["new", "x", "--", "/bin/sh", "-c", "sleep 30"]);
    let mut events = r.cmd(&["events"]).stdout(Stdio::null()).spawn().unwrap();
    until("its connection", || clients(&r.there) >= 2);
    events.kill().unwrap();
    events.wait().unwrap();
    until("the proxy to go", || clients(&r.there) == 1);
}

/// How many clients the server has, this question included.
fn clients(e: &Env) -> u64 {
    let v: serde_json::Value = serde_json::from_str(&e.ok(&["--json", "server", "status"])).unwrap();
    v["clients"].as_u64().unwrap()
}

#[test]
fn ssh_can_be_ended_when_a_background_thread_started_it() {
    let r = Remote::new("rem-mask");
    r.ok(&["new", "x", "--", "/bin/sh"]);
    // Blocked as in the threads of a window. The stand-in tells its mask by whether a signal ends it.
    r.there.ssh(r#"kill -TERM $$; echo "still here" >> "$DIR/alive"; exit 1"#);
    let mut c = r.cmd(&["ls"]);
    // SAFETY: only calls that are allowed between fork and exec.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut c, || {
            let mut all = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_SETMASK, &all, std::ptr::null_mut());
            Ok(())
        });
    }
    assert!(!c.output().unwrap().status.success());
    assert!(!r.there.dir.join("alive").exists());
}

#[test]
fn it_installs_itself_there() {
    let r = Remote::new("rem-install");
    let bin = r.there.dir.join("home/.local/bin");
    let only = |names: &[&str]| {
        let mut all: Vec<_> =
            fs::read_dir(&bin).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        assert_eq!(all, names);
    };
    fs::remove_dir_all(&bin).unwrap();
    let o = r.output(&["ls"]);
    assert!(error(&o).contains("server install"), "{}", error(&o));
    // This computer is its own kind, so it sends itself.
    let said = r.ok(&["server", "install"]);
    assert!(said.contains(env!("CARGO_PKG_VERSION")) && said.contains("me@there"), "{said}");
    r.ok(&["new", "x"]);
    only(&["ottertty"]);

    // One that doesn't run there replaces nothing and leaves nothing.
    let bad = r.there.dir.join("bad");
    fs::write(&bad, "#!/bin/sh\necho not for this computer >&2; exit 1\n").unwrap();
    let o = r.output(&["server", "install", "--program", bad.to_str().unwrap()]);
    assert!(o.status.code() == Some(1) && error(&o).contains("not for this computer"), "{}", error(&o));
    only(&["ottertty"]);
    assert!(r.ok(&["ls"]).contains("x"));

    // An old one that has no way in.
    // Beside it and then over it: Linux refuses to write into the program the server runs.
    fs::write(bin.join("old"), "#!/bin/sh\nexit 2\n").unwrap();
    fs::set_permissions(bin.join("old"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(bin.join("old"), bin.join("ottertty")).unwrap();
    let o = r.output(&["ls"]);
    assert!(error(&o).contains("too old") && error(&o).contains("server install"), "{}", error(&o));
    r.ok(&["server", "install"]);
    assert!(r.ok(&["ls"]).contains("x"));

    let o = r.there.cmd(&["server", "install"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", error(&o));
}

#[test]
fn a_new_version_there_keeps_programs() {
    let r = Remote::new("rem-update");
    // Without a server there is nothing to follow, and that is no error.
    r.ok(&["server", "install", "--restart"]);
    assert!(!r.there.socket().exists());
    r.ok(&["new", "far", "--", "/bin/sh", "-c", "echo ready; read a; echo \"got $a\"; sleep 30"]);
    r.there.wait_for("far", "ready");
    let state = || -> (ServerStatus, Option<u32>) {
        let mut c = r.there.client();
        let p: ProcessInfo = c.call(Call::PaneProcess(PaneParams { target: on("far") })).unwrap();
        (c.call(Call::ServerStatus(Empty {})).unwrap(), p.pid)
    };
    let (before, program) = state();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    r.ok(&["server", "install", "--restart"]);
    let (after, still) = state();
    assert_eq!((after.pid, still), (before.pid, program));
    assert!(after.uptime_seconds < before.uptime_seconds + 1, "the server was not replaced");
    r.ok(&["send", "-s", "far", "on"]);
    r.ok(&["send-key", "-s", "far", "enter"]);
    r.there.wait_for("far", "got on");
}

#[test]
fn ports_there_are_reachable_here() {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };
    let r = Remote::new("rem-port");
    // The stand-in can't lead anywhere, so it only shows what it was asked for and stays.
    r.there.ssh(
        r#"case "$*" in *-L*) echo "Welcome to there"; echo $$ > "$DIR/pid";; esac
while [ "$1" != -- ]; do shift; done
[ -e "$DIR/busy" ] && { echo "bind: Address already in use" >&2; exit 255; }
exec /bin/sh -c "$3""#,
    );
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let remote = taken.local_addr().unwrap().port();
    // The number is taken here, so there is another one.
    let mut c = r.cmd(&["--json", "forward", &remote.to_string()]).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(c.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    let local = v["local"].as_u64().unwrap();
    assert!(v["remote"] == remote && local != u64::from(remote), "{line}");
    let log = fs::read_to_string(r.there.dir.join("ssh.log")).unwrap();
    assert!(log.contains(&format!("-Llocalhost:{local}:localhost:{remote}")), "{log}");
    // Nothing is left when it is killed without a chance to clean up.
    let pid: i32 = fs::read_to_string(r.there.dir.join("pid")).unwrap().trim().parse().unwrap();
    c.kill().unwrap();
    c.wait().unwrap();
    // SAFETY: signal 0 only asks whether the process exists.
    until("ssh to go", || unsafe { libc::kill(pid, 0) } != 0);

    let o = r.output(&["forward", &format!("{remote}:80")]);
    assert!(o.status.code() == Some(1) && error(&o).contains("already used on this computer"), "{}", error(&o));
    fs::write(r.there.dir.join("busy"), "").unwrap();
    let o = r.output(&["forward", "1"]);
    assert!(error(&o).contains("Address already in use"), "{}", error(&o));
    fs::remove_file(r.there.dir.join("busy")).unwrap();
    assert!(r.ok(&["forward"]).lines().any(|l| l == remote.to_string()));
    assert_eq!(r.output(&["forward", "x"]).status.code(), Some(2));
    assert_eq!(r.there.cmd(&["forward", "1"]).output().unwrap().status.code(), Some(2));
}

#[test]
fn files_go_there_and_back() {
    let r = Remote::new("rem-cp");
    // The stand-in for scp copies between folders. Paths there start at the home there.
    let scp = r.there.dir.join("bin/scp");
    let text = format!(
        r#"#!/bin/sh
echo "$*" >> '{0}/scp.log'
while [ "$1" != -- ]; do shift; done; shift
for a; do shift; case "$a" in me@there:/*) a="${{a#*:}}";; me@there:*) a='{0}/home/'"${{a#*:}}";; esac; set -- "$@" "$a"; done
exec cp -R "$@"
"#,
        r.there.dir.display()
    );
    fs::write(&scp, text).unwrap();
    fs::set_permissions(&scp, fs::Permissions::from_mode(0o755)).unwrap();
    let here = r.there.dir.join("here");
    fs::create_dir_all(here.join("folder")).unwrap();
    fs::write(here.join("folder/a:b.txt"), "привет").unwrap();
    let cp = |args: &[&str]| r.cmd(&[&["cp"], args].concat()).current_dir(&here).output().unwrap();
    let o = cp(&["folder", ":work"]);
    assert!(o.status.success(), "{}", error(&o));
    assert_eq!(fs::read_to_string(r.there.dir.join("home/work/a:b.txt")).unwrap(), "привет");
    let o = cp(&[":work/a:b.txt", "back.txt"]);
    assert!(o.status.success(), "{}", error(&o));
    assert_eq!(fs::read_to_string(here.join("back.txt")).unwrap(), "привет");
    assert!(fs::read_to_string(r.there.dir.join("scp.log")).unwrap().contains("-P 2222 --"));
    assert_eq!(cp(&["missing", ":"]).status.code(), Some(1));
    let o = cp(&["folder", "other"]);
    assert!(error(&o).contains("colon"), "{}", error(&o));
}

#[test]
fn a_worktree_is_made_there() {
    let r = Remote::new("rem-tree");
    let repo = r.there.dir.join("it's a repo; $x");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let id = ["-c", "user.name=x", "-c", "user.email=x@example.com"];
        assert!(Command::new("git").args(id).args(args).current_dir(&repo).output().unwrap().status.success());
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    r.ok(&["new", "x"]);
    // As the window does it. It looks for ssh in its own PATH, so this is another process.
    let run = |args: &[&str]| {
        let test = std::env::current_exe().unwrap();
        let mut c = Command::new(test);
        c.args(["--exact", "helper_runs_ottertty_there", "--ignored", "--nocapture"]);
        c.env("PATH", format!("{}:/usr/bin:/bin", r.there.dir.join("bin").display()));
        c.env("HELPER_DIR", &repo).env("HELPER_ARGS", args.join("\n")).output().unwrap()
    };
    let args = ["worktree", "add", "try", "-s", "x", "--focus", "--", "/bin/echo", "it's $HOME \"*\""];
    let o = run(&args);
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(out.contains("result: Ok"), "{out}{}", error(&o));
    r.there.wait_for("x", "it's $HOME \"*\"");
    assert!(r.ok(&["--json", "ls"]).contains("\"label\":\"try\""));
    let out = String::from_utf8(run(&args).stdout).unwrap();
    assert!(out.contains("result: Err") && out.contains("try"), "{out}");
}

#[test]
#[ignore = "only a part of a_worktree_is_made_there"]
fn helper_runs_ottertty_there() {
    let (dir, args) = (std::env::var("HELPER_DIR").unwrap(), std::env::var("HELPER_ARGS").unwrap());
    let host = ottertty_client::hosts::parse("me@there").unwrap().host().unwrap().clone();
    println!("result: {:?}", host.ottertty(&dir, &args.lines().collect::<Vec<_>>()));
}
