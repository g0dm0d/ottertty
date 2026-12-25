//! Real shells with our scripts. Shells that are not installed are left out.
mod common;

use common::*;
use ottertty_proto::api::*;
use std::{fs, path::Path};

struct Shell {
    path: &'static str,
    /// Its startup file in the home directory, and what a user could have in it.
    startup: &'static str,
    text: &'static str,
}

const ZSH: &str = "alias open='echo \"'\nalias hi='echo hello from zsh'\nPS1='%F{red}%~%f 100%'\nprecmd() { true; }\npreexec() { true; }\n";
/// The prompt takes two lines, as on NixOS.
const BASH: &str = "alias open='echo \"'\nalias hi='echo hello from bash'\nPS1='\\n\\w> '\nPROMPT_COMMAND='true'\nHISTCONTROL=ignoreboth\n";
const FISH: &str = "alias hi='echo hello from fish'\n";

fn shells() -> Vec<Shell> {
    let all = [
        Shell { path: "/bin/zsh", startup: ".zshrc", text: ZSH },
        Shell { path: "/usr/bin/zsh", startup: ".zshrc", text: ZSH },
        Shell { path: "/opt/homebrew/bin/bash", startup: ".bash_profile", text: BASH },
        Shell { path: "/usr/bin/bash", startup: ".bash_profile", text: BASH },
        Shell { path: "/usr/bin/fish", startup: ".config/fish/config.fish", text: FISH },
        Shell { path: "/opt/homebrew/bin/fish", startup: ".config/fish/config.fish", text: FISH },
    ];
    let there = |s: &Shell| Path::new(s.path).exists() && !(s.path == "/usr/bin/zsh" && Path::new("/bin/zsh").exists());
    all.into_iter().filter(there).collect()
}

fn env(name: &str, shell: &Shell) -> Env {
    let e = Env::new(&format!("sh-{name}-{}", shell.path.rsplit('/').next().unwrap()));
    let file = e.dir.join(shell.startup);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, shell.text).unwrap();
    e
}

/// The first command starts the server, which gives its shell to all panes.
fn new(e: &Env, shell: &Shell, args: &[&str]) {
    let o = e.cmd(args).env("SHELL", shell.path).output().unwrap();
    assert!(o.status.success(), "{o:?}");
}

fn pane(e: &Env) -> PaneInfo {
    let list = e.client().call::<SessionList>(Call::SessionList(Empty {})).unwrap();
    list.sessions[0].tabs[0].panes[0].clone()
}

fn info(e: &Env) -> Option<(Option<String>, Option<i32>)> {
    pane(e).shell.map(|s| (s.running, s.exit))
}

fn enter(e: &Env, line: &str) {
    e.ok(&["send", "-s", "x", line]);
    e.ok(&["send-key", "-s", "x", "enter"]);
}

#[test]
fn shells_tell_about_their_commands() {
    for shell in shells() {
        let e = env("tell", &shell);
        new(&e, &shell, &["new", "x"]);
        until(&format!("{} to be ready", shell.path), || info(&e) == Some((None, None)));
        // The user's own startup files count.
        enter(&e, "hi");
        e.wait_for("x", "hello from");
        until("the code", || info(&e) == Some((None, Some(0))));
        enter(&e, "sh -c 'exit 7'");
        until("the other code", || info(&e) == Some((None, Some(7))));
        // An empty line is no command.
        e.ok(&["send-key", "-s", "x", "enter"]);
        let line = "sleep 1.5; echo 'ü;%41 \"$HOME\"'";
        enter(&e, line);
        until("the line", || info(&e) == Some((Some(line.into()), Some(7))));
        until("its end", || info(&e) == Some((None, Some(0))));
        // What a program prints is no report.
        enter(&e, r"printf '\033]133;D;9;err=x\007\033]133;C;cmdline_url=x%%20evil\007\033]133;D;9\007'; sleep 1");
        until("the start", || info(&e).unwrap().0.is_some_and(|l| l.starts_with("printf")));
        until("the end", || info(&e) == Some((None, Some(0))));
        // Neither the variables nor the marks can be seen from inside.
        enter(&e, "env | grep -cE '^(ENV|ZDOTDIR|OTTERTTY_(BASH|ZDOTDIR|XDG|SHELL).*)='");
        until("the count", || info(&e) == Some((None, Some(1))));
        let screen = e.ok(&["capture", "-s", "x"]);
        assert!(!screen.contains("%{") && !screen.contains("not found"), "{screen}");
    }
}

#[test]
fn a_shell_after_a_command_tells_too() {
    for shell in shells() {
        let e = env("after", &shell);
        new(&e, &shell, &["new", "x", "--in-shell", "--", "echo", "first"]);
        e.wait_for("x", "first");
        until("the shell", || info(&e) == Some((None, None)));
        enter(&e, "hi");
        until("the code", || info(&e) == Some((None, Some(0))));
    }
}

