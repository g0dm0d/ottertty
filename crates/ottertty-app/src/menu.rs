//! What the app can be told to do: one table for shortcuts, the menu, the palette and the settings.
use gpui::*;
use ottertty_client::config::Job;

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
    "last_tab" "Last Tab" LastTab ["cmd-9"], ["ctrl-9"];
    "next_session" "Next Session" NextSession ["cmd-shift-down"], ["ctrl-shift-pagedown"];
    "previous_session" "Previous Session" PreviousSession ["cmd-shift-up"], ["ctrl-shift-pageup"];
    "split_right" "Split Right" SplitRight ["cmd-d"], ["ctrl-shift-d"];
    "split_down" "Split Down" SplitDown ["cmd-shift-d"], ["ctrl-shift-e"];
    "turn_layout" "Turn Layout" TurnLayout ["cmd-r"], ["ctrl-alt-r"];
    "zoom_pane" "Zoom Pane" ZoomPane ["cmd-shift-enter"], ["ctrl-shift-enter"];
    "floating_pane" "Floating Pane" ToggleFloating ["cmd-e"], ["ctrl-shift-y"];
    "new_floating_pane" "New Floating Pane" NewFloating [], [];
    "put_in_layout" "Put Floating Pane into Layout" PutInLayout [], [];
    "move_to_new_tab" "Move Pane to New Tab" MoveToNewTab [], [];
    "focus_left" "Focus Left" FocusLeft ["cmd-alt-left"], ["ctrl-alt-left"];
    "focus_right" "Focus Right" FocusRight ["cmd-alt-right"], ["ctrl-alt-right"];
    "focus_up" "Focus Up" FocusUp ["cmd-alt-up"], ["ctrl-alt-up"];
    "focus_down" "Focus Down" FocusDown ["cmd-alt-down"], ["ctrl-alt-down"];
    "move_left" "Move Pane Left" MoveLeft ["cmd-alt-shift-left"], ["alt-shift-left"];
    "move_right" "Move Pane Right" MoveRight ["cmd-alt-shift-right"], ["alt-shift-right"];
    "move_up" "Move Pane Up" MoveUp ["cmd-alt-shift-up"], ["alt-shift-up"];
    "move_down" "Move Pane Down" MoveDown ["cmd-alt-shift-down"], ["alt-shift-down"];
    "divider_left" "Move Divider Left" DividerLeft ["cmd-ctrl-left"], ["ctrl-alt-shift-left"];
    "divider_right" "Move Divider Right" DividerRight ["cmd-ctrl-right"], ["ctrl-alt-shift-right"];
    "divider_up" "Move Divider Up" DividerUp ["cmd-ctrl-up"], ["ctrl-alt-shift-up"];
    "divider_down" "Move Divider Down" DividerDown ["cmd-ctrl-down"], ["ctrl-alt-shift-down"];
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
    "larger_font" "Larger Font" LargerFont ["cmd-=", "cmd-+"], ["ctrl-=", "ctrl-shift-="];
    "smaller_font" "Smaller Font" SmallerFont ["cmd--"], ["ctrl--"];
    "default_font" "Default Font Size" DefaultFont ["cmd-0"], ["ctrl-0"];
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

/// Decides how shortcuts are written.
pub const OS: OperatingSystem = if cfg!(target_os = "macos") { OperatingSystem::Mac } else { OperatingSystem::Linux };

pub fn stroke(key: &str) -> Option<Keystroke> {
    Keystroke::parse_with_os(key, OS).ok()
}

pub fn is_key(key: &str) -> bool {
    // Without a modifier it would take a letter away from every program.
    stroke(key).is_some_and(|k| k.modifiers.modified() || (k.key.starts_with('f') && k.key.len() > 1))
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

/// Sets all shortcuts, the usual ones and then those from the settings, and the menu, which shows them.
pub fn install(binds: &[(String, Job)], cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    let mut all: Vec<(Keystroke, Box<dyn Action>)> = vec![];
    let mut add = |key: &str, action: Option<Box<dyn Action>>| {
        for k in forms(key) {
            all.retain(|(old, _)| (&old.key, old.modifiers) != (&k.key, k.modifiers));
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
    for (key, job) in binds {
        let action = match job {
            Job::Command(name) => action(name),
            Job::Function(index, _) => Some(Box::new(RunFunction { index: *index }) as _),
            Job::Nothing => None,
        };
        add(key, action);
    }
    cx.clear_key_bindings();
    let bindings: Vec<_> =
        all.into_iter().filter_map(|(k, a)| KeyBinding::load(&k.unparse(OS), a, None, false, None, cx).ok()).collect();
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
                    "floating_pane",
                    "next_tab",
                    "previous_tab",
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
    use super::{COMMANDS, Command, forms, is_key, names};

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
        ] {
            assert_eq!(is_key(key), good, "{key}");
        }
        let forms = |k| forms(k).into_iter().map(|k| (k.key, k.modifiers.shift)).collect::<Vec<_>>();
        assert_eq!(forms("cmd-shift-]"), [("}".to_owned(), false), ("]".to_owned(), true)]);
        assert_eq!(forms("cmd-shift-d"), [("d".to_owned(), true)]);
    }
}
