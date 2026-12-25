//! What comes back after the server is gone.
mod common;
use common::*;
use ottertty_proto::api::*;
use std::{fs, path::PathBuf, process::Command};

/// Starts the server if needed.
fn list(e: &Env) -> Vec<SessionInfo> {
    e.ok(&["ls"]);
    e.client().call::<SessionList>(Call::SessionList(Empty {})).unwrap().sessions
}

/// Everything about a session that a restart must not change.
fn shape(s: &SessionInfo) -> String {
    let tabs: Vec<_> = s.tabs.iter().map(|t| (&t.id, &t.label, &t.active_pane, t.zoomed, &t.layout)).collect();
    let panes: Vec<_> = s.tabs.iter().flat_map(|t| &t.panes).map(|p| (&p.id, &p.directory, p.cols, p.rows)).collect();
    format!("{:?} {:?} {:?} {tabs:?} {panes:?}", s.id, s.label, s.current_tab)
}

fn history(e: &Env) -> PathBuf {
    e.dir.join("s.state/history")
}

fn stop(e: &Env) {
    e.ok(&["server", "stop", "--force"]);
}

#[test]
fn everything_is_where_it_was() {
    let e = Env::new("back");
    e.ok(&["new", "api"]);
    e.ok(&["split", "-s", "api", "right"]);
    e.ok(&["tab", "-s", "api"]);
    fs::create_dir(e.dir.join("sub")).unwrap();
    e.ok(&["send", "-s", "api", "cd sub; printf '\\033[31mred\\033[0m %s\\n' $((6*7)); seq 1 300"]);
    e.ok(&["send-key", "-s", "api", "enter"]);
    e.wait_for("api", "\n300");
    let before = shape(&list(&e)[0]);
    assert!(before.contains("/sub"), "{before}");

    stop(&e);
    assert_eq!(shape(&list(&e)[0]), before);
    let text = e.wait_for("api", "restored, 2");
    assert!(text.contains("red 42") && text.contains("\n300\n"), "{text}");
    // Below all that there is a working shell in the same place.
    e.ok(&["send", "-s", "api", "echo $((5*5)) ${PWD##*/}"]);
    e.ok(&["send-key", "-s", "api", "enter"]);
    e.wait_for("api", "25 sub");
}

#[test]
fn a_killed_server_loses_little() {
    let e = Env::new("killed");
    e.ok(&["new", "x"]);
    e.ok(&["send", "-s", "x", "echo $((6*7))"]);
    e.ok(&["send-key", "-s", "x", "enter"]);
    e.wait_for("x", "42");
    let pane = list(&e)[0].tabs[0].active_pane.clone();
    until("the history", || fs::read_to_string(history(&e).join(&pane)).is_ok_and(|t| t.contains("42")));
    until("the state", || fs::read_to_string(e.dir.join("s.state/state.json")).is_ok_and(|t| t.contains(&pane)));
    let status: ServerStatus = e.client().call(Call::ServerStatus(Empty {})).unwrap();
    assert!(Command::new("kill").args(["-9", &status.pid.to_string()]).status().unwrap().success());
    until("its end", || !alive(status.pid));
    assert_eq!(list(&e)[0].tabs[0].active_pane, pane);
    e.wait_for("x", "42");
}

#[test]
fn closed_panes_stay_closed() {
    let e = Env::new("closed");
    e.ok(&["new", "stays"]);
    e.ok(&["new", "goes"]);
    e.ok(&["send", "-s", "goes", "echo secret"]);
    e.ok(&["send-key", "-s", "goes", "enter"]);
    e.wait_for("goes", "secret");
    e.ok(&["kill", "goes"]);
    stop(&e);
    let sessions = list(&e);
    assert_eq!(sessions.len(), 1);
    let pane = sessions[0].tabs[0].active_pane.clone();
    let files: Vec<_> = fs::read_dir(history(&e)).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert!(files.iter().all(|f| *f == *pane), "{files:?}");
}

