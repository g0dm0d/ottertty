//! What the app can be told to do: one table for shortcuts, the menu, the palette and the settings.
use gpui::*;
use ottertty_client::config::{Job, Loaded};

pub struct Command {
    /// For the settings.
    pub name: &'static str,
    /// For people.
    pub title: &'static str,
    /// The usual shortcuts. The first one is shown.
    mac: &'static [&'static str],
    /// Where there is no Cmd, Ctrl belongs to the programs, so Shift is added, except for keys that
    /// programs hardly use: Ctrl+T, Ctrl+F, Ctrl+B, the digits, the font sizes, Ctrl+, and Ctrl+PageUp/PageDown.
    other: &'static [&'static str],
    pub action: fn() -> Box<dyn Action>,
}

macro_rules! commands {
    ($($name:literal $title:literal $action:ident $mac:expr, $other:expr;)*) => {
        actions!(ottertty, [$($action),*]);
        pub const COMMANDS: &[Command] = &[$(Command {
            name: $name,
            title: $title,
            mac: &$mac,
            other: &$other,
            action: || Box::new($action),
        }),*];
    };
}

commands! {
    "command_palette" "Command Palette" OpenPalette ["cmd-p", "cmd-shift-p"], ["ctrl-shift-p"];
    "inbox" "Inbox" OpenInbox ["cmd-i"], ["ctrl-shift-i"];
    "next_waiting" "Go to Next Waiting" NextWaiting ["cmd-j"], ["ctrl-shift-j"];
    "sidebar" "Sidebar" ToggleSidebar ["cmd-b"], ["ctrl-b"];
    "new_session" "New Session" NewSession ["cmd-n"], ["ctrl-shift-n"];
    "new_window" "New Window" NewWindow ["cmd-alt-n"], ["ctrl-alt-n"];
    "session_in_new_window" "Open Session in New Window…" SessionInWindow [], [];
    "connect_host" "Connect to Host…" ConnectHost ["cmd-shift-n"], [];
    "rename_host" "Rename Host…" RenameHost [], [];
    "forget_host" "Remove Host…" ForgetHost [], [];
    "forward_port" "Forward Port…" ForwardPort [], [];
    "rename_session" "Rename Session…" RenameSession [], [];
    "new_tab" "New Tab" NewTab ["cmd-t"], ["ctrl-t"];
    "rename_tab" "Rename Tab…" RenameTab [], [];
    "next_tab" "Next Tab" NextTab ["cmd-shift-]", "ctrl-tab"], ["ctrl-tab", "ctrl-pagedown"];
    "previous_tab" "Previous Tab" PreviousTab ["cmd-shift-[", "ctrl-shift-tab"], ["ctrl-shift-tab", "ctrl-pageup"];
    "move_tab_left" "Move Tab Left" MoveTabLeft ["cmd-alt-["], ["alt-shift-pageup"];
    "move_tab_right" "Move Tab Right" MoveTabRight ["cmd-alt-]"], ["alt-shift-pagedown"];
    "move_tab_first" "Move Tab to the Start" MoveTabFirst [], [];
    "move_tab_last" "Move Tab to the End" MoveTabLast [], [];
    "recent_tab" "Recent Tab" RecentTab [], [];
    "close_tab" "Close Tab" CloseTab [], [];
    "last_tab" "Last Tab" LastTab ["cmd-9"], ["ctrl-9"];
    "next_session" "Next Session" NextSession ["cmd-shift-down"], ["ctrl-shift-pagedown"];
    "previous_session" "Previous Session" PreviousSession ["cmd-shift-up"], ["ctrl-shift-pageup"];
    "recent_session" "Recent Session" RecentSession [], [];
    "close_session" "Close Session" CloseSession [], [];
    "split_right" "Split Right" SplitRight ["cmd-d"], ["ctrl-shift-d"];
    "split_down" "Split Down" SplitDown ["cmd-shift-d"], ["ctrl-shift-e"];
    "split_left" "Split Left" SplitLeft [], [];
    "split_up" "Split Up" SplitUp [], [];
    "even_panes" "Make Panes Even" EvenPanes [], [];
    "turn_layout" "Turn Layout" TurnLayout ["cmd-r"], ["ctrl-alt-r"];
    "resize_mode" "Resize Panes" StartResize [], [];
    "zoom_pane" "Zoom Pane" ZoomPane ["cmd-shift-enter"], ["ctrl-shift-enter"];
    "floating_pane" "Floating Pane" ToggleFloating ["cmd-e"], ["ctrl-shift-y"];
    "new_floating_pane" "New Floating Pane" NewFloating [], [];
    "put_in_layout" "Put Floating Pane into Layout" PutInLayout [], [];
    "move_to_new_tab" "Move Pane to New Tab" MoveToNewTab [], [];
    "move_to_next_tab" "Move Pane to Next Tab" MoveToNextTab [], [];
    "move_to_previous_tab" "Move Pane to Previous Tab" MoveToPreviousTab [], [];
    "focus_next" "Focus Next Pane" FocusNext [], [];
    "focus_previous" "Focus Previous Pane" FocusPrevious [], [];
    "recent_pane" "Recent Pane" RecentPane [], [];
    "focus_left" "Focus Left" FocusLeft ["cmd-alt-h", "cmd-alt-left"], ["ctrl-alt-left"];
    "focus_right" "Focus Right" FocusRight ["cmd-alt-l", "cmd-alt-right"], ["ctrl-alt-right"];
    "focus_up" "Focus Up" FocusUp ["cmd-alt-k", "cmd-alt-up"], ["ctrl-alt-up"];
    "focus_down" "Focus Down" FocusDown ["cmd-alt-j", "cmd-alt-down"], ["ctrl-alt-down"];
    "move_left" "Move Pane Left" MoveLeft ["cmd-alt-shift-h", "cmd-alt-shift-left"], ["alt-shift-left"];
    "move_right" "Move Pane Right" MoveRight ["cmd-alt-shift-l", "cmd-alt-shift-right"], ["alt-shift-right"];
    "move_up" "Move Pane Up" MoveUp ["cmd-alt-shift-k", "cmd-alt-shift-up"], ["alt-shift-up"];
    "move_down" "Move Pane Down" MoveDown ["cmd-alt-shift-j", "cmd-alt-shift-down"], ["alt-shift-down"];
    "divider_left" "Move Divider Left" DividerLeft ["cmd-ctrl-h", "cmd-ctrl-left"], ["ctrl-alt-shift-left"];
    "divider_right" "Move Divider Right" DividerRight ["cmd-ctrl-l", "cmd-ctrl-right"], ["ctrl-alt-shift-right"];
    "divider_up" "Move Divider Up" DividerUp ["cmd-ctrl-k", "cmd-ctrl-up"], ["ctrl-alt-shift-up"];
    "divider_down" "Move Divider Down" DividerDown ["cmd-ctrl-j", "cmd-ctrl-down"], ["ctrl-alt-shift-down"];
    "close_pane" "Close Pane" ClosePane ["cmd-w"], ["ctrl-shift-w"];
    "reopen_last" "Reopen Last Closed" ReopenLast ["cmd-shift-t"], ["ctrl-shift-t"];
    "reopen_closed" "Reopen Closed…" ReopenClosed [], [];
    "close_window" "Close Window" CloseWindow ["cmd-shift-w"], [];
    "copy" "Copy" Copy ["cmd-c"], ["ctrl-shift-c"];
    "paste" "Paste" Paste ["cmd-v"], ["ctrl-shift-v"];
    "find" "Find" Find ["cmd-f"], ["ctrl-f"];
    "find_everywhere" "Find in All Panes…" FindEverywhere ["cmd-shift-f"], ["ctrl-shift-f"];
    "clear" "Clear Screen and History" Clear ["cmd-k"], ["ctrl-shift-k"];
    "previous_prompt" "Previous Prompt" PreviousPrompt ["cmd-up"], ["ctrl-shift-up"];
    "next_prompt" "Next Prompt" NextPrompt ["cmd-down"], ["ctrl-shift-down"];
    "scroll_to_top" "Scroll to Top" ScrollToTop ["cmd-home"], ["ctrl-shift-home"];
    "scroll_to_bottom" "Scroll to Bottom" ScrollToBottom ["cmd-end"], ["ctrl-shift-end"];
    "scroll_line_up" "Scroll Line Up" ScrollLineUp [], [];
    "scroll_line_down" "Scroll Line Down" ScrollLineDown [], [];
    "scroll_half_up" "Scroll Half a Page Up" ScrollHalfUp [], [];
    "scroll_half_down" "Scroll Half a Page Down" ScrollHalfDown [], [];
    "scroll_page_up" "Scroll Page Up" ScrollPageUp [], [];
    "scroll_page_down" "Scroll Page Down" ScrollPageDown [], [];
    "larger_font" "Larger Font" LargerFont ["cmd-=", "cmd-+"], ["ctrl-=", "ctrl-shift-="];
    "smaller_font" "Smaller Font" SmallerFont ["cmd--"], ["ctrl--"];
    "default_font" "Default Font Size" DefaultFont ["cmd-0"], ["ctrl-0"];
    "fullscreen" "Full Screen" Fullscreen ["cmd-ctrl-f"], [];
    "choose_theme" "Choose Theme…" ChooseTheme [], [];
    "choose_look" "Choose Look…" ChooseLook [], [];
    "choose_font" "Choose Font…" ChooseFont [], [];
    "open_settings" "Open Settings" OpenSettings ["cmd-,"], ["ctrl-,"];
    "install_skill" "Install the Skill for Agents" InstallSkill [], [];
    "new_agent" "New Agent…" NewAgent ["cmd-shift-a"], ["ctrl-shift-a"];
    "new_agent_in_worktree" "New Agent in a Worktree…" NewAgentInWorktree [], [];
    "send_selection" "Send Selection to Agent" SendSelection ["cmd-shift-s"], ["ctrl-shift-s"];
    "review_changes" "Review Changes" ReviewChanges ["cmd-shift-r"], ["ctrl-shift-r"];
    "restart_server" "Restart Server" RestartServer [], [];
    "quit" "Quit ottertty" Quit ["cmd-q"], ["ctrl-shift-q"];
}

