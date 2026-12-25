//! Where a server is: on this computer, or behind ssh.
use crate::{
    askpass,
    client::{Error, Result, unblock_signals},
};
use anyhow::{Context, bail};
use ottertty_server::paths;
use std::{
    fmt,
    fs::File,
    io::{Read, Seek, Write},
    os::{
        fd::OwnedFd,
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    str::FromStr,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    Local(PathBuf),
    Ssh(Host),
}

/// `[USER@]NAME[:PORT]`. The name can be one from `~/.ssh/config`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    /// With the user, as ssh takes it.
    name: String,
    port: Option<u16>,
}

impl Host {
    /// Without the user and the port, for where there is little room.
    pub fn short(&self) -> &str {
        self.name.rsplit('@').next().unwrap_or(&self.name)
    }

    /// An ssh to this host, with some options before the usual ones. What to run there is missing.
    /// Logs in first if this program answers for ssh.
    pub(crate) fn ssh(&self, first: &[&str]) -> anyhow::Result<Command> {
        askpass::log_in(self)?;
        self.command(first, may_ask())
    }

    /// The same without the login. `ask` says whether ssh may ask for a password.
    pub(crate) fn command(&self, first: &[&str], ask: bool) -> anyhow::Result<Command> {
        let mut cmd = Command::new("ssh");
        cmd.args(first).args(options(self, &shared_folder()?, ask));
        // SAFETY: it is made for this.
        unsafe { cmd.pre_exec(unblock_signals) };
        Ok(cmd)
    }

    /// An scp that copies folders too and keeps times. The files are missing.
    pub(crate) fn scp(&self) -> anyhow::Result<Command> {
        askpass::log_in(self)?;
        let mut cmd = Command::new("scp");
        cmd.args(["-r", "-p"]).args(settings(&shared_folder()?, may_ask()));
        if let Some(p) = self.port {
            cmd.args(["-P", &p.to_string()]);
        }
        cmd.arg("--");
        // SAFETY: it is made for this.
        unsafe { cmd.pre_exec(unblock_signals) };
        Ok(cmd)
    }

    /// The name in front of the colon for scp, without the port.
    pub(crate) fn for_scp(&self) -> String {
        match self.name.rsplit_once('@') {
            Some((user, host)) if host.contains(':') => format!("{user}@[{host}]"),
            None if self.name.contains(':') => format!("[{}]", self.name),
            _ => self.name.clone(),
        }
    }

    /// Runs the ottertty there in a directory, for what has to happen on that computer.
    pub fn ottertty(&self, directory: &str, args: &[&str]) -> anyhow::Result<String> {
        // The arguments go in as data, so no shell there can take them for anything else.
        let mut input = tempfile::tempfile()?;
        for a in [directory].iter().chain(args) {
            input.write_all(a.as_bytes())?;
            input.write_all(b"\0")?;
        }
        input.rewind()?;
        let script =
            format!(r#"PATH="$PATH:{FOLDERS}" exec xargs -0 sh -c "cd \"\$1\" && shift && exec ottertty \"\$@\"" sh"#);
        self.run(&script, input.into()).map_err(|e| {
            let text = e.to_string();
            anyhow::anyhow!("{}", text.strip_prefix("ottertty: ").unwrap_or(&text))
        })
    }

    /// Runs a script with sh there and returns its output. The script can't have single quotes.
    pub(crate) fn run(&self, script: &str, input: Stdio) -> anyhow::Result<String> {
        debug_assert!(!script.contains('\''));
        let mut cmd = self.ssh(&[])?;
        cmd.arg(format!("exec sh -c '{script}'"));
        // Files and not pipes: the shared ssh in the background keeps them open, so they may never end.
        let (mut out, mut err) = (tempfile::tempfile()?, tempfile::tempfile()?);
        cmd.stdin(input).stdout(out.try_clone()?).stderr(err.try_clone()?);
        let status = cmd.status().context("can't start ssh")?;
        let read = |f: &mut File| -> std::io::Result<String> {
            f.rewind()?;
            let mut text = vec![];
            f.read_to_end(&mut text)?;
            Ok(String::from_utf8_lossy(&text).into_owned())
        };
        if !status.success() {
            let said = read(&mut err)?;
            match said.trim() {
                "" => bail!("ssh ended with {status}"),
                said => bail!("{said}"),
            }
        }
        Ok(read(&mut out)?)
    }
}

/// How the proxy says that no server runs there.
pub const NO_SERVER: i32 = 4;

impl Address {
    /// What `$OTTERTTY_SOCKET` says, or the default place on this computer.
    pub fn from_env() -> anyhow::Result<Self> {
        match std::env::var(paths::SOCKET_ENV) {
            Ok(v) if v.starts_with("ssh://") => v.parse(),
            _ => Self::local(),
        }
    }

