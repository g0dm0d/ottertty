//! How a pane's program is started, and with which environment.
use portable_pty::CommandBuilder;
use std::{collections::BTreeMap, ffi::OsString, os::unix::fs::PermissionsExt, path::Path};

/// What panes get from the server's own environment. The server may have been started by an agent
/// or from another terminal, and their variables must not leak into every pane.
const KEEP: &[&str] = &[
    "HOME",
    "PATH",
    "SHELL",
    "USER",
    "LOGNAME",
    "LANG",
    "TZ",
    "TMPDIR",
    "SSH_AUTH_SOCK",
    // Linux desktops
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
    "XDG_SESSION_TYPE",
    // macOS text encoding
    "__CF_USER_TEXT_ENCODING",
];

fn is_kept(name: &str) -> bool {
    KEEP.contains(&name) || name.starts_with("LC_")
}

/// What a pane begins with.
#[derive(Clone, Copy)]
pub enum Start<'a> {
    Shell,
    /// The command alone: the pane ends with it.
    Command(&'a [String]),
    /// The command as a job of a login shell that stays afterwards.
    InShell(&'a [String]),
    /// Asks whether to do that, or only to open the shell.
    Offer(&'a [String]),
}

pub struct Launch<'a> {
    pub start: Start<'a>,
    pub directory: &'a Path,
    pub env: &'a BTreeMap<String, String>,
    pub pane: &'a str,
    pub socket: &'a Path,
    /// For OSC 7577 reports of this pane.
    pub token: &'a str,
    /// The folder with the integration scripts. None leaves shells alone.
    pub scripts: Option<&'a Path>,
    /// Instead of the user's own shell.
    pub shell: Option<&'a str>,
}

/// The program that a setting for the shell means: a path, or a name in PATH. None if there is
/// no such program.
pub fn find_shell(name: &str) -> Option<String> {
    let runs =
        |p: &Path| p.is_absolute() && p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.contains('/') {
        return runs(name.as_ref()).then(|| name.to_owned());
    }
    let path = std::env::var_os("PATH")?;
    let found = std::env::split_paths(&path).map(|d| d.join(name)).find(|p| runs(p))?;
    found.into_os_string().into_string().ok()
}

/// Tells `ottertty offer` where the integration scripts are.
pub const SCRIPTS_ENV: &str = "OTTERTTY_SHELL_SCRIPTS";

/// Writes the integration scripts, which shells read from files.
pub fn write_scripts(dir: &Path) -> std::io::Result<()> {
    let files = [
        ("zsh/.zshenv", include_str!("shell-integration/zshenv")),
        ("zsh/ottertty.zsh", include_str!("shell-integration/ottertty.zsh")),
        ("bash/ottertty.bash", include_str!("shell-integration/ottertty.bash")),
        ("fish/vendor_conf.d/ottertty.fish", include_str!("shell-integration/ottertty.fish")),
    ];
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().expect("it has one"))?;
        // Shells that start right now see the old file or the new one.
        let new = path.with_added_extension("new");
        std::fs::write(&new, text)?;
        std::fs::rename(new, path)?;
    }
    Ok(())
}

/// What makes an interactive login shell load our script: variables and arguments.
struct Integration {
    env: Vec<(&'static str, OsString)>,
    args: &'static [&'static str],
}