/// What follows the leader at first, the same on every system. All of it can also be bound otherwise.
const LEADING: &[(&str, &str)] = &[
    ("h", "focus_left"),
    ("j", "focus_down"),
    ("k", "focus_up"),
    ("l", "focus_right"),
    ("v", "split_right"),
    ("-", "split_down"),
    ("z", "zoom_pane"),
    ("r", "turn_layout"),
    ("=", "even_panes"),
    ("m", "resize_mode"),
    ("x", "close_pane"),
    (";", "recent_pane"),
    ("space", "command_palette"),
    ("/", "find"),
    ("p h", "move_left"),
    ("p j", "move_down"),
    ("p k", "move_up"),
    ("p l", "move_right"),
    ("p t", "move_to_new_tab"),
    ("p n", "move_to_next_tab"),
    ("p b", "move_to_previous_tab"),
    ("p f", "floating_pane"),
    ("t n", "new_tab"),
    ("t r", "rename_tab"),
    ("t h", "move_tab_left"),
    ("t l", "move_tab_right"),
    ("t t", "recent_tab"),
    ("t x", "close_tab"),
    ("s n", "new_session"),
    ("s r", "rename_session"),
    ("s s", "recent_session"),
    ("s w", "session_in_new_window"),
    ("s x", "close_session"),
    ("a n", "new_agent"),
    ("a w", "new_agent_in_worktree"),
    ("a i", "inbox"),
    ("a j", "next_waiting"),
    ("a d", "review_changes"),
    ("o b", "sidebar"),
    ("o t", "choose_theme"),
    ("o l", "choose_look"),
    ("o f", "choose_font"),
    ("o z", "fullscreen"),
    ("o ,", "open_settings"),
];

