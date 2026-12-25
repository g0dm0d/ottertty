//! What the sidebar shows: all sessions, and the programs in them that say how they are doing.

use crate::{inbox, sessions};
use ottertty_proto::api::{PaneInfo, SessionInfo, State, StatusInfo};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

/// One session in the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub name: String,
    /// The place in the theme's palette.
    pub color: usize,
    /// The directory of the focused pane, with `~` for the home directory.
    pub directory: String,
    pub tabs: usize,
    /// The most urgent one of its panes, except idle.
    pub state: Option<State>,
    pub agents: Vec<AgentRow>,
}

/// One pane with a status, under its session in the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentRow {
    pub pane: String,
    pub app: String,
    pub state: State,
    /// What the program says, or else its state in words. The sign shows the state already,
    /// and there is little room.
    pub text: String,
    pub age: String,
}

/// What the sidebar shows, in the order of the list. `since` says when a pane got its
/// present state; without an entry its age is empty. `places` are the colors, which differ
/// between neighbours over all computers.
pub fn rows(
    sessions: &[SessionInfo],
    since: &HashMap<String, Instant>,
    now: Instant,
    places: &HashMap<String, usize>,
) -> Vec<SessionRow> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    sessions
        .iter()
        .map(|s| SessionRow {
            id: s.id.clone(),
            name: sessions::name(s),
            color: places.get(&s.id).copied().unwrap_or_else(|| sessions::color(&s.id)),
            directory: focused(s).map_or_else(String::new, |p| sessions::shorten(&p.directory, home.as_deref())),
            tabs: s.tabs.len(),
            state: urgent(s),
            agents: agents(s, since, now),
        })
        .collect()
}

/// The pane the focused tab shows as focused.
fn focused(s: &SessionInfo) -> Option<&PaneInfo> {
    s.current().and_then(|t| t.panes.iter().find(|p| p.id == t.active_pane))
}

/// The most urgent state of the session's panes, except idle.
fn urgent(s: &SessionInfo) -> Option<State> {
    s.panes()
        .filter_map(|p| p.status.as_ref())
        .map(|status| status.state)
        .max_by_key(|state| inbox::urgency(*state))
        .filter(|state| *state != State::Idle)
}

/// One row for each pane with a status, in the order of tabs and panes.
fn agents(s: &SessionInfo, since: &HashMap<String, Instant>, now: Instant) -> Vec<AgentRow> {
    let mut out = vec![];
    for t in &s.tabs {
        for p in &t.panes {
            let Some(status) = &p.status else { continue };
            out.push(AgentRow {
                pane: p.id.clone(),
                app: inbox::app(p, status),
                state: status.state,
                text: brief(status),
                age: since.get(&p.id).map_or_else(String::new, |t| age(now - *t)),
            });
        }
    }
    out
}

fn brief(status: &StatusInfo) -> String {
    let said = [&status.message, &status.title].into_iter().find(|t| !t.is_empty());
    match (said, status.progress) {
        (Some(said), Some(p)) => format!("{p}% {said}"),
        (Some(said), None) => said.clone(),
        (None, _) => inbox::text(status),
    }
}

/// How long ago, in the shortest words that still tell.
pub fn age(d: Duration) -> String {
    let seconds = d.as_secs();
    if seconds < 10 {
        "now".into()
    } else if seconds < 60 {
        format!("{}0s", seconds / 10)
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3600)
    } else {
        format!("{}d", seconds / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ottertty_proto::api::{BlockedKind, LayoutInfo, TabInfo};

    fn pane(id: &str, directory: &str, status: Option<(State, &str)>) -> PaneInfo {
        let status = status.map(|(state, message)| StatusInfo {
            state,
            kind: (state == State::Blocked).then_some(BlockedKind::Permission),
            progress: None,
            id: String::new(),
            app: if message == "anonymous" { String::new() } else { "Claude Code".into() },
            title: String::new(),
            message: message.into(),
        });
        PaneInfo {
            id: id.into(),
            command: "claude".into(),
            directory: directory.into(),
            title: String::new(),
            cols: 80,
            rows: 24,
            exit: None,
            status,
            resume: None,
            shell: None,
        }
    }

    fn session(id: &str, tabs: Vec<Vec<PaneInfo>>) -> SessionInfo {
        let tab = |(i, panes): (usize, Vec<PaneInfo>)| TabInfo {
            id: format!("t_{i}"),
            label: None,
            layout: LayoutInfo::Pane { pane: panes[0].id.clone() },
            active_pane: panes[0].id.clone(),
            zoomed: false,
            floating: None,
            floats: vec![],
            panes,
        };
        let tabs = tabs.into_iter().enumerate().map(tab).collect();
        SessionInfo { id: id.into(), label: None, tabs, current_tab: "t_0".into(), used: 0 }
    }

    #[test]
    fn every_session_and_every_pane_with_a_status() {
        let now = Instant::now();
        let home = std::env::var("HOME").unwrap();
        let all = [
            session(
                "s_1",
                vec![
                    vec![pane("p_1", &format!("{home}/api"), None), pane("p_2", "/x", Some((State::Done, "ok")))],
                    vec![pane("p_3", "/y", Some((State::Blocked, "rm -r x")))],
                ],
            ),
            session("s_2", vec![vec![pane("p_4", "/z", Some((State::Idle, "anonymous")))]]),
            session("s_3", vec![vec![pane("p_5", "/", None)]]),
        ];
        let since = HashMap::from([("p_3".to_owned(), now - Duration::from_secs(185))]);
        let r = rows(&all, &since, now, &crate::sessions::colors(&all));
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].name.as_str(), r[0].directory.as_str(), r[0].tabs), ("api", "~/api", 2));
        assert_eq!((r[0].state, r[0].color), (Some(State::Blocked), crate::sessions::colors(&all)["s_1"]));
        let agent = |pane: &str, app: &str, state, text: &str, age: &str| AgentRow {
            pane: pane.into(),
            app: app.into(),
            state,
            text: text.into(),
            age: age.into(),
        };
        assert_eq!(
            r[0].agents,
            [
                agent("p_2", "Claude Code", State::Done, "ok", ""),
                agent("p_3", "Claude Code", State::Blocked, "rm -r x", "3m"),
            ]
        );
        // Idle is no reason to look, but the agent is there.
        assert_eq!(r[1].state, None);
        assert_eq!(r[1].agents, [agent("p_4", "claude", State::Idle, "anonymous", "")]);
        assert_eq!((r[2].state, r[2].agents.len(), r[2].name.as_str()), (None, 0, "/"));
    }

    #[test]
    fn ages_are_short() {
        for (seconds, want) in [
            (0, "now"),
            (9, "now"),
            (10, "10s"),
            (59, "50s"),
            (60, "1m"),
            (3599, "59m"),
            (3600, "1h"),
            (86_399, "23h"),
            (86_400, "1d"),
            (864_000, "10d"),
        ] {
            assert_eq!(age(Duration::from_secs(seconds)), want, "{seconds}");
        }
    }
}
