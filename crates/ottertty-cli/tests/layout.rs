//! Tabs and splits on a real server.
mod common;

use common::*;
use ottertty_client::{Client, Status, Workspace, is_code};
use ottertty_proto::api::*;
use std::time::Duration;

fn get(c: &mut Client, session: &str) -> SessionInfo {
    c.call(Call::SessionGet(SessionParams { session: session.into() })).unwrap()
}

fn list(e: &Env) -> Vec<SessionInfo> {
    e.client().call::<SessionList>(Call::SessionList(Empty {})).unwrap().sessions
}

fn pane(id: &str) -> Target {
    Target { pane: Some(id.into()), session: None }
}

fn sh(script: &str) -> Program {
    Program { command: ["/bin/sh", "-c", script].map(String::from).into(), keep_open: true, ..Default::default() }
}

fn split(c: &mut Client, at: &str, side: Side, script: &str) -> PanePlace {
    c.call(Call::PaneSplit(SplitParams { target: pane(at), side, program: sh(script), focus: false })).unwrap()
}

#[test]
fn a_layout_survives_its_clients() {
    let e = Env::new("layout");
    // Every pane runs `sh` for a moment before it becomes `cat`. Without `exec`, dash would stay.
    let settled = |s: &SessionInfo| s.panes().all(|p| p.command == "cat");
    let id = e.script("api", "exec cat");
    let before = {
        let mut c = e.client();
        let first = get(&mut c, &id).tabs[0].active_pane.clone();
        let right = split(&mut c, &first, Side::Right, "exec cat");
        let below = split(&mut c, &right.pane, Side::Down, "exec cat");
        assert_eq!((&right.session, &right.tab), (&below.session, &below.tab));
        let new =
            CreateTabParams { session: id.clone(), label: Some("logs".into()), program: sh("exec cat"), focus: true };
        let tab: PanePlace = c.call(Call::TabCreate(new)).unwrap();
        let weights = |tab: &str, path: &[usize], w: &[u32]| {
            Call::LayoutSetWeights(WeightsParams { tab: tab.into(), path: path.into(), weights: w.into() })
        };
        c.call::<Empty>(weights(&right.tab, &[], &[3, 1])).unwrap();
        assert!(is_code(&c.call::<Empty>(weights(&right.tab, &[0], &[3, 1])), ErrorCode::InvalidParams));
        let focus = |target, side| Call::PaneFocus(FocusParams { target, side });
        let at: PanePlace = c.call(focus(pane(&below.pane), Some(Side::Left))).unwrap();
        assert_eq!(at.pane, first);
        c.call::<Empty>(Call::PaneZoom(ZoomParams { target: pane(&below.pane), zoomed: None })).unwrap();
        c.call::<Empty>(Call::TabMove(MoveTabParams { tab: tab.tab.clone(), index: 0 })).unwrap();

        until("every program to start", || settled(&get(&mut c, &id)));
        let s = get(&mut c, &id);
        assert_eq!(s.tabs.iter().map(|t| t.label.as_deref()).collect::<Vec<_>>(), [Some("logs"), None]);
        let t = s.current().unwrap();
        assert_eq!((&t.id, &t.active_pane, t.zoomed), (&right.tab, &below.pane, true));
        let leaf = |p: &str| LayoutInfo::Pane { pane: p.into() };
        let inner = LayoutInfo::Split {
            direction: Direction::Column,
            children: vec![leaf(&right.pane), leaf(&below.pane)],
            weights: vec![1, 1],
        };
        let whole =
            LayoutInfo::Split { direction: Direction::Row, children: vec![leaf(&first), inner], weights: vec![3, 1] };
        assert_eq!(t.layout, whole);
        s
    };
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(get(&mut e.client(), &id), before);
}

