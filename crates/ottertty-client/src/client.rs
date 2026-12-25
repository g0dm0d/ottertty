use crate::address::{Address, Tunnel};
use anyhow::Context;
use ottertty_proto::{
    PROTOCOL_VERSION,
    api::{
        ApiError, Call, Empty, ErrorCode, Event, Hello, HelloReply, PaneInfo, Request, ServerMessage, ServerStatus,
        SessionList, StopParams, StreamInfo, UpdateParams,
    },
    frame::{Frame, FrameKind, MAX_PAYLOAD},
};
use ottertty_server::paths;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs::OpenOptions,
    io::{self, BufReader, BufWriter, Write},
    os::unix::{fs::OpenOptionsExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Api(#[from] ApiError),
    #[error("no server is running")]
    NoServer,
    #[error("ottertty is not installed on {0}, or not where it is looked for")]
    NotInstalled(String),
    #[error("the ottertty on {0} is too old for this one")]
    TooOld(String),
    #[error("the server closed the connection")]
    Closed,
    #[error(transparent)]
    Io(io::Error),
    #[error("{0:#}")]
    Other(#[from] anyhow::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        use io::ErrorKind::*;
        match e.kind() {
            BrokenPipe | ConnectionReset | UnexpectedEof => Error::Closed,
            _ => Error::Io(e),
        }
    }
}

impl From<ottertty_vt::Error> for Error {
    fn from(e: ottertty_vt::Error) -> Self {
        Error::Other(e.into())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: BufWriter<UnixStream>,
    next_id: u64,
    events: VecDeque<Event>,
}

impl Client {
    /// Connects to a server that is already running.
    pub fn connect(to: impl Into<Address>) -> Result<Self> {
        match to.into() {
            Address::Local(socket) => Self::connect_local(&socket),
            Address::Ssh(host) => Self::connect_ssh(Tunnel::open(&host, false)?),
        }
    }

    /// Connects, starting a server if there is none.
    pub fn connect_or_start(to: impl Into<Address>) -> Result<Self> {
        match to.into() {
            Address::Local(socket) => Self::start_local(&socket),
            Address::Ssh(host) => Self::connect_ssh(Tunnel::open(&host, true)?),
        }
    }

    fn connect_ssh((stream, tunnel): (UnixStream, Tunnel)) -> Result<Self> {
        match Self::greet(stream) {
            Ok(c) => {
                tunnel.release();
                Ok(c)
            }
            // ssh or the proxy knows why.
            Err(Error::Closed) => Err(tunnel.failure()),
            Err(e) => {
                tunnel.release();
                Err(e)
            }
        }
    }

    fn connect_local(socket: &Path) -> Result<Self> {
        let stream = UnixStream::connect(socket).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => Error::NoServer,
            _ => Error::Io(e),
        })?;
        Self::greet(stream)
    }

    fn greet(stream: UnixStream) -> Result<Self> {
        let reader = BufReader::with_capacity(64 << 10, stream.try_clone()?);
        let writer = BufWriter::with_capacity(64 << 10, stream);
        let mut c = Client { reader, writer, next_id: 1, events: VecDeque::new() };
        c.control(&Hello {
            protocol: PROTOCOL_VERSION,
            version: ottertty_server::VERSION.into(),
            snapshot_format: ottertty_vt::SNAPSHOT_FORMAT.into(),
            encodings: vec!["json".into()],
        })?;
        let frame = c.frame()?;
        match serde_json::from_slice(&frame.payload).context("the server sent an invalid greeting")? {
            HelloReply::Welcome(_) => Ok(c),
            HelloReply::Error(e) => Err(e.into()),
        }
    }

    fn start_local(socket: &Path) -> Result<Self> {
        paths::prepare_directory(socket)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut child: Option<(Child, Instant)> = None;
        loop {
            match Self::connect_local(socket) {
                // Closed: that server is shutting down. Its successor is ours to start.
                Err(Error::NoServer | Error::Closed) => {}
                other => return other,
            }
            if Instant::now() > deadline {
                let log = paths::log_file(socket);
                return Err(anyhow::anyhow!("the server didn't start; see {}", log.display()).into());
            }
            // One that lost a race or came too early exits by itself. Then it's worth another try.
            let waiting = child
                .as_mut()
                .is_some_and(|(c, at)| matches!(c.try_wait(), Ok(None)) || at.elapsed() < Duration::from_millis(250));
            if !waiting {
                child = Some((start(socket)?, Instant::now()));
            }
            sleep(Duration::from_millis(10));
        }
    }

    fn control(&mut self, message: &impl Serialize) -> Result<()> {
        let payload = serde_json::to_vec(message).expect("messages serialize");
        if payload.len() > MAX_PAYLOAD {
            return Err(anyhow::anyhow!("the request is too large").into());
        }
        Frame { kind: FrameKind::Control, stream: 0, payload }.write_to(&mut self.writer)?;
        Ok(self.writer.flush()?)
    }

    /// The next frame of any kind, including responses.
    pub fn frame(&mut self) -> Result<Frame> {
        Frame::read_from(&mut self.reader)?.ok_or(Error::Closed)
    }

    pub fn call<T: DeserializeOwned>(&mut self, call: Call) -> Result<T> {
        let result = self.call_raw(call.method(), call.params()).map_err(|e| match e {
            // This client knows the method, so the server doesn't yet.
            Error::Api(e) if e.code == ErrorCode::UnknownMethod => {
                let text =
                    "the running server is older and can't do this yet: update it with `ottertty server restart`";
                ApiError::new(e.code, text).into()
            }
            e => e,
        })?;
        Ok(serde_json::from_value(result).context("the server sent an unexpected result")?)
    }

    /// Sends a request and waits for its response. Events that arrive meanwhile are kept.
    /// Data frames are dropped, so streams that send data need their own connection.
    pub fn call_raw(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.request(method, params)?;
        loop {
            let frame = self.frame()?;
            if frame.kind != FrameKind::Control {
                continue;
            }
            let message: Value =
                serde_json::from_slice(&frame.payload).context("the server sent an invalid message")?;
            let is_event = message.get("event").is_some();
            let message = match serde_json::from_value(message) {
                Ok(m) => m,
                // A newer server may have events that this client doesn't know.
                Err(_) if is_event => continue,
                Err(e) => return Err(anyhow::Error::new(e).context("the server sent an invalid message").into()),
            };
            match message {
                ServerMessage::Result { id: i, result } if i == id => return Ok(result),
                ServerMessage::Error { id: i, error } if i.is_none_or(|i| i == id) => return Err(error.into()),
                ServerMessage::Event(e) => self.events.push_back(e),
                _ => {}
            }
        }
    }

    /// Sends a request without waiting. Returns its ID.
    pub fn request(&mut self, method: &str, params: Value) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        self.control(&Request { id, method: method.into(), params })?;
        Ok(id)
    }

    /// Events that came in while waiting for responses.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    pub fn event(&mut self) -> Result<Event> {
        loop {
            if let Some(e) = self.events.pop_front() {
                return Ok(e);
            }
            let frame = self.frame()?;
            if frame.kind == FrameKind::Control
                && let Ok(ServerMessage::Event(e)) = serde_json::from_slice(&frame.payload)
            {
                return Ok(e);
            }
        }
    }

    /// Makes a call that is answered with a result and capture frames, passing each part of
    /// those on as it arrives.
    pub fn capture<T: DeserializeOwned>(
        &mut self,
        call: Call,
        mut part: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<Result<T>> {
        let parse = |v: Value| -> anyhow::Result<(StreamInfo, T)> {
            Ok((serde_json::from_value(v.clone())?, serde_json::from_value(v)?))
        };
        let result = self.call_raw(call.method(), call.params());
        let (info, result) = match result.and_then(|v| Ok(parse(v).context("the server sent an unexpected result")?)) {
            Ok(r) => r,
            Err(e) => return Ok(Err(e)),
        };
        loop {
            match self.frame() {
                Ok(f) if f.stream == info.stream && f.kind == FrameKind::Capture => part(&f.payload)?,
                Ok(f) if f.stream == info.stream && f.kind == FrameKind::CaptureEnd => return Ok(Ok(result)),
                Ok(_) => {}
                Err(e) => return Ok(Err(e)),
            }
        }
    }

    /// Sends raw input. A stream comes from `pane.open_input` or `pane.attach`.
    pub fn input(&mut self, stream: u32, bytes: &[u8]) -> Result<()> {
        for part in bytes.chunks(64 << 10) {
            Frame { kind: FrameKind::Input, stream, payload: part.to_vec() }.write_to(&mut self.writer)?;
        }
        Ok(self.writer.flush()?)
    }

    /// A handle to shut the connection down from another thread.
    pub fn try_clone_socket(&self) -> io::Result<UnixStream> {
        self.reader.get_ref().try_clone()
    }

    /// Fails reads that take longer than this.
    pub fn set_timeout(&self, timeout: Duration) -> io::Result<()> {
        self.reader.get_ref().set_read_timeout(Some(timeout))
    }

    /// Splits the connection into its reading and writing halves, for a screen's two
    /// threads. Request IDs continue from where this client left off.
    pub fn split(self) -> (Reader, Writer) {
        let Client { reader, writer, next_id, .. } = self;
        (Reader { reader }, Writer { writer, next_id })
    }
}

