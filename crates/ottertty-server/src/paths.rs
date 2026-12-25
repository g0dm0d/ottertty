use anyhow::{Context, bail};
use std::{
    env,
    fs::DirBuilder,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

pub const SOCKET_ENV: &str = "OTTERTTY_SOCKET";

/// The socket on this computer: `$OTTERTTY_SOCKET`, or the default place for this system.
pub fn socket() -> anyhow::Result<PathBuf> {
    // One that names another computer says nothing about this one.
    let here = |p: &std::ffi::OsString| !p.is_empty() && !p.as_encoded_bytes().starts_with(b"ssh://");
    if let Some(p) = env::var_os(SOCKET_ENV).filter(here) {
        return Ok(std::path::absolute(p)?);
    }
    let home = || env::var_os("HOME").map(PathBuf::from).context("HOME is not set");
    let dir = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support/ottertty")
    } else if let Some(run) = env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty()) {
        PathBuf::from(run).join("ottertty")
    } else {
        home()?.join(".local/state/ottertty")
    };
    Ok(dir.join("server.sock"))
}

pub fn lock_file(socket: &Path) -> PathBuf {
    socket.with_added_extension("lock")
}

pub fn log_file(socket: &Path) -> PathBuf {
    socket.with_added_extension("log")
}

/// Where the server keeps what outlives it. Linux empties the socket's usual folder at a reboot,
/// so there it is in the user's state folder.
pub fn state_dir(socket: &Path) -> PathBuf {
    let get = |name| env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let volatile = get("XDG_RUNTIME_DIR").is_some_and(|run| socket.starts_with(run));
    let kept = get("XDG_STATE_HOME").or_else(|| Some(get("HOME")?.join(".local/state")));
    match (volatile, kept, socket.file_name()) {
        (true, Some(kept), Some(name)) => kept.join("ottertty").join(name),
        _ => socket.into(),
    }
    .with_added_extension("state")
}

/// Exists once the first window has greeted the user.
pub fn welcome_file(socket: &Path) -> PathBuf {
    state_dir(socket).with_extension("welcomed")
}

/// Which windows were open, and where.
pub fn windows_file(socket: &Path) -> PathBuf {
    state_dir(socket).with_extension("windows")
}

/// Which other computers the window shows sessions of.
pub fn hosts_file(socket: &Path) -> PathBuf {
    state_dir(socket).with_extension("hosts")
}

/// Creates the socket's directory if needed. Refuses one that another user could tamper with.
pub fn prepare_directory(socket: &Path) -> anyhow::Result<()> {
    let dir = socket.parent().context("the socket path has no directory")?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("can't create {}", dir.display()))?;
    let meta = dir.metadata()?;
    let sticky = meta.mode() & 0o1000 != 0;
    if meta.mode() & 0o022 != 0 && !sticky {
        bail!("{} is writable by other users", dir.display());
    }
    // SAFETY: getuid has no preconditions.
    if meta.uid() != unsafe { libc::getuid() } && !sticky {
        bail!("{} belongs to another user", dir.display());
    }
    Ok(())
}
