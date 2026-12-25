//! The greeting of the first window: where everything is, and an offer to teach the agents.

use ottertty_agents::Agent;
use std::path::Path;

/// The line that offers to teach the agents, or None when there is no agent to teach.
pub fn offer(agents: &[Agent]) -> Option<String> {
    let titles: Vec<_> = agents.iter().map(|a| a.title()).collect();
    let (last, rest) = titles.split_last()?;
    // Two names join with "and"; a longer list only takes commas, since one title may hold
    // a list of its own.
    let names = match rest {
        [] => (*last).to_string(),
        [one] => format!("{one} and {last}"),
        _ => titles.join(", "),
    };
    // The others are many even alone, and several agents are many too.
    let whose = if agents.len() > 1 || agents.contains(&Agent::Others) { "their" } else { "its" };
    let what =
        if agents.iter().any(|a| matches!(a, Agent::Claude | Agent::Codex)) { "a skill and a hook" } else { "a skill" };
    Some(format!("{names} can learn to work with ottertty: {what} in {whose} settings."))
}

/// Whether the first window should greet the user, which is until [`remember`] has run.
pub fn is_due(file: &Path) -> bool {
    !file.exists()
}

/// Leaves the file behind, so that no window greets the user again.
pub fn remember(file: &Path) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ottertty_agents::Agent;

    #[test]
    fn it_names_the_agents_that_can_learn() {
        assert_eq!(offer(&[]), None);
        assert_eq!(
            offer(&[Agent::Claude]).unwrap(),
            "Claude Code can learn to work with ottertty: a skill and a hook in its settings."
        );
        assert_eq!(
            offer(&[Agent::Claude, Agent::Codex]).unwrap(),
            "Claude Code and Codex can learn to work with ottertty: a skill and a hook in their settings."
        );
        // The others get no hook.
        assert_eq!(
            offer(&[Agent::Others]).unwrap(),
            "OpenCode, omp, Pi and others can learn to work with ottertty: a skill in their settings."
        );
        assert_eq!(
            offer(&Agent::ALL).unwrap(),
            "Claude Code, Codex, OpenCode, omp, Pi and others can learn to work with ottertty: a skill and a hook in their settings."
        );
    }

    #[test]
    fn it_greets_once() {
        let dir = std::env::temp_dir().join(format!("ottertty-welcome-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("s.welcomed");
        assert!(is_due(&file));
        remember(&file).unwrap();
        assert!(!is_due(&file));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
