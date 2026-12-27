//! `ottertty skill` and `ottertty hook`.
use crate::{Failure, Result, args, print, print_json};
use ottertty_agents::{Agent, Change, GUIDE, Homes, State};
use ottertty_client::{Client, Error};
use ottertty_proto::api::{Call, Empty, ReportResumeParams, Target};
use serde_json::json;
use std::{
    io::{self, IsTerminal, Read},
    path::Path,
};

pub fn skill(command: args::Skill, json: bool) -> Result {
    let homes = Homes::from_env().map_err(Error::Other)?;
    match command {
        args::Skill::Show => print(GUIDE.as_bytes()),
        args::Skill::Status => {
            let mut all = serde_json::Map::new();
            let mut text = String::new();
            for agent in Agent::ALL {
                let state = match ottertty_agents::state(&homes, agent) {
                    _ if !homes.has(agent) => "agent not found".into(),
                    Ok(State::Installed) => "installed".into(),
                    Ok(State::Partly) => "incomplete or outdated; run: ottertty skill setup".into(),
                    Ok(State::Missing) => "not installed".into(),
                    Err(e) => format!("unknown: {e:#}"),
                };
                text += &format!("{:<28} {state}\n", agent.title());
                all.insert(agent.name().into(), state.into());
            }
            if json { print_json(&all) } else { print(text.as_bytes()) }
        }
        args::Skill::Setup(a) => change(&homes, a, json, true),
        args::Skill::Remove(a) => change(&homes, a, json, false),
    }
}

fn change(homes: &Homes, args: args::Agents, json: bool, setup: bool) -> Result {
    let agents: Vec<Agent> = if args.agent.is_empty() {
        Agent::ALL.into_iter().filter(|a| homes.has(*a)).collect()
    } else {
        args.agent.into_iter().map(Into::into).collect()
    };
    if agents.is_empty() {
        return Err(Failure::Usage("found no agent; name one with --agent".into()));
    }
    // All are planned before any file changes, so a problem with one leaves everything as it was.
    let plan = |a: &Agent| {
        if setup { ottertty_agents::plan_setup(homes, *a) } else { ottertty_agents::plan_remove(homes, *a) }
    };
    let mut plans: Vec<(Agent, Vec<Change>)> = vec![];
    for agent in agents {
        let mut changes = plan(&agent).map_err(Error::Other)?;
        // Codex and others share the skill.
        changes.retain(|c| !plans.iter().any(|(_, old)| old.contains(c)));
        plans.push((agent, changes));
    }
    let mut text = String::new();
    let mut files = vec![];
    for (agent, changes) in &plans {
        if !args.dry_run {
            ottertty_agents::apply(changes).map_err(Error::Other)?;
        }
        if changes.is_empty() {
            text += &format!("{}: nothing to do\n", agent.title());
        }
        for Change { path, before, after } in changes {
            let what = match (before, after) {
                (_, None) => "delete",
                (None, _) => "create",
                _ => "change",
            };
            let path = path.display();
            text += &format!("{}: {}{what} {path}\n", agent.title(), if args.dry_run { "would " } else { "" });
            files.push(json!({"agent": agent.name(), "action": what, "path": path.to_string()}));
        }
        if setup && *agent == Agent::Codex && changes.iter().any(|c| c.path.ends_with("hooks.json")) {
            text += "Codex runs the new hook only after you trust it: open /hooks in Codex.\n";
        }
    }
    if json {
        return print_json(&json!({"dry_run": args.dry_run, "files": files}));
    }
    print(text.as_bytes())
}