#[test]
fn the_cli_builds_a_layout() {
    let e = Env::new("cli");
    let id = e.script("api", "cat");
    let mut c = e.client();
    let first = get(&mut c, &id).tabs[0].active_pane.clone();
    let new = |args: &[&str]| e.ok(args).trim().to_owned();
    let right = new(&["split", "right", "-p", &first, "--", "cat"]);
    let below = new(&["split", "down", "-p", &right, "--focus", "--", "cat"]);
    let logs = new(&["tab", "-s", "api", "--label", "logs", "--", "cat"]);
    let s = get(&mut c, &id);
    assert_eq!(s.tabs.iter().map(|t| t.panes.len()).collect::<Vec<_>>(), [3, 1]);
    assert_eq!(
        (s.current().unwrap().active_pane.clone(), s.tabs[1].active_pane.clone()),
        (below.clone(), logs.clone())
    );
    assert_eq!(new(&["focus", "left", "-p", &below]), first);
    e.ok(&["zoom", "-p", &below]);
    assert!(get(&mut c, &id).tabs[0].zoomed);
    e.ok(&["zoom", "--off", "-p", &below]);
    assert!(!get(&mut c, &id).tabs[0].zoomed);
    e.ok(&["move", "-p", &below, "--above", &logs]);
    assert_eq!(get(&mut c, &id).tabs[1].panes.iter().map(|p| &p.id).collect::<Vec<_>>(), [&below, &logs]);
    e.ok(&["move", "-p", &below, "--new-tab"]);
    let tree = e.ok(&["ls"]);
    assert_eq!(tree.lines().count(), 1 + 1 + 3 + 4, "{tree}");
    assert!([&first, &right, &below, &logs].iter().all(|p| tree.contains(*p)), "{tree}");
    e.ok(&["close", "-p", &right]);
    e.ok(&["close", "--tab", "-p", &logs]);
    assert_eq!(get(&mut c, &id).panes().map(|p| p.id.clone()).collect::<Vec<_>>(), [first, below]);
    e.fails(2, &["move", "-s", "api"]);
    e.fails(2, &["split", "right"]);
    e.fails(3, &["split", "right", "-p", "p_nothere"]);
}

#[test]
fn run_waits_for_output_and_exit_code() {
    let e = Env::new("run");
    let id = e.script("api", "cat");
    let run = |args: &[&str]| {
        let mut all = vec!["run", "-s", "api", "--wait"];
        all.extend(args);
        let o = e.output(&all);
        (o.status.code().unwrap(), String::from_utf8(o.stdout).unwrap())
    };
    // Longer than a screen, and gone before anyone could look.
    let (code, text) = run(&["--", "/bin/sh", "-c", "i=0; while [ $i -lt 200 ]; do i=$((i+1)); echo l$i; done"]);
    let want: String = (1..=200).map(|i| format!("l{i}\n")).collect();
    assert_eq!((code, text), (0, want));
    assert_eq!(run(&["--tab", "--", "/bin/sh", "-c", "echo no; exit 7"]), (7, "no\n".into()));
    assert_eq!(run(&["--", "/bin/sh", "-c", "kill -9 $$"]).0, 137);
    assert_eq!(run(&["--", "no-such-program"]).0, 127);
    assert_eq!(get(&mut e.client(), &id).panes().count(), 1, "finished panes are closed");
    assert_eq!(run(&["--keep-open", "--", "/bin/sh", "-c", "exit 1"]).0, 1);
    assert_eq!(get(&mut e.client(), &id).panes().count(), 2);

    // Interrupting the wait leaves the program alone.
    let mut waiting = e.cmd(&["run", "-s", "api", "--wait", "--", "sleep", "300"]).spawn().unwrap();
    let mut c = e.client();
    until("the program to start", || get(&mut c, &id).panes().any(|p| p.command == "sleep"));
    waiting.kill().unwrap();
    waiting.wait().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(get(&mut c, &id).panes().any(|p| p.command == "sleep" && p.exit.is_none()));
}

