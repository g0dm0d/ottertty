//! Worktrees with a tab each, with a real git and a real server.
mod common;

use common::*;
use ottertty_proto::api::*;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn git(dir: &Path, args: &[&str]) -> String {
    let mut c = Command::new("git");
    c.args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "init.defaultBranch=main"]);
    let o = c.args(args).current_dir(dir).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

/// A repository "app" with one commit.
fn repository(e: &Env) -> PathBuf {
    let dir = e.dir.canonicalize().unwrap().join("app");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("a.txt"), "one\n").unwrap();
    fs::write(dir.join("sub/b.txt"), "two\n").unwrap();
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "first"]);
    dir
}

fn run(e: &Env, dir: &Path, args: &[&str]) -> Output {
    e.cmd(args).current_dir(dir).output().unwrap()
}

fn fails(e: &Env, dir: &Path, args: &[&str]) -> String {
    let o = run(e, dir, args);
    assert_eq!(o.status.code(), Some(1), "{args:?}: {o:?}");
    String::from_utf8(o.stderr).unwrap()
}

fn tabs(e: &Env) -> Vec<TabInfo> {
    let list = e.client().call::<SessionList>(Call::SessionList(Empty {})).unwrap();
    list.sessions.into_iter().flat_map(|s| s.tabs).collect()
}

#[test]
fn a_worktree_gets_a_branch_and_a_tab_and_goes_again() {
    let e = Env::new("wt-life");
    let app = repository(&e);
    let place = app.parent().unwrap().join("app.worktrees/fix-1");
    e.ok(&["new", "x"]);
    // From a folder inside, and also from inside another worktree.
    let o = run(&e, &app.join("sub"), &["--json", "worktree", "add", "fix-1", "-s", "x", "--", "echo", "hello there"]);
    assert!(o.status.success(), "{o:?}");
    let json: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((json["branch"].as_str(), json["directory"].as_str()), (Some("fix-1"), place.to_str()));
    let pane = json["pane"].as_str().unwrap().to_owned();
    assert_eq!(fs::read_to_string(place.join("a.txt")).unwrap(), "one\n");
    assert_eq!(git(&place, &["branch", "--show-current"]).trim(), "fix-1");
    until("the command to run", || e.ok(&["capture", "-p", &pane]).contains("hello there"));
    let t = tabs(&e);
    assert_eq!((t.len(), t[1].label.as_deref()), (2, Some("fix-1")));
    assert_eq!(t[1].panes[0].directory, place.to_str().unwrap());
    let o = run(&e, &place, &["worktree", "add", "fix-2", "-s", "x"]);
    assert!(o.status.success(), "{o:?}");
    assert!(place.with_file_name("fix-2").join("sub/b.txt").exists());

    // Work that isn't committed stays, and so does the tab.
    fs::write(place.join("new.txt"), "unsaved").unwrap();
    let error = fails(&e, &app, &["worktree", "rm", "fix-1"]);
    assert!(error.contains("not committed") || error.contains("uncommitted"), "{error}");
    assert!(place.join("new.txt").exists());
    assert_eq!(tabs(&e).len(), 3);
    git(&place, &["add", "."]);
    git(&place, &["commit", "-qm", "more"]);
    assert!(fails(&e, &place, &["worktree", "rm", "fix-1"]).contains("outside"));
    assert_eq!(tabs(&e).len(), 3);
    for name in ["fix-1", "fix-2"] {
        let o = run(&e, &app, &["worktree", "rm", name]);
        assert!(o.status.success(), "{o:?}");
    }
    until("the tabs to close", || tabs(&e).len() == 1);
    assert!(!place.parent().unwrap().exists());
    assert_eq!(git(&app, &["log", "--format=%s", "-1", "fix-1"]).trim(), "more", "the branch stays");
    assert_eq!(git(&app, &["status", "--porcelain"]), "");

    // The branch is used again.
    let o = run(&e, &app, &["worktree", "add", "fix-1", "-s", "x"]);
    assert!(o.status.success(), "{o:?}");
    assert!(place.join("new.txt").exists());
}

#[test]
fn nothing_is_left_behind_when_it_fails() {
    let e = Env::new("wt-bad");
    let app = repository(&e);
    e.ok(&["new", "x"]);
    for name in ["", "-f", "a/b", "..", ".git", "a b", "a;b", "x.lock"] {
        let o = run(&e, &app, &["worktree", "add", "-s", "x", "--", name]);
        assert!(!o.status.success(), "{name}: {o:?}");
        let o = run(&e, &app, &["worktree", "add", name, "-s", "x"]);
        assert!(!o.status.success(), "{name}: {o:?}");
    }
    assert!(fails(&e, &e.dir, &["worktree", "add", "ok", "-s", "x"]).contains("isn't in a git repository"));
    // No such session: neither a folder nor a branch.
    assert!(!run(&e, &app, &["worktree", "add", "ok", "-s", "nope"]).status.success());
    assert!(!app.parent().unwrap().join("app.worktrees").exists());
    assert_eq!(git(&app, &["branch", "--format=%(refname:short)"]).trim(), "main");
    fails(&e, &app, &["worktree", "rm", "ok"]);
    // The branch that is checked out here can't be used twice.
    let error = fails(&e, &app, &["worktree", "add", "main", "-s", "x"]);
    assert!(error.contains("main") && !error.contains("fatal") && !error.contains("Preparing"), "{error}");
    // A folder that only looks like one.
    fs::create_dir_all(app.parent().unwrap().join("app.worktrees/other")).unwrap();
    assert!(fails(&e, &app, &["worktree", "rm", "other"]).contains("no worktree named other"));
    assert_eq!(tabs(&e).len(), 1);
}