    /// The server on this computer, whatever `$OTTERTTY_SOCKET` says about another one.
    pub fn local() -> anyhow::Result<Self> {
        Ok(Address::Local(paths::socket()?))
    }

    pub fn host(&self) -> Option<&Host> {
        match self {
            Address::Local(_) => None,
            Address::Ssh(h) => Some(h),
        }
    }
}

impl From<&Path> for Address {
    fn from(p: &Path) -> Self {
        Address::Local(p.into())
    }
}

impl From<&PathBuf> for Address {
    fn from(p: &PathBuf) -> Self {
        Address::Local(p.clone())
    }
}

impl From<&Address> for Address {
    fn from(a: &Address) -> Self {
        a.clone()
    }
}

impl FromStr for Address {
    type Err = anyhow::Error;

    /// `ssh://HOST`, or the path of a socket.
    fn from_str(s: &str) -> anyhow::Result<Self> {
        let Some(rest) = s.strip_prefix("ssh://") else {
            if s.is_empty() || s.contains("://") {
                bail!("{s:?} is neither ssh://HOST nor the path of a socket");
            }
            return Ok(Address::Local(std::path::absolute(s)?));
        };
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        // An IPv6 address has colons of its own and stands in brackets.
        let (name, port) = match rest.rsplit_once(':') {
            Some((name, port)) if !port.ends_with(']') => {
                (name, Some(port.parse().with_context(|| format!("{port:?} is not a port"))?))
            }
            _ => (rest, None),
        };
        let name = name.replace(['[', ']'], "");
        let host = name.rsplit_once('@').map_or(name.as_str(), |(_, host)| host);
        let odd = |c: char| c.is_whitespace() || c.is_control() || c == '/';
        // ssh would take one with a dash for an option.
        if host.is_empty() || name.starts_with(['-', '@']) || host.starts_with('-') || name.contains(odd) {
            bail!("{s:?} is not an address like ssh://USER@HOST:PORT");
        }
        Ok(Address::Ssh(Host { name, port }))
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Address::Local(p) => p.display().fmt(f),
            Address::Ssh(h) => write!(f, "ssh://{h}"),
        }
    }
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // With a port, the colons of an IPv6 address need brackets again.
        match (self.port, self.name.rsplit_once('@')) {
            (None, _) => f.write_str(&self.name),
            (Some(p), Some((user, host))) if host.contains(':') => write!(f, "{user}@[{host}]:{p}"),
            (Some(p), None) if self.name.contains(':') => write!(f, "[{}]:{p}", self.name),
            (Some(p), _) => write!(f, "{}:{p}", self.name),
        }
    }
}

/// An ssh that carries one connection. It ends when the other end of its socket closes.
pub struct Tunnel {
    ssh: Child,
    said: UnixStream,
    host: Host,
}

impl Tunnel {
    /// Starts ssh and returns the socket that leads to the server there.
    pub fn open(host: &Host, start_server: bool) -> anyhow::Result<(UnixStream, Self)> {
        let (ours, theirs) = UnixStream::pair()?;
        let (said, stderr) = UnixStream::pair()?;
        // The shared ssh in the background keeps the other end open, so reading may never end.
        said.set_nonblocking(true)?;
        let mut cmd = host.ssh(&[])?;
        cmd.arg(remote_command(start_server));
        cmd.stdin(Stdio::from(OwnedFd::from(theirs.try_clone()?))).stdout(Stdio::from(OwnedFd::from(theirs)));
        cmd.stderr(Stdio::from(OwnedFd::from(stderr)));
        let ssh = cmd.spawn().context("can't start ssh")?;
        Ok((ours, Tunnel { ssh, said, host: host.clone() }))
    }

    /// Lets it run, and only sees to it that nothing is left of it afterwards.
    pub fn release(mut self) {
        std::thread::spawn(move || self.ssh.wait());
    }

    /// Why there was no answer. The connection has to be closed.
    pub fn failure(mut self) -> Error {
        let status = match self.ssh.wait() {
            Ok(s) => s.code(),
            Err(e) => return Error::Io(e),
        };
        let mut said = vec![];
        let _ = self.said.read_to_end(&mut said);
        let said = String::from_utf8_lossy(&said);
        let said = said.trim();
        let host = &self.host;
        match status {
            Some(NO_SERVER) => Error::NoServer,
            // From the shell there.
            Some(127) => Error::NotInstalled(host.to_string()),
            // It doesn't know the command that leads to the server.
            Some(2) => Error::TooOld(host.to_string()),
            _ if said.is_empty() => anyhow::anyhow!("the connection to {host} failed").into(),
            _ => anyhow::anyhow!("the connection to {host} failed: {said}").into(),
        }
    }
}

fn options(host: &Host, shared: &Path, ask: bool) -> Vec<String> {
    let mut args = vec!["-T".to_owned()];
    args.extend(settings(shared, ask));
    if let Some(p) = host.port {
        args.extend(["-p".into(), p.to_string()]);
    }
    args.extend(["--".into(), host.name.clone()]);
    args
}

