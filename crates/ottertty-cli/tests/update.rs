//! Replacing the server while programs run.
mod common;
use common::*;
use ottertty_client::Error;
use ottertty_proto::api::*;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Stdio};

fn status(e: &Env) -> ServerStatus {
    e.client().call(Call::ServerStatus(Empty {})).unwrap()
}

/// Asks for an update and returns what the server says if it can't be done.
fn ask(e: &Env, program: Option<&Path>) -> Option<ApiError> {
    let program = program.map(|p| p.to_str().unwrap().to_owned());
    match e.client().call::<Empty>(Call::ServerUpdate(UpdateParams { program })) {
        Err(Error::Api(error)) => Some(error),
        Err(_) => None, // The connection is closed.
        Ok(_) => panic!("there is no answer to a successful update"),
    }
}

fn update(e: &Env) {
    update_to(e, None);
}

fn update_to(e: &Env, program: Option<&Path>) {
    let before = status(e).pid;
    assert_eq!(ask(e, program), None);
    // The same process: a server that had failed would have been replaced by a new one.
    assert_eq!(status(e).pid, before);
}

fn process(e: &Env, session: &str) -> ProcessInfo {
    e.client().call(Call::PaneProcess(PaneParams { target: on(session) })).unwrap()
}

/// The numbers a program has printed, without any that is missing.
fn numbers(text: &str) -> usize {
    let mut last = 0;
    for l in text.lines().filter_map(|l| l.strip_prefix("n ")) {
        let n = l.trim().parse::<usize>().unwrap();
        assert_eq!(n, last + 1, "after {last}");
        last = n;
    }
    last
}

fn script(e: &Env, name: &str, text: &str) -> std::path::PathBuf {
    let path = e.dir.join(name);
    fs::write(&path, text).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn a_program_notices_nothing() {
    let e = Env::new("up-one");
    let count = "trap 'echo HUP' HUP; i=0; while [ $i -lt 400 ]; do i=$((i+1)); echo n $i; sleep 0.005; done
        read answer; echo got $answer; exit 7";
    e.script("x", count);
    e.wait_for("x", "n 20\n");
    let pid = process(&e, "x").pid;
    update(&e);
    let after = process(&e, "x");
    assert_eq!((after.pid, after.exit), (pid, None));
    let text = e.wait_for("x", "n 400\n");
    assert_eq!(numbers(&text), 400);
    e.ok(&["send", "-s", "x", "yes"]);
    e.ok(&["send-key", "-s", "x", "enter"]);
    let text = e.wait_for("x", "got yes");
    assert!(!text.contains("HUP"), "{text}");
    until("its end", || process(&e, "x").exit.is_some_and(|x| x.code == 7 && x.signal.is_none()));
    // A pane that has ended is handed over too.
    update(&e);
    assert_eq!(process(&e, "x").exit.unwrap().code, 7);
    e.wait_for("x", "got yes");
}

/// As much as the history holds, in bursts, so that it takes a few seconds.
const BURSTS: &str = r#"awk 'BEGIN { for (i = 1; i <= 90000; i++) {
    printf "n %d\r\n", i; if (i % 600 == 0) { fflush(); system("sleep 0.01") } } }'; sleep 100"#;

#[test]
fn many_updates_under_load_lose_nothing() {
    let e = Env::new("up-load");
    for name in ["a", "b", "c", "d"] {
        e.script(name, BURSTS);
    }
    let mut busy = 0;
    for _ in 0..10 {
        busy += usize::from(!e.ok(&["capture", "-s", "d"]).contains("n 90000\n"));
        update(&e);
    }
    for name in ["a", "b", "c", "d"] {
        assert_eq!(numbers(&e.wait_for(name, "n 90000\n")), 90_000);
    }
    assert!(busy > 0, "the programs had ended before the updates");
}

