//! What tells sessions apart: a name, a color and a place.

use ottertty_proto::api::SessionInfo;
use std::{collections::HashMap, path::Path};

/// The label, else the last part of the directory of the focused pane of the current tab,
/// else the ID.
pub fn name(s: &SessionInfo) -> String {
    if let Some(label) = &s.label {
        return label.clone();
    }
    let pane = s.current().and_then(|t| t.panes.iter().find(|p| p.id == t.active_pane));
    let Some(dir) = pane.map(|p| p.directory.as_str()).filter(|d| !d.is_empty()) else {
        return s.id.clone();
    };
    let path = Path::new(dir);
    if std::env::var_os("HOME").is_some_and(|home| path == Path::new(&home)) {
        return "~".into();
    }
    match path.file_name() {
        Some(part) => part.to_string_lossy().into_owned(),
        // The root has no last part; it is its own name.
        None => dir.into(),
    }
}

/// The directory with the home directory written as `~`, for showing where a session is.
pub fn shorten(directory: &str, home: Option<&Path>) -> String {
    match home.and_then(|h| Path::new(directory).strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => directory.into(),
    }
}

/// The place of the session's color in the theme's palette, from 1 to 6.
/// FNV-1a of the ID, because the standard hasher would change colors between versions.
pub fn color(id: &str) -> usize {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for byte in id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    (hash % 6 + 1) as usize
}

/// The place of every session's color in the palette, in the order of the list. Each
/// takes `color`, or the next free one if that is taken, so that neighbours differ;
/// after six sessions the colors are free again.
pub fn colors<'a>(all: impl IntoIterator<Item = &'a SessionInfo>) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    let mut taken = [false; 7];
    for (i, s) in all.into_iter().enumerate() {
        if i % 6 == 0 {
            taken = [false; 7];
        }
        let mut place = color(&s.id);
        while taken[place] {
            place = place % 6 + 1;
        }
        taken[place] = true;
        out.insert(s.id.clone(), place);
    }
    out
}

/// The session `step` places further in the list, going around at the ends. None when
/// `current` is not there or no other session lies at that distance.
pub fn neighbor<'a>(all: &'a [SessionInfo], current: &str, step: isize) -> Option<&'a SessionInfo> {
    let at = all.iter().position(|s| s.id == current)?;
    let next = (at as isize + step).rem_euclid(all.len() as isize);
    (next != at as isize).then_some(&all[next as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use ottertty_proto::api::{LayoutInfo, PaneInfo, TabInfo};

    fn session(id: &str, label: Option<&str>, directory: &str) -> SessionInfo {
        let pane = |id: &str, directory: &str| PaneInfo {
            id: id.into(),
            command: "zsh".into(),
            directory: directory.into(),
            title: String::new(),
            cols: 80,
            rows: 24,
            exit: None,
            status: None,
            resume: None,
            shell: None,
        };
        let tab = |id: &str, panes: Vec<PaneInfo>, active: &str| TabInfo {
            id: id.into(),
            label: None,
            layout: LayoutInfo::Pane { pane: active.into() },
            active_pane: active.into(),
            zoomed: false,
            floating: None,
            floats: vec![],
            panes,
        };
        SessionInfo {
            id: id.into(),
            label: label.map(String::from),
            tabs: vec![
                tab("t_1", vec![pane("p_1", "/other")], "p_1"),
                tab("t_2", vec![pane("p_2", "/wrong"), pane("p_3", directory)], "p_3"),
            ],
            current_tab: "t_2".into(),
            used: 0,
        }
    }

    #[test]
    fn a_session_without_a_label_is_called_after_its_directory() {
        let home = std::env::var("HOME").unwrap();
        for (label, directory, want) in [
            (Some("work"), "/code/api", "work"),
            (None, "/code/api", "api"),
            (None, "/code/api/", "api"),
            (None, "/", "/"),
            (None, "/код/проект", "проект"),
            (None, home.as_str(), "~"),
            (None, "", "s_1"),
        ] {
            assert_eq!(name(&session("s_1", label, directory)), want, "{label:?} {directory}");
        }
    }

    #[test]
    fn a_color_stays_and_all_are_used() {
        // Worked out by hand from the definition of FNV-1a. People get used to a color.
        assert_eq!([color(""), color("a"), color("s_9gqww48kws")], [6, 5, 6]);
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..100 {
            seen.insert(color(&format!("s_{i}")));
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn neighbors_go_around() {
        let all = ["a", "b", "c"].map(|id| session(id, None, "/"));
        let at = |current, step| neighbor(&all, current, step).map(|s| s.id.as_str());
        assert_eq!((at("a", 1), at("c", 1), at("a", -1), at("b", -1)), (Some("b"), Some("a"), Some("c"), Some("a")));
        assert_eq!((at("x", 1), at("a", 3)), (None, None));
        assert_eq!(neighbor(&all[..1], "a", 1), None);
        assert_eq!(neighbor(&[], "a", 1), None);
    }

    #[test]
    fn up_to_six_sessions_differ_in_color() {
        let ids: Vec<_> = (0..14).map(|i| format!("s_{i}")).collect();
        let all: Vec<_> = ids.iter().map(|id| session(id, None, "/")).collect();
        let got = colors(&all);
        assert_eq!(got.len(), 14);
        let of = |range: std::ops::Range<usize>| {
            let mut c: Vec<_> = ids[range].iter().map(|id| got[id]).collect();
            c.sort();
            c
        };
        assert_eq!((of(0..6), of(6..12)), (vec![1, 2, 3, 4, 5, 6], vec![1, 2, 3, 4, 5, 6]));
        // The first one has its own color, and new sessions change nothing for the old ones.
        assert_eq!(got["s_0"], color("s_0"));
        let fewer = colors(&all[..4]);
        assert!(fewer.iter().all(|(id, c)| got[id] == *c));
        assert!(colors(&[]).is_empty());
    }
}