/// What ssh and scp both understand.
fn settings(shared: &Path, ask: bool) -> Vec<String> {
    let set = |o: String| ["-o".into(), o];
    let mut args = vec![];
    args.extend(set("ControlMaster=auto".into()));
    args.extend(set(format!("ControlPath={}/%C", shared.display())));
    args.extend(set("ControlPersist=60".into()));
    args.extend(set("ServerAliveInterval=5".into()));
    args.extend(set("ServerAliveCountMax=3".into()));
    args.extend(set("ConnectTimeout=15".into()));
    if !ask {
        args.extend(set("BatchMode=yes".into()));
    }
    args
}

/// Whether ssh may ask for a password in this process's terminal. The window has none and logs in
/// beforehand, and a program in the background would be stopped for trying.
fn may_ask() -> bool {
    use std::os::fd::AsRawFd;
    if askpass::is_served() {
        return false;
    }
    let Ok(tty) = std::fs::File::open("/dev/tty") else { return false };
    // SAFETY: both only look something up, and the descriptor is open.
    unsafe { libc::tcgetpgrp(tty.as_raw_fd()) == libc::getpgrp() }
}

/// Commands over ssh get a short PATH. These are more places where ottertty may be.
const FOLDERS: &str = "$HOME/.local/bin:/usr/local/bin:/opt/homebrew/bin:\
    /Applications/ottertty.app/Contents/MacOS:$HOME/Applications/ottertty.app/Contents/MacOS";

/// The user's shell there may be any, so it only starts another one.
fn remote_command(start_server: bool) -> String {
    let start = if start_server { " --start" } else { "" };
    format!(r#"exec sh -c 'PATH="$PATH:{FOLDERS}" exec ottertty server proxy{start}'"#)
}

/// The folder for the sockets of shared ssh connections. Whoever can open them can log in as
/// the user there, so it must be the user's alone.
pub(crate) fn shared_folder() -> anyhow::Result<PathBuf> {
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let dir = PathBuf::from(format!("/tmp/ottertty-{uid}"));
    paths::prepare_directory(&dir.join("s"))?;
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        bail!("{} belongs to someone else or is open to others", dir.display());
    }
    Ok(dir)
}

/// Copies between this process's input and output and the server, until one of them ends.
pub fn proxy(server: UnixStream) -> Result<()> {
    let (mut from, mut to) = (server.try_clone()?, server);
    std::thread::spawn(move || {
        let _ = copy(&mut std::io::stdin().lock(), &mut to);
        // Nobody is there any more. This also ends the other half.
        let _ = to.shutdown(std::net::Shutdown::Both);
    });
    // Either end may go first, and neither is a failure.
    let _ = copy(&mut from, &mut std::io::stdout().lock());
    Ok(())
}

/// Passes everything on at once, since the other side waits for it.
fn copy(from: &mut impl Read, to: &mut impl std::io::Write) -> std::io::Result<()> {
    let mut buf = vec![0; 64 << 10];
    loop {
        match from.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => to.write_all(&buf[..n]).and_then(|_| to.flush())?,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(s: &str) -> Host {
        match s.parse().unwrap() {
            Address::Ssh(h) => h,
            a => panic!("{a:?}"),
        }
    }

    #[test]
    fn addresses_are_read_and_written() {
        for (text, name, port) in [
            ("ssh://dev", "dev", None),
            ("ssh://me@dev:2222", "me@dev", Some(2222)),
            ("ssh://[::1]", "::1", None),
            ("ssh://me@[fe80::1]:22", "me@fe80::1", Some(22)),
        ] {
            let h = host(text);
            assert_eq!((h.name.as_str(), h.port), (name, port));
        }
        for text in ["ssh://dev", "ssh://me@dev:2222", "ssh://me@[fe80::1]:22", "ssh://[::1]:22"] {
            assert_eq!(text.parse::<Address>().unwrap().to_string(), text);
        }
        assert_eq!(host("ssh://dev/"), host("ssh://dev"));
        assert_eq!("/a/s".parse::<Address>().unwrap(), Address::Local("/a/s".into()));
    }

    #[test]
    fn an_address_cannot_be_an_option_for_ssh() {
        for bad in [
            "ssh://",
            "ssh://-oProxyCommand=x",
            "ssh://me@-x",
            "ssh://-l@x",
            "ssh://@x",
            "ssh://a b",
            "ssh://a/b",
            "ssh://dev:x",
            "http://dev",
            "",
        ] {
            assert!(bad.parse::<Address>().is_err(), "{bad}");
        }
        let args = options(&host("ssh://me@dev:2222"), Path::new("/x"), false);
        assert_eq!(args[args.len() - 4..], ["-p", "2222", "--", "me@dev"]);
    }
}
