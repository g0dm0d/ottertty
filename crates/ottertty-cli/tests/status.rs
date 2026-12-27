//! What programs say about themselves, on a real server.
mod common;

use common::*;
use ottertty_client::inbox::{Inbox, Note, merge, next as next_entry};
use ottertty_proto::api::*;
use std::time::Duration;

fn status(e: &Env, session: &str) -> Option<StatusInfo> {
    let get = Call::SessionGet(SessionParams { session: session.into() });
    e.client().call::<SessionInfo>(get).unwrap().panes().next().unwrap().status.clone()
}

fn state(e: &Env, session: &str) -> Option<State> {
    status(e, session).map(|s| s.state)
}

fn wait_state(e: &Env, session: &str, want: Option<State>) {
    until(&format!("{want:?} in {session}"), || state(e, session) == want);
}

fn report(e: &Env, session: &str, state: State, message: &str) {
    let params =
        ReportParams { target: on(session), state: Some(state), message: message.into(), ..Default::default() };
    e.client().call::<Empty>(Call::PaneReport(params)).unwrap();
}

fn seen(e: &Env, session: &str) {
    e.client().call::<Empty>(Call::PaneSeen(PaneParams { target: on(session) })).unwrap();
}

#[test]
fn a_program_reports_through_its_terminal() {
    let e = Env::new("st-osc");
    e.script(
        "a",
        r"printf '\033]7501;state=working:app=deploy:progress=40\033\\'; read x
          printf '\033]7501;state=blocked:kind=question:id=eu:msg=Q29udGludWU/\033\\'; read x
          printf '\033]7501;state=done\033\\\033]7501;state=clear:id=eu\033\\'; read x
          printf '\033]7501;state=working\033\\\033]133;A\033\\'; sleep 100",
    );
    wait_state(&e, "a", Some(State::Working));
    let s = status(&e, "a").unwrap();
    assert_eq!((s.app.as_str(), s.progress), ("deploy", Some(40)));
    assert!(e.ok(&["ls"]).contains("working 40%"));
    e.ok(&["send-key", "-s", "a", "enter"]);
    wait_state(&e, "a", Some(State::Blocked));
    let s = status(&e, "a").unwrap();
    assert_eq!(
        (s.kind, s.id.as_str(), s.app.as_str(), s.message.as_str()),
        (Some(BlockedKind::Question), "eu", "deploy", "Continue?")
    );
    e.ok(&["send-key", "-s", "a", "enter"]);
    wait_state(&e, "a", Some(State::Done));
    seen(&e, "a");
    assert_eq!(state(&e, "a"), None);
    e.ok(&["send-key", "-s", "a", "enter"]);
    // The prompt ends "working".
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(state(&e, "a"), None);
}

/// Else there would be no agent to send a selection to after one has finished.
#[test]
fn an_agent_that_waits_stays_after_its_result_was_seen() {
    let e = Env::new("st-seen");
    std::fs::write(
        e.dir.join("agent"),
        r"for s in done error; do printf '\033]7501;state='$s':app=claude-code:msg=ZW5k\033\\'; read x; done",
    )
    .unwrap();
    e.ok(&["new", "a", "-c", e.dir.to_str().unwrap(), "--", "/bin/sh", "-i"]);
    e.ok(&["send", "-s", "a", "sh ./agent\n"]);
    for end in [State::Done, State::Error] {
        wait_state(&e, "a", Some(end));
        seen(&e, "a");
        wait_state(&e, "a", Some(State::Idle));
        let s = status(&e, "a").unwrap();
        assert_eq!((s.app.as_str(), s.message.as_str()), ("claude-code", ""));
        e.ok(&["send-key", "-s", "a", "enter"]);
    }
    // It has ended.
    wait_state(&e, "a", None);
}