/// None for shells we have no script for, and for those that would not read it.
fn integrate(shell: &str, scripts: &Path, var: impl Fn(&str) -> Option<OsString>) -> Option<Integration> {
    let env = match base_name(shell).as_str() {
        "zsh" => {
            let own = var("ZDOTDIR").map(|d| ("OTTERTTY_ZDOTDIR", d));
            own.into_iter().chain([("ZDOTDIR", scripts.join("zsh").into())]).collect()
        }
        // Apple's bash is too old, and ignores ENV.
        "bash" if !(cfg!(target_os = "macos") && shell == "/bin/bash") => {
            let mut env = vec![("ENV", scripts.join("bash/ottertty.bash").into()), ("OTTERTTY_BASH", "1".into())];
            // In POSIX mode bash would take ~/.sh_history.
            if let (None, Some(home)) = (var("HISTFILE"), var("HOME")) {
                env.push(("HISTFILE", Path::new(&home).join(".bash_history").into()));
                env.push(("OTTERTTY_BASH_HISTFILE", "1".into()));
            }
            return Some(Integration { env, args: &["--posix", "-l"] });
        }
        "fish" => {
            let old = var("XDG_DATA_DIRS").filter(|d| !d.is_empty());
            let dirs = old.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
            let all = std::iter::once(scripts.to_path_buf()).chain(std::env::split_paths(&dirs));
            vec![("OTTERTTY_XDG_DIR", scripts.into()), ("XDG_DATA_DIRS", std::env::join_paths(all).ok()?)]
        }
        _ => return None,
    };
    Some(Integration { env, args: &["-l"] })
}

/// A line for sh that becomes the user's login shell.
fn stay(shell: &str, scripts: Option<&Path>, var: impl Fn(&str) -> Option<OsString>) -> String {
    let Some(i) = scripts.and_then(|s| integrate(shell, s, var)) else { return format!("exec {} -l", quote_sh(shell)) };
    let env = i.env.iter().map(|(k, v)| quote_sh(&format!("{k}={}", v.to_string_lossy())));
    let words: Vec<_> = env.chain([quote_sh(shell)]).chain(i.args.iter().map(|a| (*a).to_owned())).collect();
    format!("exec /usr/bin/env {}", words.join(" "))
}

/// The command to run, and the name to show for it.
pub fn build(launch: &Launch, base: impl Iterator<Item = (OsString, OsString)>) -> (CommandBuilder, String) {
    let mut env = CommandBuilder::new_default_prog();
    env.env_clear();
    for (k, v) in base.filter(|(k, _)| k.to_str().is_some_and(is_kept)) {
        env.env(k, v);
    }
    if let Some(shell) = launch.shell {
        env.env("SHELL", shell);
    }
    let shell = env.get_shell();
    let own = crate::own_program().ok().filter(|p| p.parent().is_some());
    let (mut cmd, name) = match (launch.start, &own) {
        (Start::Command(command), _) if !command.is_empty() => {
            let (shell, line) = exec_line(&shell, command);
            let mut cmd = CommandBuilder::new(shell);
            cmd.args(["-l", "-c", &line]);
            (cmd, base_name(&command[0]))
        }
        (Start::InShell(command), _) if !command.is_empty() => {
            let words = in_shell(&shell, command, launch.scripts, |n| env.get_env(n).map(Into::into));
            let mut cmd = CommandBuilder::new(&words[0]);
            cmd.args(&words[1..]);
            (cmd, base_name(&command[0]))
        }
        (Start::Offer(command), Some(own)) if !command.is_empty() => {
            let mut cmd = CommandBuilder::new(own);
            cmd.args(["offer", "--"]);
            cmd.args(command);
            (cmd, base_name(&command[0]))
        }
        _ => (CommandBuilder::new_default_prog(), base_name(&shell)),
    };
    cmd.env_clear();
    for (k, v) in env.iter_full_env_as_str() {
        cmd.env(k, v);
    }
    // An app started from the Finder has no locale, and without one programs fall back to ASCII.
    if ["LANG", "LC_ALL", "LC_CTYPE"].iter().all(|n| cmd.get_env(n).is_none()) {
        cmd.env("LANG", if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" });
    }
    cmd.env("SHELL", &shell);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "ottertty");
    cmd.env("TERM_PROGRAM_VERSION", crate::VERSION);
    for (k, v) in launch.env {
        cmd.env(k, v);
    }
    if let Some(scripts) = launch.scripts {
        match launch.start {
            Start::Shell => {
                let var = |n: &str| cmd.get_env(n).map(OsString::from);
                if let Some(i) = integrate(&shell, scripts, var) {
                    if i.args != ["-l"] {
                        // The default program starts a login shell without any arguments.
                        let mut with = CommandBuilder::new(&shell);
                        with.args(i.args);
                        with.env_clear();
                        for (k, v) in cmd.iter_full_env_as_str() {
                            with.env(k, v);
                        }
                        cmd = with;
                    }
                    for (k, v) in i.env {
                        cmd.env(k, v);
                    }
                }
            }
            Start::Offer(_) => cmd.env(SCRIPTS_ENV, scripts),
            _ => {}
        }
    }
    cmd.env("OTTERTTY_PANE", launch.pane);
    cmd.env("OTTERTTY_SOCKET", launch.socket);
    // What root runs is not started again.
    if !crate::process::is_root() {
        cmd.env("OSC7577_TOKEN", launch.token);
    }
    // For agents and their hooks: this program, without having to be installed anywhere.
    if let Some(own) = own {
        cmd.env("OTTERTTY_BIN", &own);
        let path = cmd.get_env("PATH").map(ToOwned::to_owned).unwrap_or_default();
        let own = own.parent().expect("checked").to_path_buf();
        if !std::env::split_paths(&path).any(|p| p == own)
            && let Ok(all) = std::env::join_paths(std::env::split_paths(&path).chain([own]))
        {
            cmd.env("PATH", all);
        }
    }
    cmd.cwd(launch.directory);
    (cmd, name)
}

