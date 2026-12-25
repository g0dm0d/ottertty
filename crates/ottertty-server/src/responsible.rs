//! In whose name macOS asks when a program in a pane wants files, the camera and so on.
//!
//! It asks for the process that is "responsible", which is inherited. For the server that would be
//! the window that started it. Once that window ends, macOS makes every program responsible for
//! itself, and each would ask again. So the server takes it over: it lives as long as its panes.
use std::{
    ffi::{CString, c_int},
    io,
    os::unix::ffi::OsStringExt,
    path::Path,
    ptr::null_mut,
};

/// Set for the moment in which the server starts itself again, so that it never does so twice.
const DONE: &str = "OTTERTTY_RESPONSIBLE";

type SetDisclaim = unsafe extern "C" fn(*mut libc::posix_spawnattr_t, c_int) -> c_int;
type Responsible = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;

/// Makes this process responsible for itself and all it starts, if it runs from the app. macOS
/// only allows that at the start of a program, so this one starts again, as the same process and
/// with the same open files. A program outside the app has no name that a permission could be
/// kept for, and leaves it to whoever started it.
///
/// Call it before there are other threads. If it fails, the server works all the same.
pub fn take() {
    let again = std::env::var_os(DONE).is_some();
    // SAFETY: there are no other threads yet that could read the environment.
    unsafe { std::env::remove_var(DONE) };
    let Ok(own) = std::env::current_exe().and_then(|p| p.canonicalize()) else { return };
    if again || !in_app(&own) {
        return;
    }
    if let Err(e) = start_again(&own) {
        tracing::warn!("macOS may ask for permissions more than once: {e}");
    }
}

fn in_app(program: &Path) -> bool {
    program.parent().is_some_and(|p| p.ends_with("Contents/MacOS"))
}

/// Returns only if there is nothing to do, or if it fails.
fn start_again(own: &Path) -> io::Result<()> {
    // Not in Apple's headers, though browsers and debuggers use them. So they may be missing.
    // SAFETY: the names end with a null byte, and the types are those of the functions.
    let (responsible, set_disclaim) = unsafe {
        let find = |name: &std::ffi::CStr| libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr());
        (
            std::mem::transmute::<*mut libc::c_void, Option<Responsible>>(find(
                c"responsibility_get_pid_responsible_for_pid",
            )),
            std::mem::transmute::<*mut libc::c_void, Option<SetDisclaim>>(find(
                c"responsibility_spawnattrs_setdisclaim",
            )),
        )
    };
    let (Some(responsible), Some(set_disclaim)) = (responsible, set_disclaim) else {
        return Err(io::ErrorKind::Unsupported.into());
    };
    // SAFETY: both have no preconditions.
    if unsafe { responsible(libc::getpid()) == libc::getpid() } {
        return Ok(());
    }

    let text = |s: std::ffi::OsString| CString::new(s.into_vec()).map_err(io::Error::from);
    let program = text(own.into())?;
    let args = std::env::args_os().map(text).collect::<io::Result<Vec<_>>>()?;
    let mut args: Vec<_> = args.iter().map(|a| a.as_ptr().cast_mut()).collect();
    args.push(null_mut());
    let check = |code| if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code)) };
    // SAFETY: there are no other threads. The attributes are initialized before they are used, and
    // the list of arguments ends with a null pointer and refers to strings that live until here.
    unsafe {
        std::env::set_var(DONE, "1");
        let mut attributes: libc::posix_spawnattr_t = null_mut();
        let failed = check(libc::posix_spawnattr_init(&raw mut attributes)).and_then(|()| {
            #[allow(clippy::cast_possible_truncation, reason = "the flag is 0x40")]
            check(libc::posix_spawnattr_setflags(&raw mut attributes, libc::POSIX_SPAWN_SETEXEC as i16))?;
            check(set_disclaim(&raw mut attributes, 1))?;
            let environment = *libc::_NSGetEnviron();
            check(libc::posix_spawn(
                null_mut(),
                program.as_ptr(),
                std::ptr::null(),
                &raw const attributes,
                args.as_ptr(),
                environment,
            ))
        });
        libc::posix_spawnattr_destroy(&raw mut attributes);
        std::env::remove_var(DONE);
        failed
    }
}
