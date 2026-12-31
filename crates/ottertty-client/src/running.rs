//! One app has all windows: a second one asks the first to open a window, and leaves.
use crate::Address;
use anyhow::Context;
use ottertty_server::paths;
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions, Permissions},
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// The other side may have to reach another computer first.
const PATIENCE: Duration = Duration::from_secs(60);
/// A request is one short line, and whoever sends it has it ready.
const REQUEST: Duration = Duration::from_secs(2);
const LONGEST: u64 = 64 << 10;

/// A session to show in a window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Another computer, as `ssh://HOST`. None is the one the app runs on.
    pub host: Option<String>,
    /// None is the session used last, or a new one.
    pub session: Option<String>,
}

impl Request {
    pub fn new(server: &Address, session: Option<String>) -> Self {
        Request { host: server.host().map(|_| server.to_string()), session }
    }
}

#[derive(Serialize, Deserialize)]
struct Answer {
    error: Option<String>,
}

fn socket_file(server: &Path) -> PathBuf {
    server.with_added_extension("app")
}

/// Asks the running app. None if there is none, or one that is just leaving.
pub fn ask(server: &Path, request: &Request) -> Option<anyhow::Result<()>> {
    let mut app = UnixStream::connect(socket_file(server)).ok()?;
    app.set_read_timeout(Some(PATIENCE)).ok()?;
    let line = serde_json::to_string(request).ok()? + "\n";
    app.write_all(line.as_bytes()).ok()?;
    let mut answer = String::new();
    match BufReader::new(app).read_line(&mut answer) {
        Ok(0) => None,
        Ok(_) => Some(match serde_json::from_str::<Answer>(&answer) {
            Ok(Answer { error: None }) => Ok(()),
            Ok(Answer { error: Some(e) }) => Err(anyhow::anyhow!(e)),
            Err(e) => Err(e).context("the running app gave a strange answer"),
        }),
        Err(e) => Some(Err(e).context("the running app doesn't answer")),
    }
}

/// The right to answer. Another app gets it when this is dropped.
pub struct First {
    _lock: File,
    socket: PathBuf,
}

impl First {
    /// None if another app has it.
    pub fn claim(server: &Path) -> anyhow::Result<Option<First>> {
        paths::prepare_directory(server)?;
        let socket = socket_file(server);
        let lock = socket.with_added_extension("lock");
        let lock = OpenOptions::new().create(true).append(true).mode(0o600).open(lock)?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(First { _lock: lock, socket })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// Answers requests on threads of their own, as long as this program runs.
    pub fn listen(&self, act: impl Fn(Request) -> anyhow::Result<()> + Clone + Send + 'static) -> anyhow::Result<()> {
        // With the lock held, a socket left here belongs to an app that is gone.
        let _ = std::fs::remove_file(&self.socket);
        let listener = UnixListener::bind(&self.socket)?;
        std::fs::set_permissions(&self.socket, Permissions::from_mode(0o600))?;
        thread::Builder::new().name("requests".into()).spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let act = act.clone();
                thread::spawn(move || answer(stream, act));
            }
        })?;
        Ok(())
    }
}

impl Drop for First {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn answer(mut stream: UnixStream, act: impl Fn(Request) -> anyhow::Result<()>) -> Option<()> {
    stream.set_read_timeout(Some(REQUEST)).ok()?;
    let mut line = String::new();
    BufReader::new((&stream).take(LONGEST)).read_line(&mut line).ok()?;
    let done = serde_json::from_str(&line).context("the running app doesn't understand this").and_then(act);
    let answer = Answer { error: done.err().map(|e| format!("{e:#}")) };
    stream.write_all((serde_json::to_string(&answer).ok()? + "\n").as_bytes()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_second_app_asks_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let server = dir.path().join("s");
        let request = Request { host: None, session: Some("api".into()) };
        assert!(ask(&server, &request).is_none(), "nobody is there");
        // An app that crashed leaves its socket.
        drop(UnixListener::bind(socket_file(&server)).unwrap());
        assert!(ask(&server, &request).is_none());

        let first = First::claim(&server).unwrap().unwrap();
        assert!(First::claim(&server).unwrap().is_none());
        let (tx, rx) = mpsc::channel();
        let act = move |r: Request| {
            anyhow::ensure!(r.session.is_some(), "no such session");
            Ok(tx.send(r)?)
        };
        first.listen(act).unwrap();
        ask(&server, &request).unwrap().unwrap();
        assert_eq!(rx.recv().unwrap(), request);
        let wrong = ask(&server, &Request { host: None, session: None }).unwrap();
        assert_eq!(wrong.unwrap_err().to_string(), "no such session");

        drop(first);
        assert!(ask(&server, &request).is_none(), "it has left");
        // A program that another test starts right now has the lock too, until it runs.
        let free = |_| {
            std::thread::sleep(Duration::from_millis(10));
            First::claim(&server).unwrap().is_some()
        };
        assert!((0..500).any(free));
    }
}