/// What the hints call the keys that lead to more.
const GROUPS: &[(&str, &str)] = &[("p", "Pane"), ("t", "Tab"), ("s", "Session"), ("a", "Agents"), ("o", "View")];

/// What the window must know about shortcuts of several keys.
pub struct Leading {
    /// Every way to write the leader's keys.
    leader: Vec<Vec<Keystroke>>,
    /// The later one counts.
    groups: Vec<(Vec<Keystroke>, String)>,
}

impl Global for Leading {}

impl Leading {
    /// Whether these keys begin with the leader.
    pub fn is_led(&self, keys: &[Keystroke]) -> bool {
        self.leader.iter().any(|l| keys.len() >= l.len() && overlap(l, keys))
    }

    pub fn group(&self, keys: &[Keystroke]) -> Option<&str> {
        let same = |g: &&(Vec<Keystroke>, String)| g.0.len() == keys.len() && overlap(&g.0, keys);
        self.groups.iter().rev().find(same).map(|(_, name)| name.as_str())
    }
}

/// The shortcut to show for an action: the last one, but rather one without the leader.
pub fn shortcut(action: &dyn Action, window: &Window, cx: &App) -> String {
    let keys = |b: &KeyBinding| b.keystrokes().iter().map(|k| k.inner().clone()).collect::<Vec<_>>();
    let mut all: Vec<_> = window.bindings_for_action(action).iter().map(keys).collect();
    let last = all.pop().unwrap_or_default();
    let leading = cx.global::<Leading>();
    let direct = if leading.is_led(&last) { all.into_iter().rfind(|k| !leading.is_led(k)) } else { None };
    direct.unwrap_or(last).iter().map(|k| k.display(OS).to_string()).collect::<Vec<_>>().join(" ")
}

