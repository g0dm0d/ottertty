//! A real server and the real CLI. Every test has its own server, so they run in parallel.
mod common;

use common::*;
use ottertty_client::{Client, Error, is_code};
use ottertty_proto::{
    api::*,
    frame::{Frame, FrameKind, HEADER_LEN},
};
use std::{
    collections::HashSet,
    io::Write,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    process::Stdio,
    thread::{self, sleep},
    time::{Duration, Instant},
};

#[test]
fn a_shell_outlives_its_clients_and_keeps_all_history() {
    let e = Env::new("outlive");
    let id = e.ok(&["new", "api"]).split_whitespace().next().unwrap().to_owned();
    // Text typed earlier would leave the prompt in front of the first line of output.
    e.wait_for("api", "$");
    e.ok(&["send", "-s", "api", "i=0; while [ $i -lt 3000 ]; do i=$((i+1)); echo line-$i; done; echo all-$((1+1))"]);
    e.ok(&["send-key", "-s", &id, "enter"]);
    let text = e.wait_for(&id[..8], "all-2");
    let lines: Vec<_> = text.lines().filter(|l| l.starts_with("line-")).collect();
    assert_eq!(lines.len(), 3000);
    assert_eq!((lines[0], lines[2999]), ("line-1", "line-3000"));
    // The same shell still answers.
    e.ok(&["send", "-s", "api", "echo i=$i\r"]);
    e.wait_for("api", "i=3000");
}

