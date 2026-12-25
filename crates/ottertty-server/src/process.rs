//! Facts about running processes, from the OS.
use ottertty_proto::api::ExitInfo;
use std::{os::fd::RawFd, path::PathBuf};

/// The process group in the foreground of a terminal.
pub fn foreground(pty: RawFd) -> Option<i32> {
    // SAFETY: a plain call on a descriptor the caller keeps open.
    let group = unsafe { libc::tcgetpgrp(pty) };
    (group > 0).then_some(group)
}

#[cfg(target_os = "macos")]
pub fn name(pid: i32) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for its whole length.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

#[cfg(target_os = "macos")]
pub fn directory(pid: i32) -> Option<PathBuf> {
    use std::{ffi::CStr, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let mut info = MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = size_of::<libc::proc_vnodepathinfo>() as i32;
    // SAFETY: the buffer has the size this flavor expects.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, info.as_mut_ptr().cast(), size) };
    if n != size {
        return None;
    }
    // SAFETY: the kernel filled the whole structure, and the path ends with NUL.
    let path = unsafe { CStr::from_ptr(info.assume_init_ref().pvi_cdir.vip_path.as_ptr().cast()) };
    (!path.is_empty()).then(|| std::ffi::OsStr::from_bytes(path.to_bytes()).into())
}

pub struct Process {
    pub parent: i32,
    pub user: u32,
    /// Only good for comparing.
    pub started: u64,
}

#[cfg(target_os = "macos")]
pub fn info(pid: i32) -> Option<Process> {
    use std::mem::MaybeUninit;
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: the buffer has the size this flavor expects.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    if n != size {
        return None;
    }
    // SAFETY: the kernel filled the whole structure.
    let i = unsafe { info.assume_init() };
    let started = i.pbi_start_tvsec * 1_000_000 + i.pbi_start_tvusec;
    Some(Process { parent: i.pbi_ppid as i32, user: i.pbi_uid, started })
}

#[cfg(target_os = "linux")]
pub fn info(pid: i32) -> Option<Process> {
    use std::os::unix::fs::MetadataExt;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name comes before this and may contain anything.
    let mut fields = stat.rsplit_once(')')?.1.split_ascii_whitespace();
    let state = fields.next()?;
    let parent = fields.next()?.parse().ok()?;
    let started = fields.nth(17)?.parse().ok()?;
    let user = std::fs::metadata(format!("/proc/{pid}")).ok()?.uid();
    (state != "Z").then_some(Process { parent, user, started })
}

/// A process and those that led to it, nearest first.
pub fn ancestors(pid: i32) -> impl Iterator<Item = i32> {
    std::iter::successors(Some(pid), |p| info(*p).map(|i| i.parent).filter(|p| *p > 1)).take(64)
}

pub fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(target_os = "linux")]
pub fn name(pid: i32) -> Option<String> {
    Some(std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?.trim_end().to_owned())
}

#[cfg(target_os = "linux")]
pub fn directory(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// Now, such as "2026-12-24 23:10".
pub fn local_time() -> String {
    let mut out = [0u8; 32];
    // SAFETY: `tm` is plain data that localtime_r fills in, and strftime stays within `out`.
    let len = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm = std::mem::zeroed::<libc::tm>();
        libc::localtime_r(&now, &mut tm);
        libc::strftime(out.as_mut_ptr().cast(), out.len(), c"%Y-%m-%d %H:%M".as_ptr(), &tm)
    };
    String::from_utf8_lossy(&out[..len]).into_owned()
}

/// Whether a process group still has a process.
pub fn group_exists(group: i32) -> bool {
    // SAFETY: signal 0 only checks. Without permission to signal it, the group exists.
    group > 1
        && (unsafe { libc::kill(-group, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

/// Waits until a child has ended, and leaves its exit code for [`reap`].
pub fn wait_for_end(child: i32) {
    loop {
        // SAFETY: `info` is plain data that the call fills in.
        let done = unsafe {
            let mut info = std::mem::zeroed::<libc::siginfo_t>();
            libc::waitid(libc::P_PID, child as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT) == 0
        };
        if done || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return;
        }
    }
}

/// How a child that has ended did so. Its process ID is free afterwards.
pub fn reap(child: i32) -> ExitInfo {
    let mut status = 0;
    // SAFETY: `status` is valid, and WNOHANG keeps this from blocking.
    if unsafe { libc::waitpid(child, &mut status, libc::WNOHANG) } != child {
        return ExitInfo { code: 1, signal: Some("unknown".into()) };
    }
    if !libc::WIFSIGNALED(status) {
        return ExitInfo { code: libc::WEXITSTATUS(status) as u32, signal: None };
    }
    let signal = libc::WTERMSIG(status);
    // SAFETY: the text is copied at once, and `strsignal` accepts any number.
    let name = unsafe {
        let text = libc::strsignal(signal);
        (!text.is_null()).then(|| std::ffi::CStr::from_ptr(text).to_string_lossy().into_owned())
    };
    // The code is what a shell would report.
    ExitInfo { code: 128 + signal as u32, signal: Some(name.unwrap_or_else(|| format!("Signal {signal}"))) }
}

/// Signals a process group. Does nothing for the invalid groups 0 and 1.
pub fn signal_group(group: i32, signal: i32) {
    if group > 1 {
        // SAFETY: kill has no memory effects.
        unsafe { libc::kill(-group, signal) };
    }
}

/// The path in a `file://host/path` report (OSC 7).
pub fn reported_directory(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let path = &rest.as_bytes()[rest.find('/')?..];
    let mut out = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        let hex = path.get(i + 1..i + 3).filter(|_| path[i] == b'%').and_then(|h| std::str::from_utf8(h).ok());
        if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(b);
            i += 3;
        } else {
            out.push(path[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_this_process() {
        let pid = std::process::id() as i32;
        assert_eq!(directory(pid).unwrap(), std::env::current_dir().unwrap());
        assert!(name(pid).unwrap().starts_with("ottertty"));
    }

    #[test]
    fn decodes_reports() {
        assert_eq!(reported_directory("file://mac/tmp/a%20b%D1%8F").as_deref(), Some("/tmp/a bя"));
        assert_eq!(reported_directory("file:///100%").as_deref(), Some("/100%"));
        assert_eq!(reported_directory("kitty-shell-cwd"), None);
    }
}
