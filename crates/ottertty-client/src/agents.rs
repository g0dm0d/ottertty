//! Coding agents that can be started from the window.

use mlua::{Lua, Table, Value};
use ottertty_proto::api::TrustWord;
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::{LazyLock, mpsc},
    thread,
    time::Duration,
};

/// An agent that can be started from the window: its name, and the command that starts it.
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub name: String,
    pub command: Vec<String>,
    /// Which command continues a conversation, and so may start by itself after a restart.
    pub resume: Option<Vec<TrustWord>>,
}

/// The agents we know about, in the order the window shows them.
pub fn known() -> Vec<Agent> {
    static KNOWN: LazyLock<Vec<Agent>> = LazyLock::new(|| read().expect("agents.lua is part of the program"));
    KNOWN.clone()
}

fn read() -> mlua::Result<Vec<Agent>> {
    let lua = Lua::new();
    let (o, uuid, any) = (lua.create_table()?, lua.create_table()?, lua.create_table()?);
    o.set("uuid", &uuid)?;
    o.set("any", &any)?;
    let all: Vec<Table> = lua.load(include_str!("agents.lua")).set_name("=agents.lua").call(o)?;
    let agent = |t: Table| {
        let resume: Option<Vec<Value>> = t.get("resume")?;
        let resume = resume.map(|words| {
            rule(&words, &uuid, &any).ok_or_else(|| mlua::Error::runtime("resume: expected a program's name first"))
        });
        Ok(Agent { name: t.get("name")?, command: t.get("command")?, resume: resume.transpose()? })
    };
    all.into_iter().map(agent).collect()
}

/// The rule that some words in Lua stand for. It has to name its program.
pub(crate) fn rule(words: &[Value], uuid: &Table, any: &Table) -> Option<Vec<TrustWord>> {
    let word = |w: &Value| match w {
        Value::String(text) => Some(TrustWord::Is(text.to_string_lossy())),
        Value::Table(t) if t == uuid => Some(TrustWord::Uuid),
        Value::Table(t) if t == any => Some(TrustWord::Any),
        _ => None,
    };
    let rule = words.iter().map(word).collect::<Option<Vec<_>>>()?;
    matches!(rule.first(), Some(TrustWord::Is(p)) if !p.is_empty()).then_some(rule)
}

/// The agents whose program the user's login shell finds, in the same order. An app started from
/// the Finder has a short PATH, so the shell is asked once for all. When the shell cannot be asked,
/// or does not answer in time, all agents are returned: better one that fails than none.
pub fn installed(shell: &str, agents: Vec<Agent>) -> Vec<Agent> {
    let Some(found) = probe(shell, &agents) else { return agents };
    agents.into_iter().filter(|a| found.iter().any(|p| Some(p.as_str()) == program(a))).collect()
}

/// The program that starts an agent, when it has one.
fn program(agent: &Agent) -> Option<&str> {
    agent.command.first().map(String::as_str)
}

/// The shells that take the same `-l -i -c` line. The others are asked through /bin/sh.
fn is_sh(shell: &str) -> bool {
    matches!(shell.rsplit('/').next(), Some("sh" | "bash" | "zsh" | "dash" | "ksh"))
}

/// Prints a marked line for every argument whose program the shell finds. The names arrive as
/// arguments and never become code; all other output is ignored, since profiles print things.
/// The marker must agree with `MARK`.
const SCRIPT: &str = r#"
for name in "$@"
do
  if command -v "$name" >/dev/null 2>&1
  then
    printf 'ottertty-agent-found %s\n' "$name"
  fi
done
"#;

/// A line that starts with this is what a found program printed; the rest is its name.
const MARK: &str = "ottertty-agent-found ";

/// Asks the login shell which of the programs it finds. None when the shell is missing, exits
/// badly, or does not answer within five seconds; then every agent is kept.
fn probe(shell: &str, agents: &[Agent]) -> Option<Vec<String>> {
    let mut cmd = if is_sh(shell) {
        let mut cmd = Command::new(shell);
        cmd.args(["-l", "-i", "-c", SCRIPT]);
        cmd
    } else {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-l", "-c", SCRIPT]);
        cmd
    };
    // The empty word becomes `$0`, so every name lands in the script's `"$@"`.
    cmd.arg("").args(agents.iter().filter_map(program));
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        let _ = tx.send(bytes);
    });
    let Ok(bytes) = rx.recv_timeout(Duration::from_secs(5)) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    if !child.wait().is_ok_and(|status| status.success()) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).lines().filter_map(|l| l.strip_prefix(MARK)).map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Instant};

    /// A stand-in for a shell: a script that ends with `rest`.
    fn shell(name: &str, rest: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ottertty-agents-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for program in ["claude", "pi x"] {
            fs::write(dir.join(program), "#!/bin/sh\n").unwrap();
            fs::set_permissions(dir.join(program), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = dir.join("bash");
        fs::write(&path, format!("#!/bin/sh\nPATH=\"{}:/bin:/usr/bin\"\n{rest}\n", dir.display())).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn agent(name: &str, program: &str) -> Agent {
        Agent { name: name.into(), command: vec![program.into(), "--flag".into()], resume: None }
    }

    #[test]
    fn only_those_the_shell_finds() {
        // A profile that prints things, and then what a shell does with -l -i -c SCRIPT ARGS.
        let path = shell("find", "echo Welcome to codex; echo codex\nshift 3; s=$1; shift; eval \"$s\"");
        let all = vec![agent("X", "codex"), agent("Pi", "pi x"), agent("Claude Code", "claude"), agent("Y", "$(id)")];
        let found = installed(path.to_str().unwrap(), all);
        let names: Vec<_> = found.iter().map(|a| a.name.as_str()).collect();
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert_eq!(names, ["Pi", "Claude Code"]);
        assert_eq!(found[1].command, ["claude", "--flag"]);
    }

    /// A server that no window has talked to yet uses its own copy.
    #[test]
    fn the_server_trusts_the_same_agents() {
        let rules: Vec<_> = known().into_iter().filter_map(|a| a.resume).collect();
        assert_eq!(rules, ottertty_proto::api::RestoreSettings::default().trust);
    }

    #[test]
    fn a_shell_that_hangs_or_is_missing_hides_nothing() {
        let path = shell("hang", "exec sleep 100");
        let start = Instant::now();
        assert_eq!(installed(path.to_str().unwrap(), known()), known());
        assert!(start.elapsed().as_secs() < 8);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert_eq!(installed("/nonexistent/zsh", known()), known());
        assert_eq!(known().len(), 6);
    }
}