/// The reading half of a connection, made by [`Client::split`].
pub struct Reader {
    reader: BufReader<UnixStream>,
}

/// The writing half of a connection, made by [`Client::split`].
pub struct Writer {
    writer: BufWriter<UnixStream>,
    /// Continues where the [`Client`] that was split left off.
    next_id: u64,
}

impl Reader {
    /// The next frame of any kind.
    pub fn frame(&mut self) -> Result<Frame> {
        Frame::read_from(&mut self.reader)?.ok_or(Error::Closed)
    }

    /// Another descriptor for the connection, so an owner can shut it down later.
    pub fn try_clone(&self) -> io::Result<UnixStream> {
        self.reader.get_ref().try_clone()
    }
}

impl Writer {
    /// Writes one frame and flushes it.
    pub fn frame(&mut self, frame: &Frame) -> Result<()> {
        frame.write_to(&mut self.writer)?;
        Ok(self.writer.flush()?)
    }

    /// Sends a request without waiting for its answer. Returns its ID.
    pub fn request(&mut self, method: &str, params: Value) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = serde_json::to_vec(&Request { id, method: method.into(), params }).expect("messages serialize");
        if payload.len() > MAX_PAYLOAD {
            return Err(anyhow::anyhow!("the request is too large").into());
        }
        self.frame(&Frame { kind: FrameKind::Control, stream: 0, payload })?;
        Ok(id)
    }
}