#[test]
fn everything_known_is_kept() {
    let e = Env::new("up-all");
    e.ok(&["new", "api", "--", "/bin/sh", "-c", "printf '\\033]0;my title\\007\\033[31mred'; sleep 100"]);
    e.ok(&["split", "-s", "api", "right"]);
    e.ok(&["tab", "-s", "api"]);
    e.ok(&["new", "full", "--", "/bin/sh", "-c", "echo below; printf '\\033[?1049h\\033[2J\\033[Hfull'; sleep 100"]);
    e.wait_for("full", "full");
    e.ok(&["report", "-s", "full", "blocked", "--kind", "question", "--message", "well?"]);
    let list = |e: &Env| {
        let mut sessions = e.client().call::<SessionList>(Call::SessionList(Empty {})).unwrap().sessions;
        // These only say which was used more recently.
        sessions.sort_by_key(|s| s.used);
        sessions.iter_mut().for_each(|s| s.used = 0);
        sessions
    };
    until("the title", || format!("{:?}", list(&e)).contains("my title"));
    let digest = |s: &str| {
        let mut f = Follower::new(&e, s);
        while f.term.is_none() {
            f.step();
        }
        f.digest()
    };
    let (before, screen) = (list(&e), digest("full"));
    assert!(format!("{before:?}").contains("well?"), "{before:?}");
    update(&e);
    assert_eq!(list(&e), before);
    assert_eq!(digest("full"), screen);
}

#[test]
fn an_update_that_cannot_work_changes_nothing() {
    let e = Env::new("up-no");
    e.script("x", "i=0; while :; do i=$((i+1)); echo n $i; sleep 0.01; done");
    e.wait_for("x", "n 5\n");
    let old = script(&e, "old", "#!/bin/sh\necho usage >&2; exit 2\n");
    let answers = r#"{"handover":1,"snapshot_format":"ghostty-2ebb50de"}"#;
    // It answers, but is gone when it is needed.
    let gone = script(&e, "gone", &format!("#!/bin/sh\necho '{answers}'; rm -f \"$0\"\n"));
    for (program, why) in [
        (e.dir.join("none"), "can't start"),
        (old, "can't take over"),
        (gone, "can't start"),
        ("relative".into(), "absolute"),
    ] {
        let error = ask(&e, Some(&program)).expect("it can't be done");
        assert_eq!(error.code, ErrorCode::UpdateFailed);
        assert!(error.message.contains(why), "{}", error.message);
        let n = numbers(&e.ok(&["capture", "-s", "x"]));
        e.wait_for("x", &format!("n {}\n", n + 5));
    }
    // And then one that works.
    update(&e);
    let n = numbers(&e.ok(&["capture", "-s", "x"]));
    numbers(&e.wait_for("x", &format!("n {}\n", n + 5)));
}

/// This version, but it says that it reads other snapshots.
fn other_format(e: &Env) -> std::path::PathBuf {
    let own = env!("CARGO_BIN_EXE_ottertty");
    let info = r#"{"handover":1,"snapshot_format":"ghostty-of-tomorrow"}"#;
    script(e, "new", &format!("#!/bin/sh\n[ $2 = takeover-info ] && echo '{info}' && exit\nexec '{own}' \"$@\"\n"))
}

#[test]
fn another_snapshot_format_goes_through_text() {
    let e = Env::new("up-text");
    let new = other_format(&e);
    // It tells about changes of its size.
    let full = "trap 'echo size $(stty size)' WINCH; echo below; printf '\\033[?1049h\\033[2J\\033[H\\033[7mfull\\033[0m\\r\\n'
        while :; do sleep 0.05; done";
    e.script("full", full);
    e.script("busy", BURSTS);
    e.wait_for("full", "full");
    e.wait_for("busy", "n 1000\n");
    for _ in 0..3 {
        update_to(&e, Some(&new));
    }
    assert_eq!(numbers(&e.wait_for("busy", "n 90000\n")), 90_000);
    let text = e.wait_for("full", "size 24 80");
    // A slow program sees only that something has changed.
    assert!(text.contains("full"), "{text}");
    assert!(e.ok(&["capture", "-s", "full", "--format", "vt"]).contains("\x1b[7m"), "the style");
}