// Esc after the first keys of a longer shortcut. Not a command, for it has no use elsewhere.
actions!(ottertty, [CancelKeys]);

/// Shows a tab by its number, from 0. In the settings it is `tab_1` to `tab_8`.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = ottertty, no_json)]
pub struct SelectTab {
    pub index: usize,
}

/// Shows the session at its number, from 0. In the settings it is `session_1` to `session_8`.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = ottertty, no_json)]
pub struct SelectSession {
    pub index: usize,
}

/// Runs a function from the settings.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = ottertty, no_json)]
pub struct RunFunction {
    pub index: usize,
}

const TABS: [&str; 8] = ["tab_1", "tab_2", "tab_3", "tab_4", "tab_5", "tab_6", "tab_7", "tab_8"];
const SESSIONS: [&str; 8] =
    ["session_1", "session_2", "session_3", "session_4", "session_5", "session_6", "session_7", "session_8"];

/// Every command the settings may name.
pub fn names() -> Vec<&'static str> {
    COMMANDS.iter().map(|c| c.name).chain(TABS).chain(SESSIONS).collect()
}

pub fn action(name: &str) -> Option<Box<dyn Action>> {
    if let Some(index) = TABS.iter().position(|t| *t == name) {
        return Some(Box::new(SelectTab { index }));
    }
    if let Some(index) = SESSIONS.iter().position(|s| *s == name) {
        return Some(Box::new(SelectSession { index }));
    }
    COMMANDS.iter().find(|c| c.name == name).map(|c| (c.action)())
}

/// What to call an action that a shortcut runs.
pub fn title(action: &dyn Action, binds: &[(String, Job)]) -> String {
    if let Some(c) = COMMANDS.iter().find(|c| (c.action)().partial_eq(action)) {
        return c.title.into();
    }
    let any = action.as_any();
    if let Some(tab) = any.downcast_ref::<SelectTab>() {
        return format!("Tab {}", tab.index + 1);
    }
    if let Some(session) = any.downcast_ref::<SelectSession>() {
        return format!("Session {}", session.index + 1);
    }
    let run = any.downcast_ref::<RunFunction>();
    let label = binds.iter().find_map(|(_, job)| match job {
        Job::Function(index, label) if run.is_some_and(|r| r.index == *index) => label.clone(),
        _ => None,
    });
    label.unwrap_or_else(|| "Function without a label".into())
}

