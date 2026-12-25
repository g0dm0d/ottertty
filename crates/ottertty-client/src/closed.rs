//! How closed panes, tabs and sessions are described to people.
use crate::sessions::shorten;
use ottertty_proto::api::{ClosedInfo, ClosedKind};
use std::path::Path;

/// What it is called.
pub fn name(c: &ClosedInfo, home: Option<&Path>) -> String {
    let label = match c.kind {
        ClosedKind::Pane => None,
        ClosedKind::Tab => c.tab_label.as_ref(),
        ClosedKind::Session => c.session_label.as_ref(),
    };
    let what = label.unwrap_or(&c.command);
    format!("{what}  {}", shorten(&c.directory, home))
}

/// What it was, and when it was closed.
pub fn note(c: &ClosedInfo) -> String {
    let kind = match (c.kind, c.panes) {
        (ClosedKind::Pane, _) => "pane".to_owned(),
        (ClosedKind::Tab, 1) => "tab".into(),
        (ClosedKind::Tab, n) => format!("tab, {n} panes"),
        (ClosedKind::Session, 1) => "session".into(),
        (ClosedKind::Session, n) => format!("session, {n} panes"),
    };
    let place = match (c.kind, &c.session_label) {
        (ClosedKind::Pane | ClosedKind::Tab, Some(l)) => format!(" in {l}"),
        _ => String::new(),
    };
    let ago = match c.seconds_ago {
        s @ 0..60 => format!("{s} s ago"),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    };
    format!("{kind}{place} · {ago}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_or_the_command_with_the_directory() {
        let mut c = ClosedInfo {
            id: "1".into(),
            kind: ClosedKind::Tab,
            session: "s_1".into(),
            session_label: Some("api".into()),
            tab_label: Some("work".into()),
            title: String::new(),
            command: "zsh".into(),
            directory: "/home/me/src".into(),
            panes: 3,
            seconds_ago: 125,
        };
        let home = Some(Path::new("/home/me"));
        assert_eq!((name(&c, home), note(&c)), ("work  ~/src".into(), "tab, 3 panes in api · 2 min ago".into()));
        (c.kind, c.seconds_ago) = (ClosedKind::Pane, 7200);
        assert_eq!((name(&c, None), note(&c)), ("zsh  /home/me/src".into(), "pane in api · 2 h ago".into()));
    }
}