/// At a reboot the programs may end a moment before the server does.
#[test]
fn panes_that_ended_with_the_server_come_back() {
    let e = Env::new("moment");
    e.ok(&["new", "x"]);
    e.ok(&["new", "y"]);
    let before = list(&e);
    let status: ServerStatus = e.client().call(Call::ServerStatus(Empty {})).unwrap();
    for s in ["x", "y"] {
        let p: ProcessInfo = e.client().call(Call::PaneProcess(PaneParams { target: on(s) })).unwrap();
        Command::new("kill").args(["-9", &p.pid.unwrap().to_string()]).status().unwrap();
    }
    until("both to close", || list(&e).is_empty());
    Command::new("kill").arg(status.pid.to_string()).status().unwrap();
    until("its end", || !alive(status.pid));
    let after = list(&e);
    assert_eq!(after.iter().map(shape).collect::<Vec<_>>(), before.iter().map(shape).collect::<Vec<_>>());
}

#[test]
fn a_known_command_is_offered() {
    let e = Env::new("offer");
    e.ok(&["new", "yes", "--env", "WHO=me", "--", "/bin/sh", "-c", "echo I am $WHO $((6*7)); sleep 100"]);
    e.ok(&["new", "no", "--", "sleep", "100"]);
    e.wait_for("yes", "I am me 42");
    stop(&e);
    e.wait_for("yes", "Enter runs it again");
    e.wait_for("no", "Was running: sleep 100");
    e.ok(&["send-key", "-s", "yes", "enter"]);
    until("the second run", || e.ok(&["capture", "-s", "yes"]).matches("I am me 42").count() == 2);
    // Ctrl+C leads to the shell, not to the end of the pane.
    e.ok(&["send-key", "-s", "yes", "ctrl+c"]);
    e.ok(&["send-key", "-s", "no", "up"]);
    for s in ["yes", "no"] {
        until("a shell", || {
            e.ok(&["send", "-s", s, "echo shell $((3*3))"]);
            e.ok(&["send-key", "-s", s, "enter"]);
            std::thread::sleep(std::time::Duration::from_millis(200));
            e.ok(&["capture", "-s", s]).contains("shell 9")
        });
    }
}

#[test]
fn restart_from_inside_a_pane() {
    let e = Env::new("restart");
    e.ok(&["new", "x"]);
    e.ok(&["new", "busy", "--", "sleep", "100"]);
    until("sleep to start", || list(&e)[1].tabs[0].panes[0].command == "sleep");
    // Only this way ends programs.
    e.ok(&["server", "restart"]);
    assert_eq!(list(&e)[1].tabs[0].panes[0].command, "sleep");
    let pid = |e: &Env| e.client().call::<ServerStatus>(Call::ServerStatus(Empty {})).unwrap();
    let before = pid(&e);
    let bin = env!("CARGO_BIN_EXE_ottertty");
    e.ok(&["send", "-s", "x", &format!("{bin} server restart --end-programs")]);
    e.ok(&["send-key", "-s", "x", "enter"]);
    // The old server may end in the middle of an answer.
    until("the restored session", || {
        String::from_utf8_lossy(&e.output(&["capture", "-s", "x"]).stdout).contains("restored, 2")
    });
    assert_eq!(list(&e).len(), 2);
    assert!(pid(&e).uptime_seconds <= before.uptime_seconds + 5);
}

#[test]
fn a_missing_directory_is_no_obstacle() {
    let e = Env::new("nodir");
    let d = e.dir.join("gone");
    fs::create_dir(&d).unwrap();
    e.ok(&["new", "x", "-c", d.to_str().unwrap()]);
    stop(&e);
    fs::remove_dir(&d).unwrap();
    assert_eq!(list(&e)[0].tabs[0].panes[0].directory, e.dir.to_str().unwrap());
}

const ID: &str = "01a2a894-43c7-75d2-89ce-467a38e7a1d9";