pub fn is_code(result: &Result<impl Sized>, code: ErrorCode) -> bool {
    matches!(result, Err(Error::Api(e)) if e.code == code)
}

/// The server runs in the `ottertty` binary. A program with another name, such as a
/// GUI app, must start the `ottertty` next to it instead of running itself again.
pub(crate) fn server_binary(current: &Path) -> PathBuf {
    // The command may be a link into the app's bundle.
    let current = &current.canonicalize().unwrap_or_else(|_| current.to_path_buf());
    if current.file_name().is_some_and(|name| name == "ottertty") {
        current.to_path_buf()
    } else {
        current.with_file_name("ottertty")
    }
}

/// Puts this program's version of the server in place. Programs go on. On another computer it's
/// the version that is installed there.
pub fn update(to: &Address) -> Result<()> {
    let status = |c: &mut Client| c.call::<ServerStatus>(Call::ServerStatus(Empty {}));
    let mut c = Client::connect(to)?;
    let before = status(&mut c)?;
    let call = Call::ServerUpdate(own_version(to)?);
    match c.call_raw(call.method(), call.params()) {
        Err(Error::Closed | Error::Io(_)) => {}
        Err(Error::Api(e)) if e.code == ErrorCode::UnknownMethod => {
            let text = "the running server is older and can't keep programs while it is replaced";
            return Err(ApiError::new(e.code, text).into());
        }
        Err(e) => return Err(e),
        Ok(_) => return Err(anyhow::anyhow!("the server sent an unexpected result").into()),
    }
    // It stays the same process. Another one is there because the new version failed.
    if status(&mut Client::connect_or_start(to)?)?.pid != before.pid {
        let text = "the new server failed, so the programs have ended. The sessions were restored";
        return Err(anyhow::anyhow!(text).into());
    }
    Ok(())
}