/// Runs when an agent's session starts. Tells the agent where it runs: what this prints becomes
/// part of its context. Tells the server how to continue the session after a restart.
pub fn hook(socket: &Path) -> Result {
    let Some(pane) = std::env::var("OTTERTTY_PANE").ok().filter(|p| !p.is_empty()) else { return Ok(()) };
    let mut input = String::new();
    if !io::stdin().is_terminal() {
        let _ = io::stdin().take(1 << 20).read_to_string(&mut input);
    }
    if let Some((command, directory)) = resume(&input, |name| std::env::var(name).ok()) {
        let target = Target { pane: Some(pane.clone()), session: None };
        let params = ReportResumeParams { target, command, directory, caller: std::process::id() as i32 };
        // An agent that can't be resumed still works, so nobody needs to hear about it.
        let _ = Client::connect(socket).and_then(|mut c| c.call::<Empty>(Call::PaneReportResume(params)));
    }
    let text = format!(
        "This session runs in ottertty, a terminal multiplexer, in pane {pane}. The user watches work in its panes, \
         so run these there and not hidden in your own shell:\n\
         - Tests, builds, installs and whatever may take over 20 seconds: `\"$OTTERTTY_BIN\" run --wait -- COMMAND`. \
         It opens a pane, prints the output, returns the exit code and closes the pane. Use your \
         shell tool's background mode for long ones: if that tool stops waiting, COMMAND goes on in its pane.\n\
         - Servers and watchers: `\"$OTTERTTY_BIN\" split right --keep-open -- COMMAND`. It prints the new pane's ID.\n\
         Quick commands stay in your own shell. To read or control other panes, or work with other agents, first run \
         `\"$OTTERTTY_BIN\" skill show`.\n"
    );
    print(text.as_bytes())
}

/// The command that continues the session a hook was called for, and where to run it.
fn resume(input: &str, env: impl Fn(&str) -> Option<String>) -> Option<(Vec<String>, String)> {
    let input: serde_json::Value = serde_json::from_str(input).ok()?;
    let text = |key: &str| input[key].as_str().filter(|s| !s.is_empty());
    let id = text("session_id").filter(|id| ottertty_server::is_uuid(id))?;
    // Codex names its files rollout-<date>-<id>.jsonl, Claude Code <id>.jsonl.
    let file = text("transcript_path")?.rsplit('/').next()?;
    let (words, home) = if file.starts_with("rollout-") {
        (["codex", "resume", id], "CODEX_HOME")
    } else if file.strip_suffix(".jsonl") == Some(id) {
        (["claude", "--resume", id], "CLAUDE_CONFIG_DIR")
    } else {
        return None;
    };
    // The session is only found in the same profile. This longer command isn't trusted by itself.
    let profile = env(home).filter(|v| !v.is_empty()).map(|v| ["env".to_owned(), format!("{home}={v}")]);
    let command = profile.into_iter().flatten().chain(words.map(String::from)).collect();
    Some((command, text("cwd")?.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::resume;

    const ID: &str = "01a2a85f-6abe-75b1-88e5-99b4a3553afd";

    #[test]
    fn sessions_are_recognized() {
        let input = |file: &str| format!(r#"{{"session_id":"{ID}","transcript_path":"/h/{file}","cwd":"/w"}}"#);
        let line = |input: &str, env: &str| {
            let env = env.to_owned();
            resume(input, move |n| (n == "CLAUDE_CONFIG_DIR").then(|| env.clone()))
                .map(|(c, d)| c.join(" ") + " in " + &d)
        };
        let claude = input(&format!("{ID}.jsonl"));
        assert_eq!(line(&claude, "").unwrap(), format!("claude --resume {ID} in /w"));
        assert_eq!(line(&claude, "/c").unwrap(), format!("env CLAUDE_CONFIG_DIR=/c claude --resume {ID} in /w"));
        let codex = input(&format!("rollout-2026-12-24T22-05-55-{ID}.jsonl"));
        assert_eq!(line(&codex, "/c").unwrap(), format!("codex resume {ID} in /w"));
        for other in ["", "{}", "[]", &input("x.jsonl"), &claude.replace(ID, "--help")] {
            assert_eq!(line(other, ""), None, "{other}");
        }
    }
}