#[test]
fn a_moved_pane_keeps_its_program_and_history() {
    let e = Env::new("move");
    let (a, b) = (e.script("a", "echo here; read x; echo got-$x; cat"), e.script("b", "cat"));
    e.wait_for("a", "here");
    let mut c = e.client();
    let (pa, pb) = (get(&mut c, &a).tabs[0].active_pane.clone(), get(&mut c, &b).tabs[0].active_pane.clone());
    let to = |beside: &str| MovePaneParams {
        target: pane(&pa),
        beside: Some(beside.into()),
        side: Some(Side::Up),
        new_tab_in: None,
        focus: true,
    };
    assert!(is_code(&c.call::<PanePlace>(Call::PaneMove(to(&pa))), ErrorCode::InvalidParams));
    assert!(is_code(
        &c.call::<PanePlace>(Call::PaneMove(MovePaneParams { side: None, ..to(&pb) })),
        ErrorCode::InvalidParams
    ));
    let pid = |c: &mut Client| {
        c.call::<ProcessInfo>(Call::PaneProcess(PaneParams { target: pane(&pa) })).unwrap().pid.unwrap()
    };
    let before = pid(&mut c);
    let at: PanePlace = c.call(Call::PaneMove(to(&pb))).unwrap();
    assert_eq!((at.session, at.pane, pid(&mut c)), (b.clone(), pa.clone(), before));
    assert!(e.fails(3, &["capture", "-s", "a"]).contains("no session"), "its old session is empty and closed");
    e.ok(&["send", "-p", &pa, "you\r"]);
    let text = e.wait_for("b", "got-you");
    assert!(text.starts_with("here"), "{text}");

    let new = MovePaneParams { beside: None, side: None, new_tab_in: Some("b".into()), ..to("") };
    c.call::<PanePlace>(Call::PaneMove(new)).unwrap();
    let s = get(&mut c, &b);
    assert_eq!((s.tabs.len(), &s.current().unwrap().active_pane), (2, &pa));
}

#[test]
fn a_split_that_fails_leaves_the_layout_alone() {
    let e = Env::new("nostart");
    let id = e.script("x", "cat");
    let mut c = e.client();
    let before = get(&mut c, &id);
    let program = Program { directory: Some("/no/such/place".into()), ..Default::default() };
    let target = pane(&before.tabs[0].active_pane);
    let r = c.call::<PanePlace>(Call::PaneSplit(SplitParams { target, side: Side::Up, program, focus: true }));
    assert!(is_code(&r, ErrorCode::InvalidParams), "{r:?}");
    // Not the whole session: the script's name changes while it starts.
    let after = get(&mut c, &id);
    assert_eq!((after.tabs.len(), &after.tabs[0].layout), (1, &before.tabs[0].layout));
    assert_eq!(after.tabs[0].active_pane, before.tabs[0].active_pane);
}

#[test]
fn changes_are_announced_and_new_panes_start_where_the_old_one_is() {
    let e = Env::new("announce");
    let id = e.script("x", "cd /; touch /dev/null; exec cat");
    let mut c = e.client();
    until("the program to change its directory", || get(&mut c, &id).tabs[0].panes[0].directory == "/");
    let mut events = e.client();
    events.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams::default())).unwrap();
    let mut event = || loop {
        let kind = events.event().unwrap().kind;
        // These come whenever the scripts get to their next step.
        if !matches!(kind, EventKind::PaneProgramChanged { .. }) {
            return kind;
        }
    };
    let first = get(&mut c, &id).tabs[0].active_pane.clone();
    let new = split(&mut c, &first, Side::Left, "pwd; exec cat");
    assert_eq!(event(), EventKind::PaneCreated { pane: new.pane.clone() });
    assert_eq!(event(), EventKind::LayoutChanged);
    // The pane that has the focus already: nothing changes, nothing is said.
    c.call::<PanePlace>(Call::PaneFocus(FocusParams { target: pane(&first), side: None })).unwrap();
    c.call::<PanePlace>(Call::PaneFocus(FocusParams { target: pane(&new.pane), side: None })).unwrap();
    assert_eq!(event(), EventKind::LayoutChanged);
    assert!(e.wait_for("x", "/").starts_with('/'));
    c.call::<Empty>(Call::TabClose(TabParams { tab: new.tab })).unwrap();
    let kinds: Vec<_> = std::iter::repeat_with(event).take_while(|k| *k != EventKind::SessionClosed).collect();
    assert_eq!(kinds.iter().filter(|k| matches!(k, EventKind::PaneClosed { .. })).count(), 2);
}

