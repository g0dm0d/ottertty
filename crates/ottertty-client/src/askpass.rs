//! Lets a program without a terminal answer what ssh asks: passwords, passphrases, and whether
//! a computer it doesn't know yet is the right one.
//!
//! ssh runs a helper for that, which is this same program again. The helper passes the question
//! on through a socket and prints the answer. Answers are kept nowhere.
use crate::address::{Host, shared_folder};
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::Permissions,
    io::{BufRead, BufReader, Read, Seek, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{ExitCode, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    thread,
    time::Duration,
};

const SOCKET_ENV: &str = "OTTERTTY_ASKPASS";
const HOST_ENV: &str = "OTTERTTY_ASKPASS_HOST";
/// How often to look whether a login is over or was given up.
const LOOK: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Must not be shown while it is typed.
    Secret,
    /// Yes or no.
    Confirm,
    /// Nothing to answer, such as that a security key waits for a touch.
    Notice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// The computer the login is for, as in its address. The question may be from one on the way.
    pub host: String,
    /// What ssh says.
    pub text: String,
    pub kind: Kind,
    /// Whether the same was asked just before, so the answer was wrong.
    pub again: bool,
}

struct Asker {
    /// The helper.
    program: PathBuf,
    socket: PathBuf,
}

static ASKER: OnceLock<Asker> = OnceLock::new();

/// The logins to one computer.
#[derive(Default)]
struct Door {
    /// One at a time. The others find the shared connection when it is their turn.
    turn: Mutex<()>,
    /// The last login needed an answer and failed, so there is no use in trying again unasked.
    refused: AtomicBool,
    /// Whether the last login needed an answer, or may have.
    asked: AtomicBool,
    /// Whether the last login was made here.
    own: AtomicBool,
    cancelled: AtomicBool,
    last: Mutex<Option<String>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn door(host: &str) -> Arc<Door> {
    static DOORS: Mutex<Option<HashMap<String, Arc<Door>>>> = Mutex::new(None);
    lock(&DOORS).get_or_insert_default().entry(host.into()).or_default().clone()
}

/// Answers for every ssh this process starts from now on. `answer` runs on threads of their own;
/// None gives the login up. `program` calls [`help`] first thing.
pub fn serve(
    program: PathBuf,
    answer: impl Fn(Question) -> Option<String> + Send + Sync + 'static,
) -> anyhow::Result<()> {
    let folder = shared_folder()?;
    sweep(&folder);
    let socket = folder.join(format!("ask-{}", std::process::id()));
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, Permissions::from_mode(0o600))?;
    let answer = Arc::new(answer);
    thread::Builder::new().name("ssh questions".into()).spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let answer = answer.clone();
            thread::spawn(move || pass_on(stream, &*answer));
        }
    })?;
    if ASKER.set(Asker { program, socket }).is_err() {
        bail!("something answers already");
    }
    Ok(())
}

/// Takes the socket away. For the end of the program.
pub fn stop() {
    if let Some(asker) = ASKER.get() {
        let _ = std::fs::remove_file(&asker.socket);
    }
}