#[test]
fn a_version_that_fails_leads_to_a_restore() {
    let e = Env::new("up-crash");
    e.ok(&["new", "x", "--", "/bin/sh", "-c", "echo hello; sleep 100"]);
    e.wait_for("x", "hello");
    let info = r#"{"handover":1,"snapshot_format":"ghostty-2ebb50de"}"#;
    let bad = script(&e, "bad", &format!("#!/bin/sh\n[ $2 = takeover-info ] && echo '{info}' && exit\nexit 1\n"));
    let (pid, sleep) = (status(&e).pid, process(&e, "x").pid.unwrap());
    assert_eq!(ask(&e, Some(&bad)), None);
    e.ok(&["ls"]);
    assert_ne!(status(&e).pid, pid);
    e.wait_for("x", "Was running");
    e.wait_for("x", "hello");
    until("the program's end", || !alive(sleep));
}

#[test]
fn commands_that_wait_go_on() {
    let e = Env::new("up-wait");
    e.ok(&["new", "x"]);
    let run = |args: &[&str]| e.cmd(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let work = "sleep 1; echo made it; exit 5";
    let waiting = run(&["run", "--wait", "-s", "x", "--", "/bin/sh", "-c", work]);
    let status = run(&["wait", "-s", "x", "--for", "done", "--timeout", "15"]);
    until("the program", || panes(&e).len() == 2);
    std::thread::sleep(std::time::Duration::from_millis(300));
    e.ok(&["server", "restart"]);
    e.ok(&["report", "-s", "x", "done", "--message", "all well"]);
    let out = waiting.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(5), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "made it\n");
    let out = status.wait_with_output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("all well"), "{out:?}");
}

fn panes(e: &Env) -> Vec<PaneInfo> {
    let list = e.client().call::<SessionList>(Call::SessionList(Empty {})).unwrap();
    list.sessions.iter().flat_map(|s| s.panes()).cloned().collect()
}

/// How many files the server has open.
fn open_files(pid: u32) -> usize {
    let out = std::process::Command::new("lsof").args(["-p", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().count()
}

#[test]
fn no_descriptor_is_left_behind() {
    let e = Env::new("up-fds");
    e.script("x", "sleep 100");
    e.script("y", "sleep 100");
    update(&e);
    let pid = status(&e).pid;
    let before = open_files(pid);
    (0..3).for_each(|_| update(&e));
    until("the same number", || open_files(pid) <= before);
    e.ok(&["kill", "x"]);
    e.ok(&["kill", "y"]);
}

#[test]
fn a_full_screen_editor_goes_on() {
    if std::process::Command::new("nvim").arg("--version").output().is_err() {
        return eprintln!("skipped: nvim is not installed");
    }
    let e = Env::new("up-nvim");
    e.ok(&["new", "x", "--", "nvim", "--clean", "file.txt"]);
    let keys = |keys: &[&str]| {
        let mut args = vec!["send-key", "-s", "x"];
        args.extend(keys);
        e.ok(&args);
    };
    e.wait_for("x", "file.txt");
    keys(&["i"]);
    e.ok(&["send", "-s", "x", "unsaved text"]);
    e.wait_for("x", "unsaved text");
    let before = e.ok(&["capture", "-s", "x"]);
    update(&e);
    assert_eq!(e.ok(&["capture", "-s", "x"]), before);
    e.ok(&["send", "-s", "x", " and more"]);
    e.wait_for("x", "unsaved text and more");
    keys(&["escape"]);
    e.ok(&["send", "-s", "x", ":wq"]);
    keys(&["enter"]);
    until("the file", || fs::read_to_string(e.dir.join("file.txt")).is_ok_and(|t| t == "unsaved text and more\n"));
}
