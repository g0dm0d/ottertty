//! Following agents from scripts, on a real server.
mod common;

use common::*;
use std::{
    process::Stdio,
    time::{Duration, Instant},
};

fn code(e: &Env, args: &[&str]) -> (i32, String, String) {
    let o = e.output(args);
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (o.status.code().unwrap(), text(&o.stdout), text(&o.stderr))
}

#[test]
fn agents_lists_every_pane_with_a_status() {
    let e = Env::new("ag-list");
    e.ok(&["new", "api"]);
    e.ok(&["new", "web"]);
    assert_eq!(e.ok(&["agents"]), "");
    assert_eq!(e.ok(&["--json", "agents"]).trim(), r#"{"agents":[]}"#);
    e.ok(&["report", "working", "-s", "web", "--app", "claude-code", "-m", "Reading"]);
    let blocked = ["report", "blocked", "-s", "api", "--app", "Codex", "--kind", "permission", "-m", "rm x"];
    e.ok(&blocked);
    let out = e.ok(&["agents"]);
    let lines: Vec<_> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(lines[0].starts_with("p_") && lines[1].starts_with("p_"), "{out}");
    for word in ["api", "blocked", "Codex", "rm x"] {
        assert!(lines[0].contains(word), "{out}");
    }
    for word in ["web", "working", "claude-code", "Reading"] {
        assert!(lines[1].contains(word), "{out}");
    }
    assert_eq!(lines[0].find("Codex"), lines[1].find("claude-code"), "aligned: {out}");
    let json: serde_json::Value = serde_json::from_str(&e.ok(&["--json", "agents"])).unwrap();
    let first = &json["agents"][0];
    assert_eq!((first["session_name"].as_str(), first["status"]["state"].as_str()), (Some("api"), Some("blocked")));
    assert!(first["pane"].is_string() && first["session"].is_string() && first["directory"].is_string());
}

#[test]
fn wait_ends_at_once_or_when_the_state_comes() {
    let e = Env::new("ag-wait");
    e.ok(&["new", "a"]);
    e.ok(&["report", "done", "-s", "a", "-m", "old"]);
    let (status, out, _) = code(&e, &["wait", "-s", "a", "--timeout", "10"]);
    assert_eq!((status, out.contains("done") && out.contains("old")), (0, true), "{out}");

    // With --next the old one doesn't count, and neither does "working".
    let start = Instant::now();
    let waiting =
        e.cmd(&["--json", "wait", "-s", "a", "--next", "--timeout", "20"]).stdout(Stdio::piped()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    e.ok(&["report", "working", "-s", "a"]);
    std::thread::sleep(Duration::from_millis(300));
    e.ok(&["report", "blocked", "-s", "a", "-m", "new"]);
    let o = waiting.wait_with_output().unwrap();
    assert!(o.status.success());
    let json: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((json["state"].as_str(), json["message"].as_str()), (Some("blocked"), Some("new")));
    assert!((Duration::from_millis(800)..Duration::from_secs(10)).contains(&start.elapsed()));

    let (status, _, _) = code(&e, &["wait", "-s", "a", "--for", "working,blocked"]);
    assert_eq!(status, 0);

    // The same words again are a new answer.
    e.ok(&["report", "done", "-s", "a", "-m", "ok"]);
    let waiting = e.cmd(&["wait", "-s", "a", "--next", "--timeout", "10"]).stdout(Stdio::piped()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    e.ok(&["report", "working", "-s", "a"]);
    e.ok(&["report", "done", "-s", "a", "-m", "ok"]);
    let o = waiting.wait_with_output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("done ok"));
}

#[test]
fn wait_gives_up() {
    let e = Env::new("ag-late");
    e.ok(&["new", "a"]);
    e.ok(&["new", "noisy"]);
    // Events of others must not move the end.
    let bin = env!("CARGO_BIN_EXE_ottertty");
    let noise = format!("for i in 1 2 3 4 5 6 7 8 9; do {bin} report working -m $i; sleep 0.2; done");
    e.ok(&["send", "-s", "noisy", &noise]);
    e.ok(&["send-key", "-s", "noisy", "enter"]);
    let start = Instant::now();
    let (status, out, err) = code(&e, &["wait", "-s", "a", "--timeout", "0.7"]);
    assert_eq!((status, out.as_str()), (124, ""));
    assert!(err.contains("timed out"), "{err}");
    assert!((Duration::from_millis(650)..Duration::from_secs(3)).contains(&start.elapsed()), "{:?}", start.elapsed());

    let waiting = e.cmd(&["wait", "-s", "a"]).stderr(Stdio::piped()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    e.ok(&["kill", "a"]);
    let o = waiting.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(code(&e, &["wait", "-s", "gone"]).0, 3);
    assert_eq!(code(&e, &["wait", "-s", "noisy", "--for", "happy"]).0, 2);
    for wrong in ["--timeout=-1", "--timeout=nan", "--timeout=soon"] {
        assert_eq!(code(&e, &["wait", "-s", "noisy", wrong]).0, 2, "{wrong}");
    }
    assert_eq!(code(&e, &["wait", "-s", "noisy", "--for", "working", "--timeout", "1e18"]).0, 0);
}