/// Removes the sockets of programs that are gone.
fn sweep(folder: &Path) {
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if file.file_name().to_string_lossy().starts_with("ask-") && UnixStream::connect(file.path()).is_err() {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// Whether logins are answered here.
pub(crate) fn is_served() -> bool {
    ASKER.get().is_some()
}

/// Whether the last login needed an answer, so another one would too.
pub(crate) fn needed_answer(host: &Host) -> bool {
    is_served() && door(&host.to_string()).asked.load(SeqCst)
}

/// Whether nobody answered the last time. Nothing is asked again until [`allow`].
pub fn is_refused(host: &Host) -> bool {
    door(&host.to_string()).refused.load(SeqCst)
}

/// The user wants to log in, so ssh may ask again.
pub fn allow(host: &Host) {
    door(&host.to_string()).refused.store(false, SeqCst);
}

/// Sees to it that there is a shared connection to the host, logging in if needed.
pub(crate) fn log_in(host: &Host) -> anyhow::Result<()> {
    let Some(asker) = ASKER.get() else { return Ok(()) };
    let name = host.to_string();
    let door = door(&name);
    let _turn = lock(&door.turn);
    if is_connected(host)? {
        door.refused.store(false, SeqCst);
        if !door.own.load(SeqCst) {
            // Somebody logged in from a terminal, and who knows how.
            door.asked.store(true, SeqCst);
        }
        return Ok(());
    }
    if door.refused.load(SeqCst) {
        bail!("not logged in to {host}");
    }
    door.asked.store(false, SeqCst);
    door.cancelled.store(false, SeqCst);
    *lock(&door.last) = None;
    // A file and not a pipe: the shared ssh in the background keeps it open.
    let mut said = tempfile::tempfile()?;
    let mut cmd = host.command(&[], true)?;
    cmd.arg("true").stdin(Stdio::null()).stdout(Stdio::null()).stderr(said.try_clone()?);
    cmd.env("SSH_ASKPASS", &asker.program).env("SSH_ASKPASS_REQUIRE", "force");
    cmd.env(SOCKET_ENV, &asker.socket).env(HOST_ENV, &name);
    let mut ssh = cmd.spawn().context("can't start ssh")?;
    let status = loop {
        if let Some(status) = ssh.try_wait()? {
            break Some(status);
        }
        if door.cancelled.load(SeqCst) {
            // Without this it would take the missing answer for an empty password.
            let _ = ssh.kill();
            let _ = ssh.wait();
            break None;
        }
        thread::sleep(LOOK);
    };
    match status {
        // 255 is ssh's own. Any other end means that it got there.
        Some(s) if s.code().is_some_and(|c| c != 255) => {
            door.own.store(true, SeqCst);
            return Ok(());
        }
        Some(_) => {}
        None => {
            door.refused.store(true, SeqCst);
            bail!("not logged in to {host}");
        }
    }
    door.refused.store(door.asked.load(SeqCst), SeqCst);
    let mut text = vec![];
    said.rewind()?;
    said.read_to_end(&mut text)?;
    let text = String::from_utf8_lossy(&text);
    match text.trim() {
        "" => bail!("the connection to {host} failed"),
        said => bail!("the connection to {host} failed: {said}"),
    }
}

fn is_connected(host: &Host) -> anyhow::Result<bool> {
    let mut cmd = host.command(&["-Ocheck"], false)?;
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Ok(cmd.status().context("can't start ssh")?.success())
}

#[derive(Serialize, Deserialize)]
struct Asked {
    host: String,
    text: String,
    /// What ssh says about the kind of question.
    hint: Option<String>,
}

fn pass_on(mut stream: UnixStream, answer: &dyn Fn(Question) -> Option<String>) -> Option<()> {
    let mut line = String::new();
    BufReader::new((&stream).take(64 << 10)).read_line(&mut line).ok()?;
    let Asked { host, text, hint } = serde_json::from_str(&line).ok()?;
    let door = door(&host);
    let kind = kind(&text, hint.as_deref());
    door.asked.store(true, SeqCst);
    let again = kind != Kind::Notice && lock(&door.last).replace(text.clone()) == Some(text.clone());
    let answered = answer(Question { host, text, kind, again });
    if answered.is_none() && kind != Kind::Notice {
        door.cancelled.store(true, SeqCst);
        // Until that ssh has ended.
        thread::sleep(LOOK * 10);
        return None;
    }
    stream.write_all((serde_json::to_string(&answered).ok()? + "\n").as_bytes()).ok()
}

fn kind(text: &str, hint: Option<&str>) -> Kind {
    match hint {
        Some("none") => Kind::Notice,
        Some("confirm") => Kind::Confirm,
        // About the key of a computer. It wants the word.
        _ if text.contains("(yes/no") => Kind::Confirm,
        _ => Kind::Secret,
    }
}

/// Passes a question of ssh on, if this process was started for that.
pub fn help() -> Option<ExitCode> {
    let socket = std::env::var_os(SOCKET_ENV)?;
    let ask = || -> anyhow::Result<Option<String>> {
        let asked = Asked {
            host: std::env::var(HOST_ENV)?,
            text: std::env::args().nth(1).unwrap_or_default(),
            hint: std::env::var("SSH_ASKPASS_PROMPT").ok(),
        };
        let mut stream = UnixStream::connect(socket)?;
        stream.write_all((serde_json::to_string(&asked)? + "\n").as_bytes())?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    match ask() {
        Ok(Some(answer)) => {
            println!("{answer}");
            Some(ExitCode::SUCCESS)
        }
        _ => Some(ExitCode::FAILURE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_are_told_apart() {
        assert_eq!(kind("me@dev's password: ", None), Kind::Secret);
        let new = "Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(kind(new, None), Kind::Confirm);
        assert_eq!(kind("Allow use of key x?", Some("confirm")), Kind::Confirm);
        assert_eq!(kind("Confirm user presence for key", Some("none")), Kind::Notice);
    }
}
