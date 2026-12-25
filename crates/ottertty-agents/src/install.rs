//! Adds our hooks and skill to the settings of agents, and removes them again. Changes are
//! planned first, so that they can be shown without being made.
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

/// In every file that is ours, so that nothing else is ever replaced or removed.
const MARK: &str = "Installed by \"ottertty skill setup\"";
/// In every hook that is ours.
const HOOK_MARK: &str = "\"$OTTERTTY_BIN\" hook";
const EVENT: &str = "SessionStart";
/// The same text in every version: Codex wants each new one to be trusted again.
/// Outside ottertty it ends at once, and it never fails.
const COMMAND: &str = r#"/bin/sh -c '[ -z "$OTTERTTY_BIN" ] || "$OTTERTTY_BIN" hook 2>/dev/null || true'"#;
const SKILL: &str = include_str!("skill.md");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    /// Those that read `~/.agents/skills` and have no hooks we know.
    Others,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Others];

    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Others => "others",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Others => "OpenCode, omp, Pi and others",
        }
    }
}

/// Where the agents keep their settings.
#[derive(Clone, Debug)]
pub struct Homes {
    pub claude: PathBuf,
    pub codex: PathBuf,
    /// Codex and others look for the user's skills here.
    pub agents: PathBuf,
    /// The folders of [`Agent::Others`].
    pub others: Vec<PathBuf>,
}

impl Homes {
    pub fn from_env() -> Result<Self> {
        let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = set("HOME").context("HOME is not set")?;
        Ok(Homes {
            claude: set("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
            codex: set("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            agents: home.join(".agents"),
            others: [".config/opencode", ".omp", ".pi"].map(|d| home.join(d)).into(),
        })
    }

    /// Whether the agent has been used here.
    pub fn has(&self, agent: Agent) -> bool {
        match agent {
            Agent::Claude => self.claude.is_dir(),
            Agent::Codex => self.codex.is_dir(),
            Agent::Others => self.others.iter().any(|d| d.is_dir()),
        }
    }

    fn hooks(&self, agent: Agent) -> Option<PathBuf> {
        match agent {
            Agent::Claude => Some(self.claude.join("settings.json")),
            Agent::Codex => Some(self.codex.join("hooks.json")),
            Agent::Others => None,
        }
    }

    fn skill(&self, agent: Agent) -> PathBuf {
        let home = match agent {
            Agent::Claude => &self.claude,
            Agent::Codex | Agent::Others => &self.agents,
        };
        home.join("skills/ottertty/SKILL.md")
    }
}

/// One file to write, or to delete if `after` is None.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Installed,
    /// Some parts are missing or from another version.
    Partly,
    Missing,
}

pub fn state(homes: &Homes, agent: Agent) -> Result<State> {
    Ok(if plan_setup(homes, agent)?.is_empty() {
        State::Installed
    } else if plan_remove(homes, agent)?.is_empty() {
        State::Missing
    } else {
        State::Partly
    })
}

/// The agents that are used here but still lack our parts, in the order of [`Agent::ALL`], so
/// that the window can offer them the skill. One whose settings can't be read is left alone.
pub fn without_skill(homes: &Homes) -> Vec<Agent> {
    Agent::ALL
        .into_iter()
        .filter(|agent| homes.has(*agent))
        .filter(|agent| matches!(state(homes, *agent), Ok(State::Missing)))
        .collect()
}

pub fn plan_setup(homes: &Homes, agent: Agent) -> Result<Vec<Change>> {
    let skill = read_skill(&homes.skill(agent))?;
    let entry = json!({"hooks": [{"type": "command", "command": COMMAND, "timeout": 5}]});
    let hooks = edit_hooks(homes.hooks(agent), |all| {
        // From a version that used other events.
        all.retain(|event, groups| event == EVENT || !drop_ours(groups));
        let groups = all.entry(EVENT).or_insert_with(|| json!([]));
        let groups = groups.as_array_mut().with_context(|| format!("hooks.{EVENT} is not a list"))?;
        // One that is right already keeps its place.
        if groups.iter().filter(|g| is_ours(g)).collect::<Vec<_>>() != [&entry] {
            remove_ours(groups);
            groups.push(entry);
        }
        Ok(())
    })?;
    let skill = Change { path: homes.skill(agent), before: skill, after: Some(SKILL.into()) };
    Ok([Some(skill), hooks].into_iter().flatten().filter(|c| c.before != c.after).collect())
}

pub fn plan_remove(homes: &Homes, agent: Agent) -> Result<Vec<Change>> {
    let path = homes.skill(agent);
    // A skill of the same name that isn't ours stays.
    let before = read_skill(&path).unwrap_or(None);
    let hooks = edit_hooks(homes.hooks(agent), |all| {
        all.retain(|_, groups| !drop_ours(groups));
        Ok(())
    })?;
    Ok([Some(Change { path, before, after: None }), hooks]
        .into_iter()
        .flatten()
        .filter(|c| c.before != c.after)
        .collect())
}

pub fn apply(changes: &[Change]) -> Result<()> {
    for c in changes {
        let done = match &c.after {
            Some(text) => write(&c.path, text, c.before.as_deref()),
            None => delete(&c.path),
        };
        done.with_context(|| format!("can't change {}", c.path.display()))?;
    }
    Ok(())
}

fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("can't read {}", path.display())),
    }
}