#[test]
fn a_workspace_follows_the_session() {
    let e = Env::new("workspace");
    let id = e.script("api", "cat");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut w = Workspace::open(&e.socket(), "api", move || {
        let _ = tx.send(());
    })
    .unwrap();
    let wait = |w: &mut Workspace, done: &dyn Fn(&Workspace) -> bool| {
        while !done(w) {
            rx.recv_timeout(LONG).expect("the workspace changes");
            assert_eq!(w.pump(), [""; 0]);
        }
    };
    let first = w.pane().to_owned();
    let new = SplitParams { target: pane(&first), side: Side::Right, program: sh("cat"), focus: true };
    w.change(Call::PaneSplit(new.clone()));
    wait(&mut w, &|w| w.pane() != first);
    // Focus moves here before the server hears of it.
    w.focus(&first);
    assert_eq!(w.pane(), first);
    until("the server to agree", || get(&mut e.client(), &id).tabs[0].active_pane == first);
    e.ok(&["tab", "-p", &first, "--focus", "--", "cat"]);
    wait(&mut w, &|w| w.session.tabs.len() == 2 && w.tab().id == w.session.tabs[1].id);
    // A refusal is reported, and the workspace goes on.
    w.change(Call::PaneSplit(SplitParams { target: pane("p_nothere"), ..new }));
    until("the refusal", || w.pump().iter().any(|r| r.contains("p_nothere")));
    e.ok(&["kill", "api"]);
    until("the end", || {
        w.pump();
        w.status() == Status::Closed
    });
    e.script("b", "cat");
    let mut w = Workspace::open(&e.socket(), "b", || {}).unwrap();
    e.ok(&["server", "stop", "--force"]);
    until("the loss", || {
        w.pump();
        w.status() != Status::Live
    });
}

#[test]
fn a_command_in_a_shell_leaves_the_shell() {
    let e = Env::new("in-shell");
    e.ok(&["new", "a"]);
    let id = e.ok(&["tab", "-s", "a", "--in-shell", "--", "printf", "<%s>", "it's $HOME"]);
    let id = id.trim();
    until("the command to run", || e.ok(&["capture", "-p", id]).contains("<it's $HOME>"));
    // The shell is there and takes a command.
    e.ok(&["send", "-p", id, "echo $((40 + 2))"]);
    e.ok(&["send-key", "-p", id, "enter"]);
    until("the shell to answer", || e.ok(&["capture", "-p", id]).lines().any(|l| l.trim() == "42"));
    e.ok(&["send", "-p", id, "exit"]);
    e.ok(&["send-key", "-p", id, "enter"]);
    until("the pane to close", || list(&e)[0].tabs.len() == 1);
}

