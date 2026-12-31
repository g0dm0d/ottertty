use anyhow::{Context, bail};
use ottertty_proto::api::FoundFile;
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

/// How many names one call may ask for.
const NAMES: usize = 16;

/// The first of some names, as they stand in a pane, that there is a file for.
pub fn find_file(directory: &Path, home: Option<&Path>, names: &[String]) -> Option<FoundFile> {
    // Git and many build tools name files from the top of the repository.
    let top = directory.ancestors().find(|d| d.join(".git").exists());
    names.iter().take(NAMES).enumerate().find_map(|(index, name)| {
        let tried = match name.strip_prefix("~/") {
            Some(rest) => [home.map(|h| h.join(rest)), None],
            None => [Some(directory.join(name)), top.map(|t| t.join(name))],
        };
        let file = tried.into_iter().flatten().find(|p| p.is_absolute() && p.is_file())?;
        Some(FoundFile { index, path: file.into_os_string().into_string().ok()? })
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_files_are_looked_up() {
        let dir = std::env::temp_dir().join(format!("ottertty-find-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("repo/.git")).unwrap();
        std::fs::create_dir_all(dir.join("repo/sub")).unwrap();
        for f in ["home.txt", "repo/top.rs", "repo/sub/in.rs"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let find = |names: &[&str]| {
            let names: Vec<_> = names.iter().map(|n| n.to_string()).collect();
            let found = find_file(&dir.join("repo/sub"), Some(&dir), &names)?;
            Some((found.index, found.path.strip_prefix(dir.to_str()?)?.to_owned()))
        };
        let at = |i, p: &str| Some((i, p.to_owned()));
        assert_eq!(find(&["no", "in.rs"]), at(1, "/repo/sub/in.rs"));
        assert_eq!(find(&["top.rs"]), at(0, "/repo/top.rs"));
        assert_eq!(find(&["~/home.txt"]), at(0, "/home.txt"));
        assert_eq!(find(&[dir.join("home.txt").to_str().unwrap()]), at(0, "/home.txt"));
        // Folders are not files.
        assert_eq!(find(&["", ".", "/", "~/repo", "home.txt"]), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
