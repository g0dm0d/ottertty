//! The background process that owns terminals.
//!
//! One task, the hub, owns sessions and clients. Each pane has a thread that owns its terminal.
//! They only exchange messages.
mod closed;
mod conn;
mod handover;
mod hub;
mod outbox;
mod pane;
pub mod paths;
mod process;
mod ptyio;
#[cfg(target_os = "macos")]
pub mod responsible;
mod shell;
mod store;
mod trust;
mod update;

use anyhow::{Context, bail};
use handover::Handover;
use std::{
    fs::{File, OpenOptions, Permissions, TryLockError},
    os::{
        fd::{AsRawFd, RawFd},
        unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tokio::{
    net::UnixListener,
    signal::unix::{SignalKind, signal},
    sync::{mpsc, watch},
    task::JoinSet,
};

pub use shell::{SCRIPTS_ENV, find_shell, in_shell, login_shell, quote, typed_line};
pub use trust::is_uuid;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The same for programs built from the same sources, see `build.rs`.
pub const BUILD: &str = env!("OTTERTTY_BUILD");

/// This program's file. On Linux the system marks one that was replaced, and the new one is meant.
pub fn own_program() -> anyhow::Result<PathBuf> {
    let own = std::env::current_exe().context("can't find this program")?;
    let new = own.to_str().and_then(|p| p.strip_suffix(" (deleted)"));
    Ok(new.map_or_else(|| own.clone(), PathBuf::from))
}

/// What `ottertty server takeover-info` prints: a server asks it before it lets this one follow.
pub fn takeover_info() -> String {
    serde_json::to_string(&handover::info()).expect("it is plain data")
}

/// Runs a server on `socket` until it is told to stop or has nothing to do. `handed` is the
/// descriptor with the state of the server that was in this process before.
pub fn run(socket: &Path, handed: Option<RawFd>) -> anyhow::Result<()> {
    let handed = match handed {
        Some(fd) => {
            let state = handover::receive(fd).context("nothing was handed over")?;
            Some(Handover::read(state.into()).context("can't read what was handed over")?)
        }
        None => None,
    };
    paths::prepare_directory(socket)?;
    // Held until the process ends, so two servers can't share a socket.
    let lock = match &handed {
        Some(h) => handover::receive(h.lock)?.into(),
        None => lock(&paths::lock_file(socket))?,
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let again = runtime.block_on(serve(socket, &lock, handed))?;
    if let Some(program) = again {
        drop((runtime, lock));
        let own = program.map_or_else(own_program, Ok)?;
        // Returns only if it fails.
        let e = Command::new(&own).args(["server", "run"]).env(paths::SOCKET_ENV, socket).exec();
        return Err(e).with_context(|| format!("can't start {}", own.display()));
    }
    Ok(())
}

fn lock(path: &Path) -> anyhow::Result<File> {
    let file = OpenOptions::new().create(true).append(true).mode(0o600).open(path);
    let file = file.with_context(|| format!("can't open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => bail!("a server is already running"),
        Err(TryLockError::Error(e)) => Err(e).context("can't lock"),
    }
}

async fn serve(socket: &Path, lock: &File, handed: Option<Handover>) -> anyhow::Result<Option<Option<PathBuf>>> {
    let listener = match &handed {
        Some(h) => {
            let listener = std::os::unix::net::UnixListener::from(handover::receive(h.listener)?);
            listener.set_nonblocking(true)?;
            UnixListener::from_std(listener)?
        }
        None => listen(socket)?,
    };
    tracing::info!(socket = %socket.display(), "listening");

    let (store, state) = store::Store::open(&paths::state_dir(socket))?;
    let (tx, rx) = mpsc::unbounded_channel();
    let (open, mut is_open) = watch::channel(true);
    let door = update::Door { listener: listener.as_raw_fd(), lock: lock.as_raw_fd(), open };
    let mut hub = hub::Hub::new(tx.clone(), socket, store, door);
    match handed {
        Some(h) => hub.take_over(h),
        None => hub.restore(&state),
    }
    let mut hub = tokio::spawn(hub.run(rx));
    let (mut term, mut int) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
    let mut conns = JoinSet::new();
    let mut next_client = 0;
    let again = loop {
        let open = *is_open.borrow_and_update();
        tokio::select! {
            accepted = listener.accept(), if open => match accepted {
                Ok((stream, _)) => {
                    next_client += 1;
                    conns.spawn(conn::serve(stream, next_client, tx.clone()));
                }
                Err(e) => {
                    // Usually too many open files. Wait for some to close.
                    tracing::warn!("accept: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            Ok(()) = is_open.changed() => {}
            Some(_) = conns.join_next() => {}
            _ = term.recv() => drop(tx.send(hub::Msg::Shutdown)),
            _ = int.recv() => drop(tx.send(hub::Msg::Shutdown)),
            done = &mut hub => break done?,
        }
    };
    let _ = std::fs::remove_file(socket);
    drop(listener);
    // Let the last replies out.
    let _ = tokio::time::timeout(Duration::from_secs(1), async { while conns.join_next().await.is_some() {} }).await;
    tracing::info!("stopped");
    Ok(again)
}

fn listen(socket: &Path) -> anyhow::Result<UnixListener> {
    // Holding the lock, so a socket left here belongs to a server that is gone.
    match std::fs::remove_file(socket) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).context("can't remove the old socket"),
        _ => {}
    }
    let listener = UnixListener::bind(socket).with_context(|| format!("can't listen on {}", socket.display()))?;
    std::fs::set_permissions(socket, Permissions::from_mode(0o600))?;
    Ok(listener)
}