fn own_version(to: &Address) -> Result<UpdateParams> {
    let program = match to {
        Address::Local(_) => Some(server_binary(&std::env::current_exe()?).to_string_lossy().into_owned()),
        Address::Ssh(_) => None,
    };
    Ok(UpdateParams { program })
}

/// Ends the server with all programs, and starts this program's version, which restores the rest.
pub fn end_and_restart(to: &Address) -> Result<()> {
    let mut c = Client::connect(to)?;
    let UpdateParams { program } = own_version(to)?;
    let stop = |restart, program| Call::ServerStop(StopParams { force: true, restart, program });
    match c.call::<Empty>(stop(true, program)) {
        // It doesn't know how to start another version. Whoever runs in one of its panes ends with
        // it, and can only leave the start to it.
        Err(Error::Api(e)) if e.code == ErrorCode::InvalidParams => {
            c.call::<Empty>(stop(std::env::var_os("OTTERTTY_PANE").is_some(), None))?;
        }
        r => {
            r?;
        }
    }
    while c.frame().is_ok() {}
    Client::connect_or_start(to)?;
    Ok(())
}

/// The programs that a restart of the server would end for good, each with its session and name.
pub fn lost(list: &SessionList) -> Vec<(&PaneInfo, String)> {
    const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish", "nu", "ottertty"];
    let mut out = vec![];
    for s in &list.sessions {
        for p in s.tabs.iter().flat_map(|t| &t.panes) {
            let back = p.resume.as_ref().is_some_and(|r| r.trusted);
            if p.exit.is_none() && !back && !SHELLS.contains(&p.command.trim_start_matches('-')) {
                out.push((p, format!("{}  {}", s.label.as_deref().unwrap_or(&s.id), p.command)));
            }
        }
    }
    out
}

/// Lets signals through again. On macOS the window's background threads block them, and a program
/// started there would inherit that: neither `kill` nor Ctrl+C would end it.
///
/// For `pre_exec`: it only makes calls that are allowed between fork and exec.
pub(crate) fn unblock_signals() -> io::Result<()> {
    // SAFETY: the set is initialized by sigemptyset before it's used.
    let failed = unsafe {
        let mut none = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut())
    };
    if failed == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(failed)) }
}

/// Starts a server that outlives this process and its terminal.
fn start(socket: &Path) -> anyhow::Result<Child> {
    let log = paths::log_file(socket);
    let log = OpenOptions::new().create(true).append(true).mode(0o600).open(&log);
    let mut cmd = Command::new(server_binary(&std::env::current_exe()?));
    cmd.args(["server", "run"]).env(paths::SOCKET_ENV, socket).current_dir("/");
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log.context("can't open the server's log")?);
    // SAFETY: setsid, getdtablesize and fcntl are safe to call between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            unblock_signals()?;
            // Whoever started us may wait until its pipes are closed, and the server lives on.
            for fd in 3..libc::getdtablesize().min(4096) {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            if libc::setsid() == -1 { Err(io::Error::last_os_error()) } else { Ok(()) }
        });
    }
    cmd.spawn().context("can't start the server")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_binary_is_next_to_ours() {
        assert_eq!(server_binary(Path::new("/a/ottertty")), Path::new("/a/ottertty"));
        assert_eq!(server_binary(Path::new("/a/ottertty-app")), Path::new("/a/ottertty"));
    }
}