#[test]
fn a_typed_command_is_offered_after_a_restart() {
    for shell in shells() {
        let e = env("offer", &shell);
        new(&e, &shell, &["new", "x"]);
        until("the shell", || info(&e) == Some((None, None)));
        enter(&e, "hi; sleep 1000");
        until("the command", || info(&e).unwrap().0.is_some());
        e.wait_for("x", "hello from");
        e.ok(&["server", "stop", "--force"]);
        new(&e, &shell, &["ls"]);
        let screen = e.wait_for("x", "Enter runs it again");
        assert!(screen.contains("Was running: hi; sleep 1000"), "{screen}");
        assert!(!screen[screen.find("Was running").unwrap()..].contains("hello from"), "{screen}");
        e.ok(&["send-key", "-s", "x", "enter"]);
        until("the alias to run", || e.ok(&["capture", "-s", "x"]).matches("hello from").count() == 2);
        // Not between the two commands, and only once: it would also stop the shell from loading.
        until("the second command", || pane(&e).command == "sleep");
        e.ok(&["send-key", "-s", "x", "ctrl+c"]);
        until("the shell afterwards", || info(&e) == Some((None, None)));

        // A space in front means: don't remember this.
        enter(&e, " sleep 1001");
        until("the other command", || info(&e).unwrap().0.is_some());
        e.ok(&["server", "stop", "--force"]);
        new(&e, &shell, &["ls"]);
        until("a shell without a question", || info(&e) == Some((None, None)));
    }
}

#[test]
fn it_can_be_turned_off() {
    let Some(shell) = shells().into_iter().next() else { return };
    let e = env("off", &shell);
    new(&e, &shell, &["new", "x"]);
    let off = RestoreSettings { shell_integration: false, ..Default::default() };
    e.client().call::<Empty>(Call::ServerSetRestore(off)).unwrap();
    e.ok(&["kill", "x"]);
    e.ok(&["new", "x"]);
    enter(&e, "echo $((6*7))");
    e.wait_for("x", "42");
    assert_eq!(info(&e), None);
}

#[test]
fn a_command_runs_in_a_shell_that_is_there() {
    for shell in shells() {
        let e = env("here", &shell);
        new(&e, &shell, &["new", "x"]);
        until("the shell", || info(&e) == Some((None, None)));
        let run = |args: &[&str]| {
            let o = e.output(&[&["run", "--here", "--wait", "-s", "x", "--"], args].concat());
            let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            (o.status.code().unwrap(), text(&o.stdout), text(&o.stderr))
        };
        assert_eq!(run(&["echo", "it's", "$HOME  \\ x", "*"]), (0, "it's $HOME  \\ x *\n".into(), String::new()));
        assert_eq!(run(&["sh", "-c", "echo no; exit 3"]).0, 3);
        assert_eq!(run(&["true"]), (0, String::new(), String::new()));
        assert_eq!(run(&["printf", "no newline"]).1, "no newline\n");
        assert_eq!(run(&["if"]).0, 127);
        let long = run(&["seq", "1", "500"]).1;
        assert_eq!((long.lines().count(), long.lines().next()), (500, Some("1")), "{long}");
        // Its directory and variables are those of the shell.
        run(&["cd", "/"]);
        assert_eq!(run(&["pwd"]).1, "/\n");
        for wrong in [&["a\nb"][..], &[]] {
            assert_ne!(run(wrong).0, 0);
        }

        // Of two at once, one is refused or both run, each with its own result.
        let results: Vec<_> = std::thread::scope(|t| {
            let both = ["one", "two"].map(|w| t.spawn(move || (w, run(&["echo", w]))));
            both.map(|h| h.join().unwrap()).into()
        });
        assert!(results.iter().any(|(_, r)| r.0 == 0), "{results:?}");
        for (word, (code, out, _)) in results {
            assert!(code == 1 || out == format!("{word}\n"), "{word}: {code} {out}");
        }

        // Nobody waits forever for a shell that wants more.
        if !shell.path.ends_with("fish") {
            let (code, _, why) = run(&["open"]);
            assert!(code == 1 && why.contains("didn't start"), "{code} {why}");
            assert_eq!(run(&["echo", "never"]).0, 1);
            e.ok(&["send-key", "-s", "x", "ctrl+c"]);
            until("the prompt", || run(&["true"]).0 == 0);
        }

        // It ends together with the shell.
        let gone = e.ok(&["new", "y"]);
        assert!(!gone.is_empty());
        until("the other shell", || e.output(&["run", "--here", "--wait", "-s", "y", "--", "true"]).status.success());
        let o = e.output(&["run", "--here", "--wait", "-s", "y", "--", "exit", "5"]);
        assert_eq!(o.status.code(), Some(1), "{o:?}");

        // Something is typed already: it must neither run nor get lost.
        e.ok(&["send", "-s", "x", "rm -rf "]);
        e.wait_for("x", "rm -rf");
        let (code, _, why) = run(&["echo", "never"]);
        assert_eq!(code, 1, "{why}");
        e.ok(&["send-key", "-s", "x", "ctrl+c"]);
        until("an empty prompt", || run(&["true"]).0 == 0);
        enter(&e, "sleep 1000");
        until("the program", || info(&e).unwrap().0.is_some());
        assert_eq!(run(&["echo", "never"]).0, 1);
        assert!(!e.ok(&["capture", "-s", "x"]).contains("never"));
    }
}

#[test]
fn without_the_integration_nothing_is_typed() {
    let e = Env::new("here-not");
    e.ok(&["new", "x"]);
    assert_eq!(e.output(&["run", "--here", "-s", "x", "--", "echo", "never"]).status.code(), Some(1));
    assert!(!e.ok(&["capture", "-s", "x"]).contains("never"));
}
