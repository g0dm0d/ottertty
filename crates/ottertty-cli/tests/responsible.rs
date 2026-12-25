//! In whose name macOS asks when a program in a pane wants files, the camera and so on.
#![cfg(target_os = "macos")]
mod common;
use common::*;
use ottertty_proto::api::*;
use std::{fs, path::Path, process::Command};

unsafe extern "C" {
    fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
}

fn responsible(pid: u32) -> u32 {
    // SAFETY: it only looks something up.
    unsafe { responsibility_get_pid_responsible_for_pid(pid.cast_signed()) }.cast_unsigned()
}

fn server(e: &Env) -> u32 {
    e.client().call::<ServerStatus>(Call::ServerStatus(Empty {})).unwrap().pid
}

fn ok(e: &Env, program: &Path, args: &[&str]) {
    let mut c = Command::new(program);
    c.args(args).current_dir(&e.dir).env("OTTERTTY_SOCKET", e.socket()).env_remove("OTTERTTY_PANE");
    let o = c.env("SHELL", "/bin/sh").env("HOME", &e.dir).output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn the_server_in_the_app_answers_for_its_panes() {
    let e = Env::new("resp-app");
    let folder = e.dir.join("ottertty.app/Contents/MacOS");
    fs::create_dir_all(&folder).unwrap();
    let program = folder.join("ottertty");
    fs::copy(env!("CARGO_BIN_EXE_ottertty"), &program).unwrap();

    ok(&e, &program, &["new", "x", "--", "/bin/sleep", "100"]);
    let pid = server(&e);
    let pane =
        || e.client().call::<ProcessInfo>(Call::PaneProcess(PaneParams { target: on("x") })).unwrap().pid.unwrap();
    let first = pane();
    // Not whoever started it: that is a window which ends, and then each program would ask for itself.
    assert_eq!((responsible(pid), responsible(first)), (pid, pid));

    ok(&e, &program, &["server", "restart"]);
    assert_eq!((server(&e), pane()), (pid, first));
    assert_eq!((responsible(pid), responsible(first)), (pid, pid));
}

#[test]
fn a_server_outside_the_app_leaves_it_to_who_started_it() {
    let e = Env::new("resp-dev");
    e.script("x", "sleep 100");
    assert_eq!(responsible(server(&e)), responsible(std::process::id()));
}