#[test]
fn copies_attached_to_a_busy_pane_equal_the_reference() {
    let e = Env::new("copies");
    e.script("busy", &format!("sleep 0.3; {BUSY}; printf '\\033]2;END\\007'; sleep 100"));
    let copies: Vec<_> = thread::scope(|scope| {
        let e = &e;
        let follow = move |i: u64| {
            // Terminals can't move between threads, so each is created in its own.
            sleep(Duration::from_millis(300 + i * 25));
            let mut f = Follower::new(e, "busy");
            // The script ends with a title, so there is no need to search the screen.
            while f.term.as_ref().is_none_or(|t| t.title() != "END") {
                assert!(f.step());
            }
            (f.digest(), f.snapshots)
        };
        let threads: Vec<_> = (0..12).map(|i| scope.spawn(move || follow(i))).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let mut fresh = Follower::new(&e, "busy");
    while fresh.term.is_none() {
        fresh.step();
    }
    let want = fresh.digest();
    for (i, (digest, snapshots)) in copies.iter().enumerate() {
        assert!(*digest == want, "copy {i} differs after {snapshots} snapshots");
    }
}

#[test]
fn a_client_that_stops_reading_recovers_and_hurts_nobody() {
    let e = Env::new("lag");
    e.script("busy", &format!("sleep 0.5; {BUSY}; {BUSY}; {BUSY}; printf '\\033]2;END\\007'; sleep 100"));
    e.script("other", "cat");
    let mut stuck = Follower::new(&e, "busy");
    // While it isn't reading, the busy pane finishes and the other pane answers at once.
    until("the busy pane to finish", || {
        let start = Instant::now();
        e.ok(&["send", "-s", "other", "ping\r"]);
        e.ok(&["capture", "-s", "other"]);
        // If it were held up, it would be for as long as the other client doesn't read: forever.
        assert!(start.elapsed() < Duration::from_secs(10), "slowed down: {:?}", start.elapsed());
        let s: SessionInfo = e.client().call(Call::SessionGet(SessionParams { session: "busy".into() })).unwrap();
        s.tabs[0].panes[0].title == "END"
    });
    while stuck.term.as_ref().is_none_or(|t| t.title() != "END") {
        stuck.step();
    }
    assert!(stuck.snapshots >= 2, "it never fell behind");
    let mut fresh = Follower::new(&e, "busy");
    while fresh.term.is_none() {
        fresh.step();
    }
    assert!(stuck.digest() == fresh.digest());
}

#[test]
fn servers_starting_at_once_leave_one() {
    let e = Env::new("race");
    let started: Vec<_> = (0..8)
        .map(|i| e.cmd(&["new", &format!("n{i}")]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap())
        .collect();
    for c in started {
        let o = c.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let list: SessionList = serde_json::from_str(&e.ok(&["ls", "--json"])).unwrap();
    let labels: HashSet<_> = list.sessions.iter().filter_map(|s| s.label.clone()).collect();
    assert_eq!(labels.len(), 8);
    assert!(e.fails(1, &["server", "run"]).contains("already running"));
}

#[test]
fn bad_messages_get_errors_and_the_server_lives_on() {
    let e = Env::new("bad");
    e.ok(&["ls"]);
    let mut c = e.client();
    assert!(is_code(&c.call_raw("session.fly", serde_json::json!({})), ErrorCode::UnknownMethod));
    assert!(is_code(&c.call_raw("pane.write", serde_json::json!({"text": "x"})), ErrorCode::InvalidParams));
    c.call::<SessionList>(Call::SessionList(Empty {})).unwrap();

    let hello = |s: &mut UnixStream, body: &str| {
        s.set_read_timeout(Some(LONG)).unwrap();
        Frame { kind: FrameKind::Control, stream: 0, payload: body.into() }.write_to(s).unwrap();
        String::from_utf8(Frame::read_from(s).unwrap().unwrap().payload).unwrap()
    };
    let good = r#"{"protocol":1,"version":"x","snapshot_format":"other","encodings":["json"]}"#;
    let connect = || UnixStream::connect(e.socket()).unwrap();
    let say = |s: &mut UnixStream, body: &str| hello(s, body);

    // Broken JSON: an error, and the connection goes on.
    let mut s = connect();
    assert!(hello(&mut s, good).contains("welcome"));
    assert!(say(&mut s, "{oops").contains("invalid_request"));
    assert!(say(&mut s, r#"{"id":5,"method":"server.status"}"#).contains(r#""id":5"#));
    // Another snapshot format only rules out attaching.
    e.script("x", "cat");
    assert!(say(&mut s, r#"{"id":6,"method":"pane.attach","params":{"session":"x"}}"#).contains("unsupported"));
    // A frame that is too long: an error, then the end.
    let mut head = [0xff; HEADER_LEN];
    head[4] = 1;
    s.write_all(&head).unwrap();
    let f = Frame::read_from(&mut s).unwrap().unwrap();
    assert!(String::from_utf8(f.payload).unwrap().contains("limit"));
    assert!(matches!(Frame::read_from(&mut s), Ok(None) | Err(_)));

    let old = hello(&mut connect(), &good.replace(r#""protocol":1"#, r#""protocol":0"#));
    assert!(old.contains("update the client"), "{old}");
    let new = hello(&mut connect(), r#"{"protocol":99}"#);
    assert!(new.contains("update the server"), "{new}");
    assert!(hello(&mut connect(), "hi").contains("hello"));
    e.ok(&["server", "status"]);
}

#[test]
fn the_server_keeps_no_pipe_of_its_starter() {
    let e = Env::new("pipes");
    let ottertty = e.cmd(&[]).get_program().to_owned();
    let mut c = std::process::Command::new("/bin/sh");
    c.args(["-c", r#""$0" ls 9>&1 >/dev/null"#]).arg(ottertty).env("OTTERTTY_SOCKET", e.socket());
    let start = Instant::now();
    assert!(c.output().unwrap().status.success());
    assert!(start.elapsed() < Duration::from_secs(8), "waited until the server left");
}

#[test]
fn targets_and_exit_codes() {
    let e = Env::new("targets");
    e.fails(4, &["server", "status"]);
    e.fails(4, &["server", "stop"]);
    let a = e.script("same", "cat");
    let b = e.script("same", "cat");
    let err = e.fails(3, &["capture", "-s", "same"]);
    assert!(err.contains(&a) && err.contains(&b), "{err}");
    e.fails(3, &["capture", "-s", "nothing"]);
    e.fails(3, &["kill", &a, "typo"]);
    assert_eq!(e.ok(&["ls"]).lines().count(), 3, "a typo must close nothing");
    assert!(e.fails(2, &["capture"]).contains("-s SESSION"));
    e.fails(2, &["frobnicate"]);
    e.fails(1, &["send-key", "-s", &a, "enter", "nokey"]);
    let err: serde_json::Value = serde_json::from_str(&e.fails(3, &["capture", "-s", "nothing", "--json"])).unwrap();
    assert_eq!(err["error"]["code"], "not_found");
    e.fails(1, &["new", "-c", "/does/not/exist"]);
    e.fails(1, &["server", "stop"]);
    e.ok(&["kill", &a, &b]);
    assert_eq!(e.ok(&["ls"]).lines().count(), 1);
}

#[test]
fn a_program_inside_controls_its_own_pane() {
    let e = Env::new("inside");
    let bin = env!("CARGO_BIN_EXE_ottertty");
    e.script("me", &format!("printf 'hello from %s\\n' $TERM_PROGRAM; {bin} capture > out; echo ready; cat"));
    e.wait_for("me", "ready");
    assert_eq!(std::fs::read_to_string(e.dir.join("out")).unwrap(), "hello from ottertty\n");
}

#[test]
fn a_capture_has_everything_written_before_it() {
    let e = Env::new("settle");
    let bin = env!("CARGO_BIN_EXE_ottertty");
    let check = format!("{bin} capture | grep -q \"^mark-$i$\" || echo miss-$i >> misses");
    e.script("s", &format!("for i in $(seq 100); do echo mark-$i; {check}; done; echo fini; cat"));
    e.wait_for("s", "fini");
    assert_eq!(std::fs::read_to_string(e.dir.join("misses")).unwrap_or_default(), "");
}

#[test]
fn programs_end_and_panes_close() {
    let e = Env::new("ending");
    e.ok(&["ls"]);
    let mut c = e.client();
    c.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams::default())).unwrap();
    // The background job keeps the PTY open. The pane closes anyway.
    e.ok(&["new", "gone", "--", "/bin/sh", "-c", "sleep 60 & exit 3"]);
    let mut names = vec![];
    let mut last = 0;
    loop {
        let event = c.event().unwrap();
        assert!(event.seq > last);
        last = event.seq;
        if let EventKind::PaneExited { exit, .. } = &event.kind {
            assert_eq!(*exit, ExitInfo { code: 3, signal: None });
        }
        let name = serde_json::to_value(&event.kind).unwrap()["event"].as_str().unwrap().to_owned();
        if name != "pane_program_changed" {
            names.push(name.clone());
        }
        if name == "session_closed" {
            break;
        }
    }
    assert_eq!(names, ["session_created", "pane_created", "pane_exited", "pane_closed", "session_closed"]);

    // A command that doesn't exist stays readable with --keep-open.
    e.ok(&["new", "typo", "--keep-open", "--", "no-such-program"]);
    e.wait_for("typo", "no-such-program");
    until("the exit status", || e.ok(&["ls"]).contains("(exit 127)"));
    assert!(e.fails(1, &["send", "-s", "typo", "x"]).contains("ended"));
    e.ok(&["kill", "typo"]);
}

#[test]
fn closing_ends_stubborn_programs() {
    let e = Env::new("stubborn");
    e.script("s", "trap '' HUP TERM INT; echo pid=$$; while :; do sleep 1; done");
    let text = e.wait_for("s", "pid=");
    let pid = text.split("pid=").nth(1).unwrap().lines().next().unwrap().trim().parse().unwrap();
    assert!(alive(pid));
    e.ok(&["kill", "s"]);
    until("the program to end", || !alive(pid));
}

#[test]
fn stopping_ends_programs_first() {
    let e = Env::new("stop");
    e.script("s", "trap '' HUP; echo pid=$$; while :; do sleep 1; done");
    let text = e.wait_for("s", "pid=");
    let pid = text.split("pid=").nth(1).unwrap().lines().next().unwrap().trim().parse().unwrap();
    e.ok(&["server", "stop", "--force"]);
    assert!(!alive(pid));
    e.fails(4, &["server", "status"]);
}

#[test]
fn an_idle_server_leaves() {
    let e = Env::new("idle");
    e.ok(&["ls"]);
    let status: serde_json::Value = serde_json::from_str(&e.ok(&["server", "status", "--json"])).unwrap();
    let pid = status["pid"].as_u64().unwrap() as u32;
    sleep(Duration::from_secs(5));
    assert!(alive(pid));
    until("the server to leave", || !alive(pid));
    assert!(!e.socket().exists());
}

#[test]
fn input_is_exact_and_a_program_that_never_reads_only_blocks_its_sender() {
    let e = Env::new("input");
    // Raw mode, since a cooked terminal line has a length limit.
    e.script("in", "stty raw -echo; echo ready; head -c 3000000 > got; echo; echo stored");
    e.wait_for("in", "ready");
    let data: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 + i / 251) as u8).collect();
    let mut send = e.cmd(&["send", "-s", "in", "-"]).stdin(Stdio::piped()).spawn().unwrap();
    send.stdin.take().unwrap().write_all(&data).unwrap();
    assert!(send.wait().unwrap().success());
    e.wait_for("in", "stored");
    assert!(std::fs::read(e.dir.join("got")).unwrap() == data);

    e.script("deaf", "stty raw -echo; echo ready; sleep 100");
    e.wait_for("deaf", "ready");
    let mut stuck = e.cmd(&["send", "-s", "deaf", "-"]).stdin(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut stdin = stuck.stdin.take().unwrap();
    let feeder = thread::spawn(move || drop(stdin.write_all(&vec![b'x'; 20_000_000])));
    sleep(Duration::from_millis(500));
    assert!(stuck.try_wait().unwrap().is_none(), "20 MB can't have been taken");
    let start = Instant::now();
    e.ok(&["capture", "-s", "deaf"]);
    e.ok(&["ls"]);
    // Waiting for the program would take 100 seconds.
    assert!(start.elapsed() < Duration::from_secs(10));
    // Closing the pane releases the sender.
    e.ok(&["kill", "deaf"]);
    assert!(!stuck.wait().unwrap().success());
    feeder.join().unwrap();
}

#[test]
fn a_closed_pipe_is_not_an_error() {
    let e = Env::new("pipe");
    e.script("big", &format!("{BUSY}; printf '\\033]2;END\\007'; sleep 100"));
    let mut c = e.cmd(&["capture", "-s", "big"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop(c.stdout.take());
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success() && o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn directory_environment_and_command_are_reported() {
    let e = Env::new("report");
    std::fs::create_dir(e.dir.join("sub")).unwrap();
    let out =
        e.cmd(&["new", "r", "-c", "sub", "--env", "A=1", "--env", "MINE"]).env("MINE", "x y").env("LEAK", "z").output();
    assert!(out.unwrap().status.success());
    e.ok(&["send", "-s", "r", "echo \"[$A|$MINE|$LEAK]\"; cd ..; exec sleep 77\r"]);
    e.wait_for("r", "[1|x y|]");
    let get = || e.client().call::<SessionInfo>(Call::SessionGet(SessionParams { session: "r".into() })).unwrap();
    until("sleep in the foreground", || get().tabs[0].panes[0].command == "sleep");
    let pane = get().tabs[0].panes[0].clone();
    assert_eq!(PathBuf::from(&pane.directory), e.dir);
    assert_eq!(get().tabs[0].layout, LayoutInfo::Pane { pane: pane.id });
}

#[test]
fn a_resize_reaches_the_program_and_the_copies() {
    let e = Env::new("resize");
    e.script("r", "trap 'stty size' WINCH; echo ready; while :; do sleep 0.1; done");
    e.wait_for("r", "ready");
    let mut f = Follower::new(&e, "r");
    let resize = ResizeParams { target: on("r"), cols: 101, rows: 33, cell_width: None, cell_height: None };
    e.client().call::<Empty>(Call::PaneResize(resize.clone())).unwrap();
    e.wait_for("r", "33 101");
    while f.term.as_ref().is_none_or(|t| t.size().unwrap() != (101, 33) || t.cursor().unwrap().1 < 2) {
        f.step();
    }
    let zero = Call::PaneResize(ResizeParams { cols: 0, ..resize });
    assert!(is_code(&e.client().call::<Empty>(zero), ErrorCode::InvalidParams));
}

#[test]
fn the_socket_is_private() {
    let e = Env::new("private");
    e.ok(&["ls"]);
    assert_eq!(std::fs::metadata(e.socket()).unwrap().permissions().mode() & 0o777, 0o600);
    std::fs::create_dir(e.dir.join("open")).unwrap();
    std::fs::set_permissions(e.dir.join("open"), std::fs::Permissions::from_mode(0o777)).unwrap();
    let o = e.cmd(&["ls"]).env("OTTERTTY_SOCKET", e.dir.join("open/s")).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stderr).contains("writable by other users"));
    assert!(matches!(Client::connect(&e.dir.join("open/s")), Err(Error::NoServer)));
}

/// Not a check: prints numbers. Run in release mode with `--ignored --nocapture`.
#[test]
#[ignore]
fn measure() {
    let e = Env::new("measure");
    e.script("idle", "cat");
    let mut c = e.client();
    for (name, call) in [
        ("server.status", Call::ServerStatus(Empty {})),
        ("session.list", Call::SessionList(Empty {})),
        ("pane.write", Call::PaneWrite(WriteParams { target: on("idle"), text: "x".into() })),
    ] {
        let mut times: Vec<_> = (0..5000)
            .map(|_| {
                let t = Instant::now();
                c.call::<serde_json::Value>(call.clone()).unwrap();
                t.elapsed()
            })
            .collect();
        times.sort();
        println!("{name}: median {:?}, 99% {:?}", times[2500], times[4950]);
    }
    std::fs::write(e.dir.join("data"), "0123456789 \x1b[31mred\x1b[0m some more text\r\n".repeat(5_000_000)).unwrap();
    let size = std::fs::metadata(e.dir.join("data")).unwrap().len() as f64 / 1e6;
    e.script("flow", "stty raw; sleep 0.5; cat data; printf '\\033]2;END\\007'; sleep 100");
    let mut f = Follower::new(&e, "flow");
    while f.term.as_ref().is_none_or(|t| t.cursor().unwrap() == (0, 0)) {
        f.step();
    }
    let t = Instant::now();
    while f.term.as_ref().unwrap().title() != "END" {
        f.step();
    }
    let s = t.elapsed().as_secs_f64();
    println!("stream: {size:.0} MB in {s:.2} s, {:.0} MB/s, {} snapshot(s)", size / s, f.snapshots);
}

fn appearance(background: [u8; 3], dark: bool) -> AppearanceParams {
    let palette = (0..16).map(|i| Color([i, i, i])).collect();
    AppearanceParams {
        foreground: Color([1, 2, 3]),
        background: Color(background),
        cursor: Color([7, 8, 9]),
        palette,
        dark,
    }
}

/// Asks for the background color, then prints the answer with the escapes made visible.
const ASK_BACKGROUND: &str = r"stty raw -echo; printf '\033]11;?\033\\'; a=$(dd bs=1 count=24 2>/dev/null | tr -d '\033'); stty sane; echo; echo bg $a";

#[test]
fn programs_learn_the_window_s_colors() {
    let e = Env::new("colors");
    e.script("before", &format!("read x; {ASK_BACKGROUND}"));
    let mut c = e.client();
    c.call::<Empty>(Call::ServerSetAppearance(appearance([4, 5, 6], true))).unwrap();
    e.ok(&["send-key", "-s", "before", "enter"]);
    e.wait_for("before", "bg ]11;rgb:0404/0505/0606");
    e.script("after", ASK_BACKGROUND);
    e.wait_for("after", "bg ]11;rgb:0404/0505/0606");
    // A program that asked to hear about changes hears about them.
    e.script("follows", r"stty raw -echo; printf '\033[?2031hready\r\n'; a=$(dd bs=1 count=9 2>/dev/null | tr -d '\033'); stty sane; echo got $a");
    e.wait_for("follows", "ready");
    c.call::<Empty>(Call::ServerSetAppearance(appearance([250, 250, 250], false))).unwrap();
    e.wait_for("follows", "got [?997;2n");

    let mut short = appearance([0, 0, 0], true);
    short.palette.pop();
    assert!(is_code(&c.call::<Empty>(Call::ServerSetAppearance(short)), ErrorCode::InvalidParams));
    let mut bad = Call::ServerSetAppearance(appearance([0, 0, 0], true)).params();
    bad["cursor"] = "red".into();
    let error = c.call_raw("server.set_appearance", bad).unwrap_err().to_string();
    assert!(error.contains("red"), "{error}");
}

#[test]
fn programs_learn_the_size_in_pixels() {
    let e = Env::new("pixels");
    e.script("p", r"read x; stty raw -echo; printf '\033[14t'; a=$(dd bs=1 count=12 2>/dev/null | tr -d '\033'); stty sane; echo; echo size $a");
    let mut c = e.client();
    let size =
        |w, h| Call::PaneResize(ResizeParams { target: on("p"), cols: 100, rows: 30, cell_width: w, cell_height: h });
    for (w, h) in [(Some(9), None), (None, Some(9)), (Some(0), Some(9))] {
        assert!(is_code(&c.call::<Empty>(size(w, h)), ErrorCode::InvalidParams));
    }
    c.call::<Empty>(size(Some(9), Some(18))).unwrap();
    e.ok(&["send-key", "-s", "p", "enter"]);
    e.wait_for("p", "size [4;540;900t");
}

#[test]
fn clearing_erases_history_everywhere() {
    let e = Env::new("clear");
    // Answers Ctrl+L, as shells do.
    let script = r"i=0; while [ $i -lt 200 ]; do echo old-$i; i=$((i+1)); done; stty raw -echo; printf 'ready\r\n'
        k=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' '); printf '\033[2J\033[Hkey %s\r\ndone\r\n' $k; sleep 30";
    e.script("c", script);
    e.wait_for("c", "ready");
    let mut f = Follower::new(&e, "c");
    while f.term.is_none() {
        assert!(f.step());
    }
    e.client().call::<Empty>(Call::PaneClear(PaneParams { target: on("c") })).unwrap();
    let text = e.wait_for("c", "done");
    assert!(text.contains("key 0c") && !text.contains("old-"), "{text}");
    while !f.digest().contains("done") {
        assert!(f.step());
    }
    let mut fresh = Follower::new(&e, "c");
    while fresh.term.is_none() {
        assert!(fresh.step());
    }
    assert!(f.digest() == fresh.digest());

    // A full-screen program is left alone.
    e.script("full", r"echo old-line; printf '\033[?1049hfull\r\n'; stty -echo raw; dd bs=1 count=1 2>/dev/null | od -An -tx1; sleep 30");
    e.wait_for("full", "full");
    e.client().call::<Empty>(Call::PaneClear(PaneParams { target: on("full") })).unwrap();
    e.ok(&["send", "-s", "full", "z"]);
    e.wait_for("full", "7a");
}

#[test]
fn clearing_waits_for_an_unfinished_sequence() {
    let e = Env::new("clearmid");
    e.script("c", r"echo old-line; printf '\033]2;ti'; read x; printf 'tle\007'; echo done; sleep 30");
    until("the program to wait", || e.ok(&["capture", "-s", "c"]).contains("old-line"));
    sleep(Duration::from_millis(200));
    e.client().call::<Empty>(Call::PaneClear(PaneParams { target: on("c") })).unwrap();
    e.ok(&["send-key", "-s", "c", "enter"]);
    e.wait_for("c", "done");
    let s: SessionInfo = e.client().call(Call::SessionGet(SessionParams { session: "c".into() })).unwrap();
    assert_eq!(s.tabs[0].panes[0].title, "title");
}

#[test]
fn open_reports_a_missing_session_itself() {
    let e = Env::new("open");
    assert!(e.fails(3, &["open", "nope"]).contains("nope"));
}

#[test]
fn a_file_is_found_from_the_directory_of_its_pane() {
    let e = Env::new("file");
    std::fs::create_dir(e.dir.join("sub")).unwrap();
    std::fs::write(e.dir.join("sub/x.rs"), "").unwrap();
    e.script("f", "cd sub; echo ready; cat");
    e.wait_for("f", "ready");
    let find = |paths: &[&str]| {
        let target = Target { session: Some("f".into()), pane: None };
        let paths = paths.iter().map(|p| p.to_string()).collect();
        e.client().call::<FindFileResult>(Call::PaneFindFile(FindFileParams { target, paths })).unwrap().file
    };
    let path = e.dir.join("sub/x.rs").to_string_lossy().into_owned();
    assert_eq!(find(&["y.rs", "x.rs"]), Some(FoundFile { index: 1, path: path.clone() }));
    assert_eq!(find(&["~/sub/x.rs"]), Some(FoundFile { index: 0, path }));
    assert_eq!(find(&["y.rs", "."]), None);
}