/// Decides how shortcuts are written.
pub const OS: OperatingSystem = if cfg!(target_os = "macos") { OperatingSystem::Mac } else { OperatingSystem::Linux };

pub fn stroke(key: &str) -> Option<Keystroke> {
    Keystroke::parse_with_os(key, OS).ok()
}

/// Whether it is a shortcut, or several keys to press one after another, like `ctrl-a h`.
pub fn is_key(keys: &str) -> bool {
    let mut strokes = keys.split_whitespace().map(stroke);
    // Without a modifier the first one would take a letter away from every program.
    let first = strokes.next().flatten();
    first.is_some_and(|k| k.modifiers.modified() || (k.key.starts_with('f') && k.key.len() > 1))
        && strokes.all(|k| k.is_some_and(|k| !k.is_modifier_key()))
}

/// The ways the system may report a key. With Shift, it can count as the other character on it.
fn forms(key: &str) -> Vec<Keystroke> {
    const PAIRS: &str = "[{]}-_=+;:'\",<.>/?\\|`~1!2@3#4$5%6^7&8*9(0)";
    let Some(k) = stroke(key) else { return vec![] };
    let pairs: Vec<char> = PAIRS.chars().collect();
    let other = pairs.chunks(2).find(|p| k.modifiers.shift && k.key == p[0].to_string()).map(|p| p[1]);
    let shifted = other.map(|c| Keystroke {
        key: c.to_string(),
        modifiers: Modifiers { shift: false, ..k.modifiers },
        ..k.clone()
    });
    shifted.into_iter().chain([k]).collect()
}

/// The same for keys pressed one after another: every way to write the whole of it.
fn sequences(keys: &str) -> Vec<Vec<Keystroke>> {
    keys.split_whitespace().map(forms).fold(vec![vec![]], |all, next| {
        all.iter().flat_map(|a| next.iter().map(|k| [a.as_slice(), std::slice::from_ref(k)].concat())).collect()
    })
}

/// Whether one begins with the other. The shorter one would have to wait whether the longer one follows.
fn overlap(a: &[Keystroke], b: &[Keystroke]) -> bool {
    a.iter().zip(b).all(|(a, b)| same(a, b))
}

fn same(a: &Keystroke, b: &Keystroke) -> bool {
    (&a.key, a.modifiers) == (&b.key, b.modifiers)
}

/// Esc after each beginning of a longer shortcut, unless it has a meaning there.
fn cancels(all: &[&[Keystroke]]) -> Vec<Vec<Keystroke>> {
    let mut found: Vec<Vec<Keystroke>> = vec![];
    for keys in all {
        for n in 1..keys.len() {
            let esc = [&keys[..n], &[stroke("escape").expect("a key")]].concat();
            if !all.iter().any(|k| overlap(k, &esc)) && !found.iter().any(|f| f.len() == esc.len() && overlap(f, &esc))
            {
                found.push(esc);
            }
        }
    }
    found
}