#[test]
fn a_command_reports_for_its_pane() {
    let e = Env::new("st-cli");
    let bin = env!("CARGO_BIN_EXE_ottertty");
    // The server passes its own path on, so scripts need no PATH.
    e.script(
        "a",
        &format!(
            r#"[ "$OTTERTTY_BIN" -ef {bin} ] && "$OTTERTTY_BIN" report working -m 'Half way' --progress 50; read x"#
        ),
    );
    wait_state(&e, "a", Some(State::Working));
    let s = status(&e, "a").unwrap();
    assert_eq!((s.message.as_str(), s.progress), ("Half way", Some(50)));
    e.ok(&["report", "error", "-s", "a", "--id", "tests", "-m", "3 failed"]);
    assert_eq!(state(&e, "a"), Some(State::Error));
    e.ok(&["report", "clear", "-s", "a"]);
    assert_eq!(state(&e, "a"), None);
    assert!(e.fails(1, &["report", "done", "-s", "a", "-m", "two\nlines"]).contains("control"));
    assert!(e.fails(1, &["report", "done", "-s", "a", "--id", "a//b"]).contains("ID"));
    e.fails(2, &["report", "working", "-s", "a", "--progress", "101"]);
}

/// An interactive shell gives each command its own process group, as in real use.
#[test]
fn a_crashed_agent_does_not_stay_at_work() {
    let e = Env::new("st-crash");
    e.ok(&["new", "a", "--", "/bin/sh", "-i"]);
    e.ok(&["send", "-s", "a", "sleep 100\n"]);
    until("sleep", || e.ok(&["ls"]).contains("sleep"));
    report(&e, "a", State::Working, "");
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(state(&e, "a"), Some(State::Working));
    e.ok(&["send-key", "-s", "a", "ctrl+c"]);
    wait_state(&e, "a", None);
    // The same, but it was done, which stays.
    e.ok(&["send", "-s", "a", "sleep 100\n"]);
    until("sleep", || e.ok(&["ls"]).contains("sleep"));
    report(&e, "a", State::Done, "Finished");
    e.ok(&["send-key", "-s", "a", "ctrl+c"]);
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(state(&e, "a"), Some(State::Done));
    // A report typed at the prompt outlives the command that sent it.
    e.ok(&[
        "send",
        "-s",
        "a",
        "\"$OTTERTTY_BIN\" report working --id x; \"$OTTERTTY_BIN\" report clear --id nothing\n",
    ]);
    seen(&e, "a");
    wait_state(&e, "a", Some(State::Working));
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(state(&e, "a"), Some(State::Working));
}

#[test]
fn status_events_are_few_and_the_last_one_is_right() {
    let e = Env::new("st-events");
    e.script("a", r"read x; i=0; while [ $i -lt 3000 ]; do i=$((i+1)); printf '\033]7501;state=working:progress='$((i%100))'\033\\'; done
        printf '\033]7501;state=done:msg=ZW5k\033\\'; sleep 100");
    let mut c = e.client();
    c.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams::default())).unwrap();
    e.ok(&["send-key", "-s", "a", "enter"]);
    let mut events = 0;
    loop {
        if let EventKind::PaneStatusChanged { status, .. } = c.event().unwrap().kind {
            events += 1;
            if status.is_some_and(|s| s.state == State::Done && s.message == "end") {
                break;
            }
        }
    }
    assert!(events < 200, "{events} events");
}

/// omp does this around every message it draws.
#[test]
fn a_program_that_marks_prompts_keeps_its_status() {
    let e = Env::new("st-marks");
    std::fs::write(e.dir.join("agent"), r"printf '\033]7501;state=working\033\\\033]133;A\033\\'; read x").unwrap();
    e.ok(&["new", "a", "-c", e.dir.to_str().unwrap(), "--", "/bin/sh", "-i"]);
    e.ok(&["send", "-s", "a", "sh ./agent\n"]);
    wait_state(&e, "a", Some(State::Working));
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(state(&e, "a"), Some(State::Working));
    e.ok(&["send-key", "-s", "a", "enter"]);
    wait_state(&e, "a", None);
}