fn read_skill(path: &Path) -> Result<Option<String>> {
    let text = read(path)?;
    if text.as_ref().is_some_and(|t| !t.contains(MARK)) {
        bail!("{} exists and isn't ours", path.display());
    }
    Ok(text)
}

/// Plans a change of the table `hooks` in a settings file. Everything else keeps its value and place.
fn edit_hooks(
    path: Option<PathBuf>,
    edit: impl FnOnce(&mut Map<String, Value>) -> Result<()>,
) -> Result<Option<Change>> {
    let Some(path) = path else { return Ok(None) };
    let path = path.as_path();
    let before = read(path)?;
    let text = before.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or("{}");
    let bad = || format!("{} was left alone", path.display());
    let old: Value = serde_json::from_str(text).with_context(bad)?;
    let mut new = old.clone();
    let root = new.as_object_mut().context("expected a JSON object").with_context(bad)?;
    let mut hooks = match root.get("hooks") {
        None => Map::new(),
        Some(Value::Object(h)) => h.clone(),
        Some(_) => return Err(anyhow::anyhow!("\"hooks\" is not an object")).with_context(bad),
    };
    edit(&mut hooks).with_context(bad)?;
    if hooks.is_empty() {
        // Not `remove`, which would move the last key here.
        root.shift_remove("hooks");
    } else {
        root.insert("hooks".into(), hooks.into());
    }
    // An untouched file also keeps its formatting, and one that was only ours goes.
    let after =
        if new == old || (before.is_none() && new == json!({})) { before.clone() } else { Some(format(&new, text)?) };
    Ok(Some(Change { path: path.into(), before, after }))
}

/// Indented like the file was.
fn format(value: &Value, like: &str) -> Result<String> {
    use serde::Serialize;
    let indent = like.lines().find_map(|l| {
        let spaces = &l[..l.len() - l.trim_start().len()];
        (!spaces.is_empty()).then_some(spaces)
    });
    let mut out = vec![];
    let style = serde_json::ser::PrettyFormatter::with_indent(indent.unwrap_or("  ").as_bytes());
    value.serialize(&mut serde_json::Serializer::with_formatter(&mut out, style))?;
    out.push(b'\n');
    Ok(String::from_utf8(out)?)
}

fn is_ours(group: &Value) -> bool {
    let hooks = group["hooks"].as_array().into_iter().flatten();
    hooks.into_iter().any(|h| h["command"].as_str().is_some_and(|c| c.contains(HOOK_MARK)))
}

