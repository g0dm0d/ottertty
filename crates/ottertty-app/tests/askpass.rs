//! ssh's questions reach the program that started it. The ssh here is a script that knows one
//! password and keeps its shared connection as a file.
use ottertty_client::{Address, Client, askpass};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{Arc, Mutex},
    thread,
};

const SSH: &str = r#"#!/bin/sh
case "$*" in *-Ocheck*) [ -e "$DIR/up" ]; exit;; esac
echo "$*" >> "$DIR/log"
if [ ! -e "$DIR/up" ]; then
    case "$*" in *BatchMode*) echo "Permission denied (password)." >&2; exit 255;; esac
    for i in 1 2 3; do
        [ "$("$SSH_ASKPASS" "me@dev's password: ")" = " pass word " ] && touch "$DIR/up" && break
    done
    [ -e "$DIR/up" ] || { echo "Permission denied (password)." >&2; exit 255; }
fi
while [ "$1" != -- ]; do shift; done
[ "$3" = true ] && exit 0
exit 127
"#;

fn error(at: &Address) -> String {
    Client::connect(at).err().unwrap().to_string()
}

// One test, since the answers and the environment are the whole process's.
#[test]
fn a_password_is_asked_for_once_and_not_against_the_users_will() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    fs::write(path("ssh"), SSH.replace("$DIR", dir.path().to_str().unwrap())).unwrap();
    fs::set_permissions(path("ssh"), fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("PATH", format!("{}:/usr/bin:/bin", dir.path().display())) };

    let answers = Arc::new(Mutex::new(vec![]));
    let asked = Arc::new(Mutex::new(vec![]));
    let (a, q) = (answers.clone(), asked.clone());
    let answer = move |question: askpass::Question| {
        q.lock().unwrap().push((question.host, question.text, question.again));
        a.lock().unwrap().pop().flatten()
    };
    askpass::serve(Path::new(env!("CARGO_BIN_EXE_ottertty-app")).into(), answer).unwrap();
    let at: Address = "ssh://me@dev:2222".parse().unwrap();
    let host = at.host().unwrap();
    let count = || asked.lock().unwrap().len();

    // Nobody answers: that is not taken for an empty password, and it isn't asked again.
    assert_eq!(error(&at), "not logged in to me@dev:2222");
    assert_eq!(error(&at), "not logged in to me@dev:2222");
    assert_eq!((count(), askpass::is_refused(host)), (1, true));

    // Three wrong ones are the end of it, too.
    askpass::allow(host);
    *answers.lock().unwrap() = vec![Some("x".into()); 3];
    assert!(error(&at).contains("Permission denied"));
    assert_eq!((count(), askpass::is_refused(host)), (4, true));
    let again: Vec<_> = asked.lock().unwrap().iter().map(|(_, _, again)| *again).collect();
    assert_eq!(again, [false, false, true, true]);

    // Several connections at once need one answer. It arrives as it was typed.
    askpass::allow(host);
    *answers.lock().unwrap() = vec![Some(" pass word ".into())];
    let all: Vec<_> = (0..4).map(|_| at.clone()).map(|at| thread::spawn(move || error(&at))).collect();
    for t in all {
        let e = t.join().unwrap();
        assert!(e.contains("not installed"), "{e}");
    }
    assert_eq!((count(), askpass::is_refused(host)), (5, false));
    assert_eq!(asked.lock().unwrap()[4], ("me@dev:2222".into(), "me@dev's password: ".into(), false));
    assert!(!fs::read_to_string(path("log")).unwrap().contains("pass word"));
}