/// Runs the installed hook's command the way an agent does.
#[test]
fn the_installed_hook_tells_an_agent_where_it_runs() {
    let e = Env::new("st-hooks");
    std::fs::create_dir(e.dir.join(".claude")).unwrap();
    let dry = e.ok(&["skill", "setup", "--dry-run"]);
    assert!(dry.contains("would create") && !dry.contains("Codex") && !e.dir.join(".claude/settings.json").exists());
    let done = e.ok(&["skill", "setup", "--agent", "claude", "--agent", "codex"]);
    assert!(done.contains("/hooks"), "{done}");
    std::fs::create_dir(e.dir.join(".codex")).unwrap_or_default();
    let status = e.ok(&["skill", "status"]);
    assert_eq!((status.matches(" installed").count(), status.matches("not found").count()), (2, 1), "{status}");

    let settings = std::fs::read(e.dir.join(".claude/settings.json")).unwrap();
    let settings: serde_json::Value = serde_json::from_slice(&settings).unwrap();
    let hook = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"].as_str().unwrap();
    let var = format!("HOOK={hook}");
    e.ok(&["new", "a", "--env", &var, "--keep-open", "--", "/bin/sh", "-c", "echo {} | eval \"$HOOK\"; echo END"]);
    let hello = e.wait_for("a", "END").replace('\n', "");
    assert!(hello.contains("skill show") && hello.contains("run --wait") && hello.contains("in pane p_"), "{hello}");

    // Outside ottertty, or when it's gone, it says nothing and doesn't fail.
    for vars in [vec![], vec![("OTTERTTY_BIN", "/nowhere"), ("OTTERTTY_PANE", "p_x")]] {
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", hook]).stdin(std::process::Stdio::null()).env_remove("OTTERTTY_BIN");
        let o = c.envs(vars).output().unwrap();
        assert!(o.status.success() && o.stdout.is_empty() && o.stderr.is_empty(), "{o:?}");
    }
    e.ok(&["skill", "remove", "--agent", "claude", "--agent", "codex"]);
    assert_eq!(e.ok(&["skill", "status"]).matches("not installed").count(), 2);

    // All at once, although two of them share the skill's file.
    std::fs::create_dir(e.dir.join(".omp")).unwrap();
    e.ok(&["skill", "setup"]);
    assert_eq!(e.ok(&["skill", "status"]).matches(" installed").count(), 3);
    e.ok(&["skill", "remove"]);
    assert_eq!(e.ok(&["skill", "status"]).matches("not installed").count(), 3);
}

#[test]
fn the_inbox_covers_all_sessions() {
    let e = Env::new("st-inbox");
    for s in ["a", "b", "c"] {
        e.script(s, "cat");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut inbox = Inbox::open(&e.socket(), move || {
        let _ = tx.send(());
    })
    .unwrap();
    let mut notes = vec![];
    let mut wait = |inbox: &mut Inbox, want: &[&str]| {
        while inbox.entries.iter().map(|e| e.session_name.as_str()).collect::<Vec<_>>() != want {
            rx.recv_timeout(LONG).expect("the inbox changes");
            notes.extend(inbox.pump(None));
        }
    };
    // The list as it is comes first.
    rx.recv_timeout(LONG).unwrap();
    assert_eq!(inbox.pump(None), []);
    report(&e, "a", State::Working, "");
    report(&e, "c", State::Error, "exit code 1");
    report(&e, "b", State::Blocked, "Which one?");
    wait(&mut inbox, &["b", "c", "a"]);
    let pane = |i: &Inbox, at: usize| i.entries[at].pane.clone();
    // From the first that waits to the second and back; what only works is left out.
    let (b, c, a) = (pane(&inbox, 0), pane(&inbox, 1), pane(&inbox, 2));
    let next = |i: &Inbox, from: &str| next_entry(&merge([i]), Some(from)).map(|e| e.pane.clone());
    assert_eq!([next(&inbox, &a), next(&inbox, &b), next(&inbox, &c)], [Some(b.clone()), Some(c), Some(b)]);
    e.ok(&["kill", "b"]);
    seen(&e, "c");
    wait(&mut inbox, &["a"]);
    assert_eq!(next(&inbox, &a), None);
    let show = |n: &Note| match n {
        Note::Show(e) => format!("{} {}", e.session_name, e.text()),
        Note::Drop(_) => "drop".into(),
    };
    let mut notes: Vec<_> = notes.iter().map(show).collect();
    notes.sort();
    assert_eq!(notes, ["b needs you: Which one?", "c failed: exit code 1", "drop", "drop"]);
}
