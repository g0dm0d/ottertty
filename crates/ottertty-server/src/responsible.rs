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

/// Makes this process responsible for itself and all it starts, if it runs from the app. macOS
/// only allows that at the start of a program, so this one starts again, as the same process and
/// with the same open files. A program outside the app has no name that a permission could be
/// kept for, and leaves it to whoever started it.
///
/// It does so even if macOS already names this process as responsible for itself. That is also the
/// answer once whoever was responsible has ended, and then what it starts would not be its own.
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

/// Returns only if it fails.
fn start_again(own: &Path) -> io::Result<()> {
    // Not in Apple's headers, though browsers and debuggers use it. So it may be missing.
    // SAFETY: the name ends with a null byte, and the type is that of the function.
    let set_disclaim = unsafe {
        std::mem::transmute::<*mut libc::c_void, Option<SetDisclaim>>(libc::dlsym(
            libc::RTLD_DEFAULT,
            c"responsibility_spawnattrs_setdisclaim".as_ptr(),
        ))
    };
    let Some(set_disclaim) = set_disclaim else { return Err(io::ErrorKind::Unsupported.into()) };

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
