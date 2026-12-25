//! What a restored pane shows when its command is known, but not trusted to run by itself.
use ottertty_server::{SCRIPTS_ENV, in_shell, login_shell, typed_line};
use std::{
    io::{self, Read, Write},
    os::unix::process::CommandExt,
    path::PathBuf,
    process::Command,
};

/// Asks, then becomes the user's shell, with the command as its first job if they want it.
/// Returns only if that fails.
pub fn run(command: &[String]) -> anyhow::Error {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or("/bin/sh".into());
    let scripts = std::env::var_os(SCRIPTS_ENV).map(PathBuf::from);
    let run = ask(command).unwrap_or_else(|e| {
        eprintln!("ottertty: {e}");
        false
    });
    let words = if run {
        in_shell(&shell, command, scripts.as_deref(), |n| std::env::var_os(n))
    } else {
        login_shell(&shell, scripts.as_deref())
    };
    anyhow::Error::from(Command::new(&words[0]).args(&words[1..]).env_remove(SCRIPTS_ENV).exec())
        .context(format!("can't start {}", words[0]))
}

fn ask(command: &[String]) -> io::Result<bool> {
    let (mut stdin, mut out) = (io::stdin(), io::stdout());
    let raw = Raw::new()?;
    let words = || command.iter().map(|w| show(w)).collect::<Vec<_>>().join(" ");
    let shown = typed_line(command).map_or_else(words, visible);
    write!(out, "Was running: \x1b[1m{shown}\x1b[0m\r\nEnter runs it again, any other key opens a shell. ")?;
    out.flush()?;
    // An arrow key sends several bytes, and none of them should reach the shell.
    let mut key = [0; 64];
    let n = stdin.read(&mut key)?;
    drop(raw);
    writeln!(out)?;
    Ok(matches!(key[..n], [b'\r' | b'\n']))
}

/// A word as it can be shown: quoted if needed, and without anything that would change how the
/// line looks.
fn show(word: &str) -> String {
    let plain = !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || "-_./:=@,+%".contains(c));
    if plain {
        return word.into();
    }
    format!("'{}'", visible(word))
}

fn visible(text: &str) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    text.chars().map(|c| if odd(c) { c.escape_unicode().to_string() } else { c.into() }).collect()
}

/// Keys arrive at once and aren't echoed, until this is dropped.
struct Raw(libc::termios);

impl Raw {
    fn new() -> io::Result<Self> {
        // SAFETY: `t` is plain data that tcgetattr fills in.
        unsafe {
            let mut t = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) != 0 {
                return Err(io::Error::last_os_error());
            }
            let before = t;
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(0, libc::TCSANOW, &t);
            Ok(Raw(before))
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: these are the settings from before.
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::show;

    #[test]
    fn a_command_can_not_disguise_itself() {
        assert_eq!(show("--port=80"), "--port=80");
        assert_eq!(show("a b"), "'a b'");
        assert_eq!(show(""), "''");
        assert_eq!(show("x\u{202e}\x1b[2J"), "'x\\u{202e}\\u{1b}[2J'");
    }
}