/// The last word of such a command, by which it is known.
const TYPED: &str = "ottertty: typed";

/// A command that runs a line the user typed, in their shell with their aliases.
pub fn typed(shell: Option<&str>, line: &str) -> Vec<String> {
    let own = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or("/bin/sh".into());
    [shell.unwrap_or(&own), "-l", "-i", "-c", line, TYPED].map(String::from).to_vec()
}

/// The line in a command that [`typed`] made.
pub fn typed_line(command: &[String]) -> Option<&str> {
    match command {
        [_, l, i, c, line, mark] if [l, i, c] == ["-l", "-i", "-c"] && mark == TYPED => Some(line),
        _ => None,
    }
}

/// What an offer that was declined becomes.
pub fn login_shell(shell: &str, scripts: Option<&Path>) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), stay(shell, scripts, |n| std::env::var_os(n))]
}

fn base_name(program: &str) -> String {
    program.rsplit('/').next().unwrap_or(program).to_owned()
}

/// A command line that runs `command` as a job of the user's login shell, which stays afterwards.
/// The words are passed as arguments and never become shell code.
pub fn in_shell(
    shell: &str,
    command: &[String],
    scripts: Option<&Path>,
    var: impl Fn(&str) -> Option<OsString>,
) -> Vec<String> {
    // The trap keeps the shell alive when Ctrl+C ends the program; the program itself doesn't get it.
    // It stays until the next shell replaces this one, or a second Ctrl+C would close the pane.
    let run = format!(r#"trap : INT; command "$@"; {}"#, stay(shell, scripts, var));
    let start: &[&str] = match base_name(shell).as_str() {
        "sh" | "bash" | "zsh" | "dash" | "ksh" => &[shell, "-l", "-i", "-c", &run, shell],
        // Reads its own startup files, then leaves the rest to sh.
        "fish" => &[shell, "-l", "-c", "exec /bin/sh -c $argv", &run, shell],
        _ => &["/bin/sh", "-l", "-c", &run, shell],
    };
    start.iter().map(ToString::to_string).chain(command.iter().cloned()).collect()
}

/// The shell to use and a line that replaces it with the command. A login shell runs it, so `PATH`
/// from the user's profile applies.
fn exec_line(shell: &str, command: &[String]) -> (String, String) {
    let (shell, quote): (&str, fn(&str) -> String) = match base_name(shell).as_str() {
        "sh" | "bash" | "zsh" | "dash" | "ksh" => (shell, quote_sh),
        "fish" => (shell, quote_fish),
        _ => ("/bin/sh", quote_sh),
    };
    let words: Vec<_> = command.iter().map(|w| quote(w)).collect();
    (shell.to_owned(), format!("exec {}", words.join(" ")))
}

fn quote_sh(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn quote_fish(word: &str) -> String {
    format!("'{}'", word.replace('\\', r"\\").replace('\'', r"\'"))
}

/// Quotes `word` so that `shell` reads it as a single word. Used to build a command line for a
/// pane's shell.
pub fn quote(shell: &str, word: &str) -> String {
    match base_name(shell).as_str() {
        "fish" => quote_fish(word),
        _ => quote_sh(word),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn real_shells_get_the_words_back() {
        let words = ["", "a b", "it's", r"back\slash\\", "$HOME `id` !x", "*", "\"q\"", "привет\nnew", r"\'", "-n"];
        let mut command = vec!["/usr/bin/printf".to_owned(), "<%s>".to_owned()];
        command.extend(words.map(String::from));
        let want: String = words.iter().map(|w| format!("<{w}>")).collect();
        let mut tried = 0;
        for shell in ["/bin/sh", "/bin/bash", "/bin/zsh", "/bin/dash", "/opt/homebrew/bin/fish", "/usr/bin/fish"] {
            if !Path::new(shell).exists() {
                continue;
            }
            let (program, line) = exec_line(shell, &command);
            let out = Command::new(&program).args(["-c", &line]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{shell}: {line}");
            tried += 1;
        }
        assert!(tried > 0);
    }

    #[test]
    fn unknown_shells_are_replaced() {
        assert_eq!(exec_line("/opt/bin/nu", &["ls".into()]), ("/bin/sh".into(), "exec 'ls'".into()));
    }

    #[test]
    fn foreign_variables_do_not_leak() {
        let base = [("HOME", "/h"), ("PATH", "/bin"), ("LC_ALL", "C"), ("CLAUDECODE", "1"), ("TERM_PROGRAM", "Rex")];
        let env =
            BTreeMap::from([("MINE".to_owned(), "yes".to_owned()), ("OTTERTTY_PANE".to_owned(), "fake".to_owned())]);
        let launch = Launch {
            start: Start::Shell,
            directory: "/".as_ref(),
            env: &env,
            pane: "p_1",
            socket: "/s".as_ref(),
            token: "t",
            scripts: None,
            shell: None,
        };
        let (cmd, _) = build(&launch, base.iter().map(|(k, v)| (k.into(), v.into())));
        let get = |k: &str| cmd.get_env(k).and_then(|v| v.to_str());
        assert_eq!((get("HOME"), get("LC_ALL"), get("MINE")), (Some("/h"), Some("C"), Some("yes")));
        assert_eq!(
            (get("CLAUDECODE"), get("TERM_PROGRAM"), get("OTTERTTY_PANE")),
            (None, Some("ottertty"), Some("p_1"))
        );
        let (cmd, name) =
            build(&Launch { shell: Some("/bin/sh"), ..launch }, base.iter().map(|(k, v)| (k.into(), v.into())));
        assert_eq!((cmd.get_env("SHELL").and_then(|v| v.to_str()), name.as_str()), (Some("/bin/sh"), "sh"));
    }

    #[test]
    fn shells_are_found_by_path_or_name() {
        assert_eq!(find_shell("/bin/sh").as_deref(), Some("/bin/sh"));
        assert!(find_shell("sh").is_some_and(|p| p.ends_with("/sh")));
        for wrong in ["", "/", "/bin/no-such-shell", "no-such-shell", "./sh"] {
            assert_eq!(find_shell(wrong), None, "{wrong}");
        }
    }
}