/// Sets all shortcuts, the usual ones and then those from the settings, and the menu, which shows them.
pub fn install(loaded: &Loaded, cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    let mut all: Vec<(Vec<Keystroke>, Box<dyn Action>)> = vec![];
    let mut add = |key: &str, action: Option<Box<dyn Action>>| {
        for k in sequences(key) {
            // The later one counts. Taking a key away leaves longer and shorter ones alone.
            all.retain(|(old, _)| !overlap(old, &k) || (action.is_none() && old.len() != k.len()));
            all.extend(action.as_ref().map(|a| (k, a.boxed_clone())));
        }
    };
    for c in COMMANDS {
        // The menu shows the last one.
        for key in if mac { c.mac } else { c.other }.iter().rev() {
            add(key, Some((c.action)()));
        }
    }
    for index in 0..TABS.len() {
        add(&format!("{}-{}", if mac { "cmd" } else { "ctrl" }, index + 1), Some(Box::new(SelectTab { index })));
    }
    for index in 0..SESSIONS.len() {
        let key = if mac { format!("cmd-ctrl-{}", index + 1) } else { format!("alt-{}", index + 1) };
        add(&key, Some(Box::new(SelectSession { index })));
    }
    let leader = loaded.config.leader.as_deref();
    for (key, name) in leader.iter().flat_map(|l| LEADING.iter().map(move |(k, name)| (format!("{l} {k}"), name))) {
        add(&key, action(name));
    }
    for (key, job) in &loaded.binds {
        let action = match job {
            Job::Command(name) => action(name),
            Job::Function(index, _) => Some(Box::new(RunFunction { index: *index }) as _),
            Job::Nothing => None,
        };
        add(key, action);
    }
    let cancel = cancels(&all.iter().map(|(k, _)| k.as_slice()).collect::<Vec<_>>());
    all.extend(cancel.into_iter().map(|k| (k, Box::new(CancelKeys) as _)));
    let ours = leader.iter().flat_map(|l| GROUPS.iter().map(move |(k, name)| (format!("{l} {k}"), (*name).to_owned())));
    let groups = ours.chain(loaded.groups.iter().cloned());
    let groups = groups.flat_map(|(k, name)| sequences(&k).into_iter().map(move |k| (k, name.clone()))).collect();
    cx.set_global(Leading { leader: leader.map(sequences).unwrap_or_default(), groups });
    cx.clear_key_bindings();
    let written = |k: &[Keystroke]| k.iter().map(|k| k.unparse(OS)).collect::<Vec<_>>().join(" ");
    let bindings: Vec<_> =
        all.into_iter().filter_map(|(k, a)| KeyBinding::load(&written(&k), a, None, false, None, cx).ok()).collect();
    cx.bind_keys(bindings);
    set_menus(cx);
}

fn set_menus(cx: &App) {
    let item = |name: &str| {
        let c = COMMANDS.iter().find(|c| c.name == name).expect("the menu names commands");
        MenuItem::Action {
            name: c.title.into(),
            action: (c.action)(),
            os_action: None,
            checked: false,
            disabled: false,
        }
    };
    let menu = |title: &'static str, parts: &[&[&str]]| {
        let mut items = vec![];
        for part in parts {
            if !items.is_empty() {
                items.push(MenuItem::separator());
            }
            items.extend(part.iter().map(|n| item(n)));
        }
        Menu::new(title).items(items)
    };
    cx.set_menus([
        menu("ottertty", &[&["open_settings"], &["quit"]]),
        menu(
            "File",
            &[
                &["new_session", "new_tab", "new_window", "connect_host"],
                &["split_right", "split_down"],
                &["close_pane", "close_window", "reopen_last", "reopen_closed"],
            ],
        ),
        Menu::new("Edit").items([
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::separator(),
            item("find"),
            item("find_everywhere"),
            item("clear"),
        ]),
        menu(
            "View",
            &[
                &["command_palette", "sidebar"],
                &[
                    "zoom_pane",
                    "turn_layout",
                    "even_panes",
                    "floating_pane",
                    "next_tab",
                    "previous_tab",
                    "move_tab_left",
                    "move_tab_right",
                    "next_session",
                    "previous_session",
                ],
                &["larger_font", "smaller_font", "default_font", "choose_font", "choose_theme", "choose_look"],
                &["previous_prompt", "next_prompt", "scroll_to_top", "scroll_to_bottom"],
            ],
        ),
        menu(
            "Agents",
            &[
                &["new_agent", "new_agent_in_worktree", "send_selection", "review_changes"],
                &["inbox", "next_waiting", "install_skill"],
            ],
        ),
        // The system adds the open windows to a menu with this name.
        menu("Window", &[&["session_in_new_window"]]),
    ]);
}

#[cfg(test)]
mod tests {
    // Not everything: GPUI has its own `test`.
    use super::{COMMANDS, Command, GROUPS, LEADING, Leading, cancels, forms, is_key, names, overlap, sequences};

