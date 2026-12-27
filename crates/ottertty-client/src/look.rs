//! How the window looks: plain values, the built-in looks, and rules for single panes.
//! Nothing here knows about a window.
use crate::{
    motion::{Motion, Style},
    widget::Widget,
};
use mlua::Function;
use ottertty_proto::api::State;
use ottertty_vt::{Appearance, Rgb};

/// A color, given in words that fit every theme.
#[derive(Clone, Debug, PartialEq)]
pub enum Tint {
    /// The color of the session, or the one from the settings.
    Accent,
    Foreground,
    Background,
    /// Those of the look: for less important text, lines, and what is behind the tabs.
    Muted,
    Border,
    Bar,
    /// Of a program that says it is in this state.
    Status(State),
    /// One of the theme's 16 colors.
    Palette(usize),
    Exact(Rgb),
    Alpha(Box<Tint>, f32),
    /// The first one with this share of the second.
    Mix(Box<Tint>, Box<Tint>, f32),
}

impl Tint {
    pub fn alpha(self, alpha: f32) -> Tint {
        Tint::Alpha(Box::new(self), alpha)
    }

    pub fn mix(self, other: Tint, share: f32) -> Tint {
        Tint::Mix(Box::new(self), Box::new(other), share)
    }

    /// The color with this name, as the settings write it.
    pub fn named(name: &str) -> Option<Tint> {
        const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
        let place = |name: &str| NAMES.iter().position(|n| *n == name);
        match name {
            "accent" => Some(Tint::Accent),
            "fg" => Some(Tint::Foreground),
            "bg" => Some(Tint::Background),
            "muted" => Some(Tint::Muted),
            "border" => Some(Tint::Border),
            "bar" => Some(Tint::Bar),
            "error" => Some(Tint::Status(State::Error)),
            "done" => Some(Tint::Status(State::Done)),
            "blocked" => Some(Tint::Status(State::Blocked)),
            "working" => Some(Tint::Status(State::Working)),
            "idle" => Some(Tint::Status(State::Idle)),
            _ => match name.strip_prefix("bright_") {
                Some(rest) => place(rest).map(|i| Tint::Palette(i + 8)),
                None => place(name).map(Tint::Palette),
            },
        }
    }
}