#[test]
fn a_broken_connection_for_changes_is_a_loss() {
    use std::{
        io,
        net::Shutdown,
        os::unix::net::{UnixListener, UnixStream},
        sync::mpsc,
        thread,
        time::Instant,
    };
    let e = Env::new("ws-broken");
    e.ok(&["new", "x", "--", "/bin/cat"]);
    // Passes connections on, and hands out their client sides so that one can be broken.
    let (between, server) = (e.dir.join("between"), e.socket());
    let listener = UnixListener::bind(&between).unwrap();
    let (tx, connections) = mpsc::channel();
    thread::spawn(move || {
        for client in listener.incoming() {
            let (client, server) = (client.unwrap(), UnixStream::connect(&server).unwrap());
            tx.send(client.try_clone().unwrap()).unwrap();
            for (mut from, mut to) in [(client.try_clone().unwrap(), server.try_clone().unwrap()), (server, client)] {
                thread::spawn(move || {
                    let _ = io::copy(&mut from, &mut to);
                    let _ = to.shutdown(Shutdown::Both);
                });
            }
        }
    });
    let mut w = Workspace::open(&between, "x", || {}).unwrap();
    let _events = connections.recv().unwrap();
    connections.recv().unwrap().shutdown(Shutdown::Both).unwrap();
    let pane = w.pane().to_owned();
    w.change(Call::PaneFocus(FocusParams { target: self::pane(&pane), side: None }));
    let start = Instant::now();
    while w.status() != Status::Lost {
        assert!(start.elapsed() < Duration::from_secs(10));
        w.pump();
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn panes_trade_places_and_change_size() {
    let e = Env::new("swap");
    let id = e.script("api", "exec cat");
    let other = e.script("other", "exec cat");
    let mut c = e.client();
    let a = get(&mut c, &id).tabs[0].active_pane.clone();
    let b = split(&mut c, &a, Side::Right, "exec cat").pane;
    let x = get(&mut c, &other).tabs[0].active_pane.clone();
    let order = |c: &mut Client| match get(c, &id).tabs[0].layout.clone() {
        LayoutInfo::Split { children, weights, .. } => (children, weights),
        l => panic!("{l:?}"),
    };
    let leaf = |p: &str| LayoutInfo::Pane { pane: p.into() };
    let bad = |args: &[&str]| assert_eq!(e.cmd(args).output().unwrap().status.code(), Some(1), "{args:?}");
    e.ok(&["swap", "right", "-p", &a]);
    assert_eq!(order(&mut c).0, [leaf(&b), leaf(&a)]);
    assert_eq!(get(&mut c, &id).tabs[0].active_pane, a);
    e.ok(&["resize", "right", "20", "-p", &b]);
    assert_eq!(order(&mut c).1, [7, 3]);
    e.ok(&["resize", "left", "-20", "-p", &a]);
    assert_eq!(order(&mut c).1, [9, 1]);
    bad(&["swap", "up", "-p", &a]);
    bad(&["resize", "up", "-p", &a]);
    let direction = |c: &mut Client| match get(c, &id).tabs[0].layout.clone() {
        LayoutInfo::Split { direction, .. } => direction,
        l => panic!("{l:?}"),
    };
    e.ok(&["turn", "-p", &a]);
    assert_eq!((direction(&mut c), order(&mut c)), (Direction::Column, (vec![leaf(&b), leaf(&a)], vec![9, 1])));
    e.ok(&["turn", "-p", &a]);
    assert_eq!(direction(&mut c), Direction::Row);
    bad(&["turn", "-p", &x]);
    // Between sessions, the one that comes has the focus of the one that went.
    e.ok(&["swap", "--with", &x, "-p", &a]);
    assert_eq!(order(&mut c).0, [leaf(&b), leaf(&x)]);
    assert_eq!(get(&mut c, &id).tabs[0].active_pane, x);
    assert_eq!(get(&mut c, &other).tabs[0].active_pane, a);
    assert!(e.ok(&["completions", "zsh"]).starts_with("#compdef ottertty"));
}

#[test]
fn output_that_is_too_long_is_not_cut_silently() {
    let e = Env::new("cut");
    let id = e.script("api", "exec cat");
    let run = |n: &str| e.cmd(&["run", "--wait", "-s", &id, "--", "/usr/bin/seq", "100000", n]).output().unwrap();
    let o = run("102000");
    assert!(o.status.success() && o.stderr.is_empty() && o.stdout.starts_with(b"100000\n"));
    let o = run("300000");
    assert!(o.status.success() && o.stdout.ends_with(b"300000\n") && !o.stdout.starts_with(b"100000\n"));
    assert!(String::from_utf8_lossy(&o.stderr).contains("only its end"));
}

#[test]
fn text_is_found_in_all_panes() {
    let e = Env::new("search");
    let id = e.script("one", "echo An Error: a; seq 1000; echo error: b; exec cat");
    e.script("two", "echo nothing; exec cat");
    e.script("three", "echo ERROR: c; exec cat");
    e.wait_for("one", "error: b");
    e.wait_for("three", "ERROR: c");
    let out: serde_json::Value = serde_json::from_str(&e.ok(&["--json", "search", "error:"])).unwrap();
    let panes = out["panes"].as_array().unwrap();
    let names: Vec<_> = panes.iter().map(|p| p["session_name"].as_str().unwrap()).collect();
    assert_eq!(names, ["three", "one"]);
    assert_eq!((&panes[1]["session"], &panes[1]["total"]), (&id.into(), &2.into()));
    assert_eq!(panes[1]["lines"], serde_json::json!(["error: b", "An Error: a"]));
    let text = e.ok(&["search", "-n", "1", "error:"]);
    assert!(text.contains("error: b") && !text.contains("An Error"), "{text}");
    assert_eq!(e.ok(&["search", "not there"]), "");
    e.fails(1, &["search", ""]);
}

#[test]
fn a_floating_pane_comes_and_goes_with_its_program() {
    let e = Env::new("float");
    let id = e.script("api", "exec cat");
    let mut c = e.client();
    let first = get(&mut c, &id).tabs[0].active_pane.clone();
    let new = |args: &[&str]| e.ok(args).trim().to_owned();
    let tab = |c: &mut Client| get(c, &id).tabs[0].clone();
    let before = tab(&mut c).layout;

    let cat = new(&["float", "-p", &first, "--", "cat"]);
    let t = tab(&mut c);
    assert_eq!((&t.active_pane, &t.floating.as_ref().unwrap().over, &t.layout), (&cat, &first, &before));
    assert!(e.ok(&["ls"]).lines().any(|l| l.contains(&cat) && l.contains("floating")));
    // The same command again hides it, and once more shows it, still running.
    let pid = |c: &mut Client| {
        c.call::<ProcessInfo>(Call::PaneProcess(PaneParams { target: pane(&cat) })).unwrap().pid.unwrap()
    };
    let running = pid(&mut c);
    assert_eq!(new(&["float", "-p", &first, "--", "cat"]), cat);
    let t = tab(&mut c);
    assert_eq!((&t.active_pane, &t.floating, &t.floats), (&first, &None, &vec![cat.clone()]));
    assert_eq!(new(&["float", "-p", &first]), cat);
    assert_eq!((tab(&mut c).active_pane, pid(&mut c)), (cat.clone(), running));

    // Another command gets another pane, which takes the place of the first.
    let tail = new(&["float", "-p", &first, "--", "tail", "-f", "/dev/null"]);
    let t = tab(&mut c);
    assert_eq!((&t.active_pane, &t.floats), (&tail, &vec![cat.clone(), tail.clone()]));
    let spot = Spot { x: 9000, y: 0, width: 5000, height: 5000 };
    c.call::<Empty>(Call::PanePlaceFloating(PlaceFloatingParams { target: pane(&tail), spot })).unwrap();
    assert_eq!(tab(&mut c).floating.unwrap().spot, Spot { x: 5000, ..spot });
    e.ok(&["focus", "-p", &first]);
    assert_eq!((tab(&mut c).active_pane, tab(&mut c).floating), (first.clone(), None));
    e.ok(&["float", "--hide", "-p", &first]);
    assert_eq!(tab(&mut c).floating, None);

    // It has no place in the layout until it is moved there.
    for refused in [&["zoom", "-p", &tail][..], &["swap", "-p", &tail, "--with", &first]] {
        let o = e.output(refused);
        assert!(!o.status.success(), "{refused:?}");
    }
    e.ok(&["move", "-p", &tail, "--right-of", &cat]);
    let t = tab(&mut c);
    assert_eq!(t.panes.iter().map(|p| &p.id).collect::<Vec<_>>(), [&first, &tail, &cat]);
    assert_eq!(t.floats, std::slice::from_ref(&cat));
    // A program that nobody sees doesn't end with the last pane that is seen.
    e.ok(&["close", "-p", &first]);
    e.ok(&["close", "-p", &tail]);
    assert_eq!((tab(&mut c).layout, pid(&mut c)), (LayoutInfo::Pane { pane: cat.clone() }, running));
    e.ok(&["close", "-p", &cat]);
    assert!(list(&e).is_empty());
}