    #[test]
    fn every_command_has_its_own_name_and_shortcuts() {
        let mut names = names();
        names.sort();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count);
        for keys in [|c: &Command| c.mac, |c: &Command| c.other] {
            let mut all: Vec<_> = COMMANDS.iter().flat_map(|c| keys(c).iter()).collect();
            assert!(all.iter().all(|k| is_key(k)), "{all:?}");
            let count = all.len();
            all.sort();
            all.dedup();
            assert_eq!(all.len(), count);
        }
    }

    #[test]
    fn keys_need_a_modifier_and_shift_has_two_forms() {
        for (key, good) in [
            ("cmd-d", true),
            ("ctrl-shift-f5", true),
            ("f5", true),
            ("f", false),
            ("a", false),
            ("cmd", false),
            ("", false),
            ("ctrl-a h", true),
            ("ctrl-a ctrl-shift-h space", true),
            ("h ctrl-a", false),
            ("ctrl-a cmd", false),
        ] {
            assert_eq!(is_key(key), good, "{key}");
        }
        let forms = |k| forms(k).into_iter().map(|k| (k.key, k.modifiers.shift)).collect::<Vec<_>>();
        assert_eq!(forms("cmd-shift-]"), [("}".to_owned(), false), ("]".to_owned(), true)]);
        assert_eq!(forms("cmd-shift-d"), [("d".to_owned(), true)]);
    }

    #[test]
    fn the_leader_has_commands_that_dont_hide_each_other() {
        let keys: Vec<_> = LEADING.iter().map(|(k, _)| sequences(&format!("ctrl-; {k}")).remove(0)).collect();
        for (n, (k, name)) in LEADING.iter().enumerate() {
            assert!(is_key(&format!("ctrl-; {k}")) && COMMANDS.iter().any(|c| c.name == *name), "{k} {name}");
            assert!(keys[..n].iter().all(|other| !overlap(other, &keys[n])), "{k}");
            // Whatever leads to more has a name.
            assert!(k.split_once(' ').is_none_or(|(g, _)| GROUPS.iter().any(|(k, _)| *k == g)), "{k}");
        }
    }

    #[test]
    fn groups_and_the_leader_are_recognized() {
        let one = |k| sequences(k).remove(0);
        let groups = vec![(one("ctrl-a p"), "Pane".into()), (one("ctrl-a p"), "Mine".into())];
        let l = Leading { leader: sequences("ctrl-a"), groups };
        assert!(l.is_led(&one("ctrl-a")) && l.is_led(&one("ctrl-a x y")));
        assert!(!l.is_led(&one("ctrl-b x")) && !l.is_led(&[]));
        assert_eq!(
            [l.group(&one("ctrl-a p")), l.group(&one("ctrl-a")), l.group(&one("ctrl-a p h"))],
            [Some("Mine"), None, None]
        );
    }

    #[test]
    fn escape_ends_every_beginning_once() {
        let all: Vec<_> = ["cmd-d", "ctrl-a h", "ctrl-a w l", "ctrl-a w h", "ctrl-b x", "ctrl-b escape"]
            .iter()
            .flat_map(|s| sequences(s))
            .collect();
        let found = cancels(&all.iter().map(Vec::as_slice).collect::<Vec<_>>());
        let found: Vec<_> =
            found.iter().map(|s| s.iter().map(|k| k.key.as_str()).collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(found, ["a escape", "a w escape"]);
    }

    #[test]
    fn sequences_have_all_forms_and_overlap_with_their_beginning() {
        let keys = |s| {
            let all = sequences(s).into_iter();
            all.map(|s| s.into_iter().map(|k| k.key).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>()
        };
        assert_eq!(keys("ctrl-a h"), ["a h"]);
        assert_eq!(keys("ctrl-a shift-\\"), ["a |", "a \\"]);
        let clash = |a, b| overlap(&sequences(a)[0], &sequences(b)[0]);
        assert!(clash("ctrl-b", "ctrl-b h") && clash("ctrl-b h", "ctrl-b") && clash("ctrl-b h", "ctrl-b h"));
        assert!(!clash("ctrl-b h", "ctrl-b l") && !clash("ctrl-b", "b"));
    }
}