/// What a border is painted with.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Plain(Tint),
    /// From, to, and the direction in degrees; 0 goes up, 90 to the right.
    Gradient(Tint, Tint, f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ui {
    pub colors: UiColors,
    pub font: UiFont,
    pub tabs: Tabs,
    pub panes: Panes,
    pub sidebar: Sidebar,
    pub status: StatusBar,
    pub palette: PaletteLook,
    /// The system's title bar is hidden, and the window's own bars take its place.
    pub titlebar_hidden: bool,
}

/// A line of widgets. It is there if it has any.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusBar {
    pub position: Position,
    pub height: f32,
    pub left: Vec<Widget>,
    pub center: Vec<Widget>,
    pub right: Vec<Widget>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiColors {
    /// Behind the tabs and the sidebar.
    pub bar: Tint,
    /// Behind and between the panes.
    pub backdrop: Tint,
    pub text: Tint,
    pub muted: Tint,
    pub border: Tint,
    /// None is the session's color.
    pub accent: Option<Tint>,
    /// Under the mouse. None changes nothing there.
    pub hover: Option<Tint>,
    /// Behind selected text in the panes. None is a bit of the text's color.
    pub selection: Option<Tint>,
    /// Selected text itself. None leaves its color.
    pub selection_text: Option<Tint>,
    pub error: Tint,
    pub done: Tint,
    pub blocked: Tint,
    pub working: Tint,
    pub idle: Tint,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UiFamily {
    System,
    /// The same as in the panes.
    Terminal,
    Named(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiFont {
    pub family: UiFamily,
    /// Of the tabs and the sidebar. Other parts are a bit larger or smaller.
    pub size: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Top,
    Bottom,
    /// Shows while the mouse is at the upper edge.
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabStyle {
    /// A line along the edge marks the current tab.
    Line,
    Pill,
    /// The current tab is filled with the accent.
    Block,
    /// Only text.
    Plain,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tabs {
    pub position: Position,
    pub style: TabStyle,
    pub height: f32,
    pub radius: f32,
    pub gap: f32,
    pub numbers: bool,
    /// The tabs share the whole width.
    pub fill: bool,
    pub left: Vec<Widget>,
    pub right: Vec<Widget>,
    /// Draws what is inside of a tab.
    pub item: Option<Function>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// A line along the top edge, if there are several panes.
    Line,
    Border,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Panes {
    /// Between panes. With 0 there is a thin line instead.
    pub gap_in: f32,
    /// Around all of them.
    pub gap_out: f32,
    pub radius: f32,
    pub border: f32,
    pub focus: Focus,
    pub shadow: bool,
    /// What is above every pane.
    pub title: Title,
    pub border_color: Paint,
    pub inactive_border: Paint,
    pub inactive_opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Title {
    No,
    Yes,
    Own(Function),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sidebar {
    pub side: Edge,
    pub width: f32,
    pub top: Vec<Widget>,
    pub bottom: Vec<Widget>,
    /// Draws what is inside of a session's row.
    pub item: Option<Function>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaletteLook {
    pub width: f32,
    pub radius: f32,
}

impl Default for Ui {
    fn default() -> Self {
        use Tint::{Background as Bg, Foreground as Fg};
        Ui {
            colors: UiColors {
                bar: Bg.mix(Fg, 0.1),
                backdrop: Bg,
                text: Fg,
                muted: Fg.alpha(0.6),
                border: Bg.mix(Fg, 0.25),
                accent: None,
                hover: None,
                selection: None,
                selection_text: None,
                error: Tint::Palette(1),
                done: Tint::Palette(2),
                blocked: Tint::Palette(3),
                working: Tint::Palette(4),
                idle: Fg.alpha(0.6),
            },
            font: UiFont { family: UiFamily::System, size: 12. },
            tabs: Tabs {
                position: Position::Top,
                style: TabStyle::Line,
                height: 30.,
                radius: 0.,
                gap: 0.,
                numbers: true,
                fill: false,
                left: vec![],
                right: vec![],
                item: None,
            },
            panes: Panes {
                gap_in: 0.,
                gap_out: 0.,
                radius: 0.,
                border: 0.,
                focus: Focus::Line,
                shadow: false,
                title: Title::No,
                border_color: Paint::Plain(Tint::Accent),
                inactive_border: Paint::Plain(Bg.mix(Fg, 0.25)),
                inactive_opacity: 1.,
            },
            sidebar: Sidebar { side: Edge::Left, width: 220., top: vec![], bottom: vec![], item: None },
            status: StatusBar { position: Position::Bottom, height: 22., left: vec![], center: vec![], right: vec![] },
            palette: PaletteLook { width: 520., radius: 6. },
            titlebar_hidden: false,
        }
    }
}

/// How the window and its panes look.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowLook {
    /// The space around the text of each pane, in points.
    pub padding: f32,
    /// How solid the background is; below 1, what is behind shows through.
    pub opacity: f32,
    /// Blur what is behind the window.
    pub blur: bool,
    /// How much panes without the focus fade.
    pub dim: f32,
}

impl Default for WindowLook {
    fn default() -> Self {
        WindowLook { padding: 2., opacity: 1., blur: false, dim: 0.3 }
    }
}

/// Everything a look consists of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub ui: Ui,
    pub window: WindowLook,
    pub motion: Motion,
}

/// The names of the built-in looks, the usual one first.
pub const LOOKS: [&str; 5] = ["default", "strict", "soft", "zen", "tiles"];

/// A built-in look.
pub fn built_in(name: &str) -> Option<Look> {
    use Tint::{Background as Bg, Foreground as Fg};
    let mut look = Look::default();
    let Look { ui, window, motion } = &mut look;
    let ready = |names: &[&str]| names.iter().map(|n| Widget::Ready((*n).to_owned())).collect::<Vec<_>>();
    match name {
        "default" => {}
        "strict" => {
            ui.font.family = UiFamily::Terminal;
            ui.tabs.position = Position::Bottom;
            ui.tabs.style = TabStyle::Plain;
            ui.tabs.height = 22.;
            // The line of tabs is the status line.
            ui.tabs.left = ready(&["mode"]);
            ui.tabs.right = ready(&["waiting", "branch", "directory"]);
            ui.titlebar_hidden = true;
            ui.palette.radius = 0.;
            window.padding = 4.;
        }
        "soft" => {
            ui.colors.bar = Bg.mix(Fg, 0.08);
            ui.colors.backdrop = Bg.mix(Fg, 0.08);
            ui.colors.hover = Some(Fg.alpha(0.08));
            ui.font.size = 13.;
            ui.tabs = Tabs { style: TabStyle::Pill, height: 40., radius: 9., gap: 6., ..ui.tabs.clone() };
            ui.panes = Panes {
                gap_in: 8.,
                gap_out: 8.,
                radius: 10.,
                border: 1.,
                focus: Focus::Border,
                inactive_border: Paint::Plain(Bg.mix(Fg, 0.15)),
                ..ui.panes.clone()
            };
            ui.tabs.right = ready(&["waiting", "buttons"]);
            ui.titlebar_hidden = true;
            ui.sidebar.width = 240.;
            *motion = Motion::all("ease", Some(Style::Fade));
            ui.palette.radius = 12.;
            (window.padding, window.dim) = (8., 0.);
        }
        "zen" => {
            ui.tabs.position = Position::Hidden;
            ui.panes.focus = Focus::None;
            ui.titlebar_hidden = true;
            (window.padding, window.dim) = (16., 0.4);
        }
        "tiles" => {
            ui.colors.backdrop = Bg.mix(Tint::Exact(Rgb { r: 0, g: 0, b: 0 }), 0.3);
            // The backdrop shows through, which is see-through itself.
            ui.colors.bar = Bg.alpha(0.);
            ui.colors.hover = Some(Fg.alpha(0.08));
            ui.tabs = Tabs { style: TabStyle::Pill, height: 36., radius: 8., gap: 6., ..ui.tabs.clone() };
            ui.panes = Panes {
                gap_in: 10.,
                gap_out: 12.,
                radius: 10.,
                border: 2.,
                focus: Focus::Border,
                shadow: true,
                border_color: Paint::Gradient(Tint::Accent, Tint::Palette(5), 45.),
                inactive_border: Paint::Plain(Fg.alpha(0.15)),
                ..ui.panes.clone()
            };
            ui.tabs.right = ready(&["waiting", "branch", "clock"]);
            ui.titlebar_hidden = true;
            ui.palette.radius = 10.;
            *window = WindowLook { padding: 8., opacity: 0.85, blur: true, dim: 0. };
            *motion = Motion::all("snappy", None);
        }
        _ => return None,
    }
    Some(look)
}

/// What a rule looks at. Everything that is set has to fit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Match {
    pub command: Option<String>,
    pub directory: Option<String>,
    pub title: Option<String>,
    pub host: Option<String>,
    pub session: Option<String>,
    pub status: Option<State>,
    pub floating: Option<bool>,
    pub focused: Option<bool>,
}

/// What a rule changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub theme: Option<Appearance>,
    pub border_color: Option<Paint>,
    pub opacity: Option<f32>,
    pub dim: Option<f32>,
    pub padding: Option<f32>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub when: Match,
    pub change: Change,
}

/// What rules can know about a pane.
#[derive(Clone, Debug, Default)]
pub struct Subject<'a> {
    pub command: &'a str,
    pub directory: &'a str,
    pub title: &'a str,
    /// The names of the computer. Empty for this one.
    pub hosts: &'a [String],
    pub session: &'a str,
    pub status: Option<State>,
    pub floating: bool,
    pub focused: bool,
}

impl Match {
    pub fn fits(&self, s: &Subject) -> bool {
        let text = |want: &Option<String>, is: &str| want.as_deref().is_none_or(|w| glob(w, is));
        text(&self.command, s.command)
            && text(&self.directory, s.directory)
            && text(&self.title, s.title)
            && self.host.as_deref().is_none_or(|w| s.hosts.iter().any(|h| glob(w, h)))
            && text(&self.session, s.session)
            && self.status.is_none_or(|w| Some(w) == s.status)
            && self.floating.is_none_or(|w| w == s.floating)
            && self.focused.is_none_or(|w| w == s.focused)
    }
}

/// What all fitting rules change together; later ones win, value by value.
pub fn changes(rules: &[Rule], s: &Subject) -> Change {
    let mut all = Change::default();
    for Rule { change: c, .. } in rules.iter().filter(|r| r.when.fits(s)) {
        all = Change {
            theme: c.theme.clone().or(all.theme),
            border_color: c.border_color.clone().or(all.border_color),
            opacity: c.opacity.or(all.opacity),
            dim: c.dim.or(all.dim),
            padding: c.padding.or(all.padding),
            title: c.title.clone().or(all.title),
        };
    }
    all
}

/// Whether the text is like the pattern, in which `*` stands for anything.
fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else { return false };
    let mut parts: Vec<_> = parts.collect();
    let Some(last) = parts.pop() else { return rest.is_empty() };
    for part in parts {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_has_a_look() {
        for name in LOOKS {
            assert!(built_in(name).is_some(), "{name}");
        }
        assert_eq!(built_in("default"), Some(Look::default()));
        assert_eq!(built_in("nope"), None);
    }

    #[test]
    fn a_star_stands_for_anything() {
        for (pattern, text) in
            [("a", "a"), ("*", ""), ("a*", "a"), ("*c", "abc"), ("a*c", "abc"), ("a*b*c", "a-b-b-c"), ("**", "x")]
        {
            assert!(glob(pattern, text), "{pattern} {text}");
        }
        for (pattern, text) in [("", "a"), ("a", "ab"), ("a*", "ba"), ("ab*bc", "abc"), ("*a*", "xyz")] {
            assert!(!glob(pattern, text), "{pattern} {text}");
        }
    }

    #[test]
    fn everything_in_a_rule_has_to_fit_and_later_rules_win() {
        let hosts = ["prod".to_owned(), "me@10.0.0.1".to_owned()];
        let s = Subject { command: "claude", hosts: &hosts, status: Some(State::Blocked), ..Subject::default() };
        let rule = |when, opacity, dim| Rule { when, change: Change { opacity, dim, ..Change::default() } };
        let claude = Match { command: Some("claude".into()), ..Match::default() };
        let rules = [
            rule(claude.clone(), Some(0.5), Some(0.1)),
            rule(
                Match { host: Some("*@10.0.0.1".into()), status: Some(State::Blocked), ..claude.clone() },
                Some(0.7),
                None,
            ),
            rule(Match { floating: Some(true), ..claude.clone() }, Some(0.9), None),
        ];
        assert_eq!(changes(&rules, &s), Change { opacity: Some(0.7), dim: Some(0.1), ..Change::default() });
        let here = Subject { hosts: &[], ..s };
        assert_eq!(changes(&rules, &here).opacity, Some(0.5));
        assert!(!Match { host: Some("*".into()), ..Match::default() }.fits(&here));
    }

    #[test]
    fn colors_have_names() {
        assert_eq!(Tint::named("red"), Some(Tint::Palette(1)));
        assert_eq!(Tint::named("bright_blue"), Some(Tint::Palette(12)));
        assert_eq!(Tint::named("accent"), Some(Tint::Accent));
        assert_eq!((Tint::named("mauve"), Tint::named("bright_fg")), (None, None));
    }
}