/// Takes our hooks out of the groups, also from a group that someone has added others to.
fn remove_ours(groups: &mut Vec<Value>) {
    groups.retain_mut(|group| {
        if !is_ours(group) {
            return true;
        }
        let Some(hooks) = group["hooks"].as_array_mut() else { return true };
        hooks.retain(|h| !h["command"].as_str().is_some_and(|c| c.contains(HOOK_MARK)));
        !hooks.is_empty()
    });
}

/// Removes our hooks from an event. Returns whether nothing is left of it because of that.
fn drop_ours(groups: &mut Value) -> bool {
    let Some(groups) = groups.as_array_mut() else { return false };
    let had = groups.iter().any(is_ours);
    remove_ours(groups);
    had && groups.is_empty()
}

/// Replaces a file in one step. The old one stays beside it as a backup.
fn write(path: &Path, text: &str, before: Option<&str>) -> Result<()> {
    // Settings are often links into a folder with all of someone's settings.
    let path = &path.canonicalize().unwrap_or_else(|_| path.into());
    let dir = path.parent().context("no folder")?;
    fs::create_dir_all(dir)?;
    // Someone else, such as the agent, may have changed it since the plan.
    if read(path)?.as_deref() != before {
        bail!("it has just been changed by another program; try again");
    }
    let name = path.file_name().context("no name")?.to_string_lossy();
    let new = dir.join(format!(".{name}.ottertty-{}", std::process::id()));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&new)?;
    let done = (|| {
        file.write_all(text.as_bytes())?;
        if let Some(before) = before.filter(|b| !b.contains(MARK)) {
            file.set_permissions(fs::metadata(path)?.permissions())?;
            let backup = dir.join(format!("{name}.ottertty-backup"));
            fs::write(&backup, before)?;
            fs::set_permissions(&backup, fs::metadata(path)?.permissions())?;
        }
        file.sync_all()?;
        fs::rename(&new, path)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    Ok(done?)
}

/// Deletes one of our own files, and its folder if nothing else is in it.
fn delete(path: &Path) -> Result<()> {
    fs::remove_file(path)?;
    if let Some(dir) = path.parent() {
        let _ = fs::remove_dir(dir);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn those_without_the_skill_are_used_here_and_lack_it() {
        let t = Temp::new("without");
        assert_eq!(without_skill(&t.homes()), []);
        t.put(".claude/settings.json", "{}");
        t.put(".codex/hooks.json", "{}");
        assert_eq!(without_skill(&t.homes()), [Agent::Claude, Agent::Codex]);
        apply(&plan_setup(&t.homes(), Agent::Claude).unwrap()).unwrap();
        assert_eq!(without_skill(&t.homes()), [Agent::Codex]);
        // One whose settings can't be read is left alone.
        t.put(".codex/hooks.json", "not json");
        assert_eq!(without_skill(&t.homes()), []);
    }

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ottertty-agents-{}-{name}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Temp(dir)
        }

        fn homes(&self) -> Homes {
            let at = |n| self.0.join(n);
            Homes { claude: at(".claude"), codex: at(".codex"), agents: at(".agents"), others: vec![at(".omp")] }
        }

        fn put(&self, path: &str, text: &str) -> PathBuf {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const OTHERS: &str = r#"{
    "zeta": 1,
    "hooks": {
        "Stop": [
            {
                "matcher": "",
                "hooks": [
                    {
                        "type": "command",
                        "command": "say done"
                    }
                ]
            }
        ],
        "SessionStart": [
            {
                "hooks": [
                    {
                        "type": "command",
                        "command": "/bin/sh -c 'rex __internal session-start --agent claude || true'"
                    }
                ]
            }
        ]
    },
    "alpha": {
        "b": 1.5,
        "a": "ё"
    }
}
"#;

    #[test]
    fn setup_adds_and_remove_restores() {
        let t = Temp::new("both");
        let homes = t.homes();
        let settings = t.put(".claude/settings.json", OTHERS);
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
        for agent in [Agent::Claude, Agent::Codex] {
            assert_eq!(state(&homes, agent).unwrap(), State::Missing);
            apply(&plan_setup(&homes, agent).unwrap()).unwrap();
            assert_eq!(state(&homes, agent).unwrap(), State::Installed);
            // A second time there is nothing to do.
            assert_eq!(plan_setup(&homes, agent).unwrap(), []);
        }
        let text = fs::read_to_string(&settings).unwrap();
        let now: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(now["hooks"]["Stop"][0]["hooks"][0]["command"], "say done");
        assert_eq!(now["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
        assert!(text.starts_with("{\n    \"zeta\": 1,"), "{text}");
        assert_eq!(fs::metadata(&settings).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(settings.with_file_name("settings.json.ottertty-backup")).unwrap(), OTHERS);
        assert!(t.0.join(".agents/skills/ottertty/SKILL.md").exists() && t.0.join(".codex/hooks.json").exists());

        assert_eq!(state(&homes, Agent::Others).unwrap(), State::Installed);
        for agent in Agent::ALL {
            apply(&plan_remove(&homes, agent).unwrap()).unwrap();
            assert_eq!(state(&homes, agent).unwrap(), State::Missing);
        }
        assert_eq!(fs::read_to_string(&settings).unwrap(), OTHERS);
        assert!(!t.0.join(".claude/skills/ottertty").exists());
    }

    #[test]
    fn links_stay_links() {
        let t = Temp::new("links");
        let real = t.put("dotfiles/claude.json", "{}");
        fs::create_dir(t.0.join(".claude")).unwrap();
        let link = t.0.join(".claude/settings.json");
        symlink(&real, &link).unwrap();
        apply(&plan_setup(&t.homes(), Agent::Claude).unwrap()).unwrap();
        assert!(link.is_symlink() && fs::read_to_string(&real).unwrap().contains("OTTERTTY_BIN"));
    }

    #[test]
    fn what_is_not_understood_is_left_alone() {
        let t = Temp::new("bad");
        let homes = t.homes();
        for text in ["{ // comment\n}", "[]", r#"{"hooks": 1}"#, r#"{"hooks": {"SessionStart": 1}}"#] {
            let path = t.put(".claude/settings.json", text);
            assert!(plan_setup(&homes, Agent::Claude).is_err(), "{text}");
            assert_eq!(fs::read_to_string(path).unwrap(), text);
        }
        t.put(".claude/settings.json", "{}");
        let skill = t.put(".claude/skills/ottertty/SKILL.md", "someone's own");
        assert!(plan_setup(&homes, Agent::Claude).is_err());
        assert_eq!(plan_remove(&homes, Agent::Claude).unwrap(), []);
        assert!(skill.exists());
    }

    #[test]
    fn a_file_changed_meanwhile_is_not_overwritten() {
        let t = Temp::new("race");
        let path = t.put(".claude/settings.json", "{}");
        let plan = plan_setup(&t.homes(), Agent::Claude).unwrap();
        fs::write(&path, r#"{"new": 1}"#).unwrap();
        assert!(apply(&plan).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), r#"{"new": 1}"#);
    }

    #[test]
    fn old_hooks_are_replaced() {
        let t = Temp::new("old");
        let old = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"x"},{"type":"command","command":"\"$OTTERTTY_BIN\" hook old"}]}],"Gone":[{"hooks":[{"type":"command","command":"\"$OTTERTTY_BIN\" hook old"}]}]}}"#;
        let path = t.put(".codex/hooks.json", old);
        assert_eq!(state(&t.homes(), Agent::Codex).unwrap(), State::Partly);
        apply(&plan_setup(&t.homes(), Agent::Codex).unwrap()).unwrap();
        let now: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(now["hooks"]["Stop"][0]["hooks"], json!([{"type": "command", "command": "x"}]));
        assert_eq!(now["hooks"]["SessionStart"][0]["hooks"][0]["command"], COMMAND);
        assert!(now["hooks"].get("Gone").is_none());
    }
}