/// A stand-in for an agent: says how to resume it, prints its arguments, and waits.
fn fake(e: &Env, name: &str, report: &str) {
    let bin = e.dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(e.dir.join(".profile"), format!("PATH={}:$PATH\n", bin.display())).unwrap();
    let sum = "if command -v sha256sum >/dev/null; then sha256sum; else shasum -a 256; fi";
    let script = format!(
        r#"#!/bin/sh
b() {{ printf %s "$1" | base64 | tr -d '\n'; }}
report() {{
    body="pid=$$:time=$(date +%s):$1"
    mac=$(printf '%s:%s' "$body" "$OSC7577_TOKEN" | {{ {sum}; }} | cut -c1-64)
    printf '\033]7577;%s:mac=%s\033\\' "$body" "$mac"
}}
{report}
echo "$(basename $0) got <$*> in ${{PWD##*/}}"
while :; do sleep 1; done
"#
    );
    fs::write(bin.join(name), script).unwrap();
    fs::set_permissions(bin.join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

fn type_line(e: &Env, session: &str, line: &str) {
    e.ok(&["send", "-s", session, line]);
    e.ok(&["send-key", "-s", session, "enter"]);
}

fn resume_of(e: &Env, session: usize) -> Option<ResumeInfo> {
    list(e)[session].tabs[0].panes[0].resume.clone()
}

#[test]
fn a_trusted_program_goes_on_by_itself() {
    let e = Env::new("goes-on");
    fake(&e, "pi", &format!("report argv=$(b pi),$(b --session),$(b {ID})"));
    fs::create_dir(e.dir.join("work")).unwrap();
    e.ok(&["new", "x"]);
    type_line(&e, "x", "cd work; pi first");
    e.wait_for("x", "pi got <first> in work");
    until("the record", || resume_of(&e, 0).is_some_and(|r| r.trusted));
    // Twice: the program started again counts too, although this one says the same.
    for _ in 0..2 {
        // Nothing would be lost, so this needs no --force.
        e.ok(&["server", "restart", "--end-programs"]);
        until("the program", || {
            let text = e.ok(&["capture", "-s", "x"]);
            text.rsplit("restored, 2").next().unwrap().contains(&format!("pi got <--session {ID}> in work"))
        });
    }
    // When it ends there is a shell, and nothing to resume.
    e.ok(&["send-key", "-s", "x", "ctrl+c"]);
    until("no record", || resume_of(&e, 0).is_none());
    type_line(&e, "x", "echo shell $((3*3))");
    e.wait_for("x", "shell 9");
    e.ok(&["server", "restart", "--end-programs"]);
    std::thread::sleep(std::time::Duration::from_secs(1));
    let text = e.wait_for("x", "restored, 2");
    assert!(!text.rsplit("restored, 2").next().unwrap().contains("pi got"), "{text}");
}

#[test]
fn a_closed_agent_goes_on_when_it_is_opened_again() {
    let e = Env::new("again");
    fake(&e, "pi", &format!("report argv=$(b pi),$(b --session),$(b {ID})"));
    fs::create_dir(e.dir.join("work")).unwrap();
    e.ok(&["new", "x"]);
    e.ok(&["new", "keep"]);
    type_line(&e, "x", "cd work; pi first");
    e.wait_for("x", "pi got <first> in work");
    until("the record", || resume_of(&e, 0).is_some_and(|r| r.trusted));
    e.ok(&["close", "-s", "x"]);
    assert_eq!(list(&e).len(), 1);
    e.ok(&["reopen"]);
    let text = e.wait_for("x", &format!("pi got <--session {ID}> in work"));
    assert!(text.contains("pi got <first> in work"), "{text}");
    // It is known again, for the next time.
    until("the record", || resume_of(&e, 1).is_some_and(|r| r.trusted));
}

#[test]
fn other_programs_are_offered_until_a_rule_trusts_them() {
    let e = Env::new("rule");
    fake(&e, "tool", "report argv=$(b tool),$(b '$(id) a;b'):cwd=$(b /)");
    e.ok(&["new", "x"]);
    type_line(&e, "x", "tool");
    e.wait_for("x", "tool got <>");
    until("the record", || resume_of(&e, 0).is_some_and(|r| !r.trusted));
    stop(&e);
    e.wait_for("x", "Was running: tool '$(id) a;b'");
    let rule = vec![vec![TrustWord::Is("tool".into()), TrustWord::Any]];
    let settings = RestoreSettings { trust: rule, ..Default::default() };
    e.client().call::<Empty>(Call::ServerSetRestore(settings)).unwrap();
    // Asked and not answered, it is still known, and now it is trusted.
    e.ok(&["send-key", "-s", "x", "enter"]);
    e.wait_for("x", "tool got <$(id) a;b> in");
    until("the record", || resume_of(&e, 0).is_some_and(|r| r.trusted));
    stop(&e);
    until("the program", || e.ok(&["capture", "-s", "x"]).matches("tool got <$(id) a;b>").count() == 2);
    // Turned off, nothing starts by itself.
    let off = RestoreSettings { resume: false, ..Default::default() };
    until("the record", || resume_of(&e, 0).is_some());
    e.client().call::<Empty>(Call::ServerSetRestore(off)).unwrap();
    stop(&e);
    until("the question", || e.ok(&["capture", "-s", "x"]).matches("Enter runs it again").count() == 2);
}

#[test]
fn forged_and_cleared_reports() {
    let e = Env::new("forged");
    // Without the token: like output of a hostile file.
    fake(&e, "forger", "OSC7577_TOKEN=guess; report argv=$(b evil)");
    fake(&e, "quitter", "report argv=$(b tool); report clear=1");
    e.ok(&["new", "forger"]);
    e.ok(&["new", "quitter"]);
    for (i, name) in ["forger", "quitter"].into_iter().enumerate() {
        type_line(&e, name, name);
        e.wait_for(name, "got <>");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(resume_of(&e, i), None, "{name}");
    }
}

/// What Claude Code's hook does.
#[test]
fn a_hook_speaks_for_its_agent() {
    let e = Env::new("hooked");
    let bin = env!("CARGO_BIN_EXE_ottertty");
    let hook = format!(
        r#"printf '{{"session_id":"{ID}","transcript_path":"/x/{ID}.jsonl","cwd":"%s"}}' "$PWD" | /bin/sh -c '"{bin}" hook'"#
    );
    // The stand-in is a shell script itself, and shells don't count as agents.
    fake(&e, "claude", &format!("[ -n \"$1\" ] || {hook}"));
    e.ok(&["new", "x"]);
    // Named, because Linux calls the process of a script after its file.
    type_line(&e, "x", &format!("sh {}/bin/claude", e.dir.display()));
    e.wait_for("x", "This session runs in ottertty");
    assert_eq!(resume_of(&e, 0), None);
    let refused = e.fails(
        1,
        &[
            "api",
            "call",
            "pane.report_resume",
            &format!(r#"{{"session":"x","command":["claude"],"directory":"/","caller":{}}}"#, std::process::id()),
        ],
    );
    assert!(refused.contains("does not belong"), "{refused}");
}

#[test]
fn history_can_be_turned_off() {
    let e = Env::new("nohistory");
    e.ok(&["new", "x"]);
    type_line(&e, "x", "echo secret");
    e.wait_for("x", "secret");
    let file = history(&e).join(&list(&e)[0].tabs[0].active_pane);
    until("the history", || file.exists());
    let off = RestoreSettings { save_history: false, ..Default::default() };
    e.client().call::<Empty>(Call::ServerSetRestore(off)).unwrap();
    until("it to go", || !file.exists());
    stop(&e);
    assert!(!file.exists());
    assert!(!e.wait_for("x", "restored, 2").contains("secret"));
}

/// The same with a program that is no shell, all the way to its command after a restart.
#[test]
fn a_hook_brings_its_agent_back() {
    let e = Env::new("hookback");
    let hook = r#"/bin/sh -c '[ -z "$OTTERTTY_BIN" ] || "$OTTERTTY_BIN" hook 2>/dev/null || true'"#;
    let input = format!(r#"{{"session_id":"{ID}","transcript_path":"/x/{ID}.jsonl","cwd":"/"}}"#);
    fs::write(e.dir.join("input"), input).unwrap();
    fs::write(e.dir.join("hook"), hook).unwrap();
    let dir = e.dir.display();
    // Perl stands for the agent's own process.
    fake(
        &e,
        "claude",
        &format!(
            "exec perl -e '$|=1; print \"agent <@ARGV>\\n\"; system(\"sh {dir}/hook < {dir}/input\"); sleep 100' -- \"$@\""
        ),
    );
    e.ok(&["new", "x"]);
    type_line(&e, "x", "claude --dangerous");
    until("the record", || resume_of(&e, 0).is_some());
    let r = resume_of(&e, 0).unwrap();
    // The flag is not repeated.
    assert_eq!((r.command.join(" "), r.trusted), (format!("claude --resume {ID}"), true));
    e.ok(&["server", "restart", "--end-programs"]);
    e.wait_for("x", &format!("agent <--resume {ID}>"));
}
