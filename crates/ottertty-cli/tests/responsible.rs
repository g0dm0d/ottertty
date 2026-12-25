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

/// Runs a shell command in a process that is responsible for itself, like a window, until it ends.
fn in_a_window(e: &Env, command: &str) {
    use std::{ffi::CString, ptr::null_mut};
    unsafe extern "C" {
        fn responsibility_spawnattrs_setdisclaim(a: *mut libc::posix_spawnattr_t, on: libc::c_int) -> libc::c_int;
    }
    let text = |s: &str| CString::new(s).unwrap();
    let args = [text("/bin/sh"), text("-c"), text(command)];
    let environment = [
        text("PATH=/usr/bin:/bin"),
        text("SHELL=/bin/sh"),
        text(&format!("HOME={}", e.dir.display())),
        text(&format!("OTTERTTY_SOCKET={}", e.socket().display())),
    ];
    let list = |l: &[CString]| l.iter().map(|s| s.as_ptr().cast_mut()).chain([null_mut()]).collect::<Vec<_>>();
    let (mut pid, mut status) = (0, 0);
    // SAFETY: the attributes are initialized first, and both lists end with a null pointer and
    // refer to strings that live until the end of the function.
    unsafe {
        let mut a: libc::posix_spawnattr_t = null_mut();
        assert_eq!(libc::posix_spawnattr_init(&raw mut a), 0);
        assert_eq!(responsibility_spawnattrs_setdisclaim(&raw mut a, 1), 0);
        let (argv, envp) = (list(&args), list(&environment));
        let program = args[0].as_ptr();
        let failed =
            libc::posix_spawn(&raw mut pid, program, std::ptr::null(), &raw const a, argv.as_ptr(), envp.as_ptr());
        libc::posix_spawnattr_destroy(&raw mut a);
        assert_eq!(failed, 0);
        assert_eq!(libc::waitpid(pid, &raw mut status, 0), pid);
    }
    assert_eq!(status, 0, "{command}");
}

#[test]
fn a_server_whose_window_has_ended_answers_for_new_panes_after_an_update() {
    let e = Env::new("resp-orphan");
    let folder = e.dir.join("ottertty.app/Contents/MacOS");
    fs::create_dir_all(&folder).unwrap();
    let program = folder.join("ottertty");
    fs::copy(env!("CARGO_BIN_EXE_ottertty"), &program).unwrap();

    // This one doesn't take it over, like servers from before that was possible.
    in_a_window(&e, &format!("'{}' new x -- /bin/sleep 100; true", env!("CARGO_BIN_EXE_ottertty")));
    let pid = server(&e);
    // It seems to be responsible for itself, but what it starts would not be its own.
    assert_eq!(responsible(pid), pid);

    ok(&e, &program, &["server", "restart"]);
    ok(&e, &program, &["new", "y", "--", "/bin/sleep", "100"]);
    let pane = e.client().call::<ProcessInfo>(Call::PaneProcess(PaneParams { target: on("y") })).unwrap().pid.unwrap();
    assert_eq!((server(&e), responsible(pane)), (pid, pid));
}
