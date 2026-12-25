//! Opening again what was closed.
mod common;
use common::*;
use ottertty_proto::api::*;

fn sessions(e: &Env) -> Vec<SessionInfo> {
    e.client().call::<SessionList>(Call::SessionList(Empty {})).unwrap().sessions
}

fn closed(e: &Env) -> Vec<ClosedInfo> {
    e.client().call::<ClosedInfos>(Call::ClosedList(Empty {})).unwrap().closed
}

fn type_line(e: &Env, session: &str, line: &str) {
    e.ok(&["send", "-s", session, line]);
    e.ok(&["send-key", "-s", session, "enter"]);
}

/// The layout without the IDs of the panes.
fn sizes(l: &LayoutInfo) -> String {
    match l {
        LayoutInfo::Pane { .. } => "pane".into(),
        LayoutInfo::Split { direction, children, weights } => {
            format!("{direction:?}{weights:?}{:?}", children.iter().map(sizes).collect::<Vec<_>>())
        }
    }
}

#[test]
fn a_pane_comes_back_with_its_history_and_place() {
    let e = Env::new("re-pane");
    e.ok(&["new", "x"]);
    e.ok(&["split", "-s", "x", "right"]);
    e.ok(&["split", "-s", "x", "down", "--focus"]);
    e.ok(&["resize", "-s", "x", "right", "15"]);
    std::fs::create_dir(e.dir.join("sub")).unwrap();
    type_line(&e, "x", "cd sub; echo $((6*7))");
    e.wait_for("x", "42");
    let before = sessions(&e)[0].tabs[0].clone();

    e.ok(&["close", "-s", "x"]);
    // At once, so the history may still be on its way.
    e.ok(&["reopen"]);
    let after = sessions(&e)[0].tabs[0].clone();
    assert_eq!(sizes(&after.layout), sizes(&before.layout));
    assert!(after.id == before.id && after.active_pane != before.active_pane);
    let text = e.wait_for("x", "restored, 2");
    assert!(text.contains("42"), "{text}");
    type_line(&e, "x", "echo ${PWD##*/} $((5*5))");
    e.wait_for("x", "sub 25");
    // The thread of the old pane has ended by now, and took nothing with it.
    assert_eq!(sessions(&e)[0].tabs[0].panes.len(), 3);
    assert!(e.fails(3, &["reopen"]).contains("nothing was closed"));
}

#[test]
fn tabs_and_sessions_come_back_in_turn() {
    let e = Env::new("re-turn");
    e.ok(&["new", "keep"]);
    e.ok(&["new", "x"]);
    e.ok(&["tab", "-s", "x", "--label", "two", "--focus"]);
    e.ok(&["split", "-s", "x", "right"]);
    type_line(&e, "x", "echo $((6*7))");
    e.wait_for("x", "42");
    let before = sessions(&e)[1].clone();
    e.ok(&["close", "--tab", "-s", "x"]);
    e.ok(&["kill", "x"]);
    let list = closed(&e);
    assert_eq!(
        list.iter().map(|c| (c.kind, c.panes)).collect::<Vec<_>>(),
        [(ClosedKind::Session, 1), (ClosedKind::Tab, 2)]
    );
    assert_eq!((list[0].session_label.as_deref(), list[1].tab_label.as_deref()), (Some("x"), Some("two")));
    assert!(e.ok(&["reopen", "--list"]).lines().nth(1).unwrap().contains("tab, 2 panes"));

    // Even after the session is gone, a tab of it can come first.
    e.ok(&["reopen", &list[1].id]);
    e.ok(&["reopen"]);
    let after = sessions(&e)[1].clone();
    assert_eq!((&after.id, &after.label), (&before.id, &before.label));
    let tabs = |s: &SessionInfo| s.tabs.iter().map(|t| (t.id.clone(), sizes(&t.layout))).collect::<Vec<_>>();
    assert_eq!(tabs(&after), tabs(&before));
    let two = after.tabs[1].active_pane.clone();
    until("the history", || e.ok(&["capture", "-p", &two]).contains("42"));
    e.fails(3, &["reopen", "77"]);
}

#[test]
fn only_what_somebody_may_miss_is_kept() {
    let e = Env::new("re-only");
    e.ok(&["new", "x"]);
    e.ok(&["run", "--wait", "-s", "x", "--", "true"]);
    e.ok(&["split", "-s", "x", "right", "--", "/bin/sh", "-c", "exit 0"]);
    until("the end of the command", || sessions(&e)[0].tabs[0].panes.len() == 1);
    assert_eq!(closed(&e), []);

    // A shell left by mistake counts, and so does the last one of all.
    type_line(&e, "x", "echo $((6*7))");
    e.wait_for("x", "42");
    let pane = sessions(&e)[0].tabs[0].active_pane.clone();
    e.ok(&["send-key", "-s", "x", "ctrl+d"]);
    until("the end of the shell", || sessions(&e).is_empty());
    until("no history on the disk", || !e.dir.join("s.state/history").join(&pane).exists());
    e.ok(&["reopen"]);
    e.wait_for("x", "42");

    // A command is not started again without a question.
    e.ok(&["split", "-s", "x", "right", "--focus", "--", "/bin/sh", "-c", "echo ran >> ran; exec cat"]);
    until("the command", || e.dir.join("ran").exists());
    e.ok(&["close", "-s", "x"]);
    e.ok(&["reopen"]);
    e.wait_for("x", "Was running");
    assert_eq!(std::fs::read_to_string(e.dir.join("ran")).unwrap(), "ran\n");
    e.ok(&["send-key", "-s", "x", "enter"]);
    until("the command again", || std::fs::read_to_string(e.dir.join("ran")).unwrap() == "ran\nran\n");
}
