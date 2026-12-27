//! What the values of a look mean on screen: colors, borders, and how each pane differs.
use crate::{
    rows::color,
    servers,
    settings::Settings,
    window::{WindowView, blend, tab_name_of},
};
use gpui::*;
use ottertty_client::{
    look::{Focus, Paint, Subject, Tint, Title, UiColors, UiFamily, changes},
    sessions,
    widget::{Drawn, Slot},
};
use ottertty_proto::api::{PaneInfo, State, TabInfo};
use ottertty_vt::Appearance;

/// The width of a border that only a rule or the focus asks for.
const THIN: f32 = 2.;

/// The colors of the window, made of a theme and a look.
pub(crate) struct Colors {
    /// Of the text outside of the panes.
    pub(crate) fg: Hsla,
    pub(crate) bg: Hsla,
    /// The colors of the theme.
    pub(crate) basic: [Hsla; 16],
    pub(crate) accent: Hsla,
    pub(crate) bar: Hsla,
    pub(crate) backdrop: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) border: Hsla,
    pub(crate) hover: Option<Hsla>,
    /// Error, done, blocked, working, idle.
    states: [Hsla; 5],
    /// The theme's own color for text.
    foreground: Hsla,
}

impl Colors {
    /// `accent` picks the session's color among the theme's.
    pub(crate) fn new(theme: &Appearance, ui: &UiColors, accent: impl FnOnce(&[Hsla; 16]) -> Hsla) -> Colors {
        let (foreground, bg) = (color(theme.foreground), color(theme.background));
        let basic = std::array::from_fn(|i| color(theme.palette[i]));
        let mut c = Colors {
            fg: foreground,
            bg,
            accent: accent(&basic),
            basic,
            // Until they are known; one may be made of another one.
            bar: bg,
            backdrop: bg,
            muted: foreground,
            border: foreground,
            hover: None,
            states: [foreground; 5],
            foreground,
        };
        if let Some(accent) = &ui.accent {
            c.accent = c.tint(accent);
        }
        c.bar = c.tint(&ui.bar);
        c.backdrop = c.tint(&ui.backdrop);
        c.muted = c.tint(&ui.muted);
        c.border = c.tint(&ui.border);
        c.hover = ui.hover.as_ref().map(|h| c.tint(h));
        c.states = [&ui.error, &ui.done, &ui.blocked, &ui.working, &ui.idle].map(|t| c.tint(t));
        c.fg = c.tint(&ui.text);
        c
    }

    pub(crate) fn tint(&self, tint: &Tint) -> Hsla {
        match tint {
            Tint::Accent => self.accent,
            Tint::Foreground => self.foreground,
            Tint::Background => self.bg,
            Tint::Muted => self.muted,
            Tint::Border => self.border,
            Tint::Bar => self.bar,
            Tint::Status(s) => self.state(*s),
            Tint::Palette(i) => self.basic[*i],
            Tint::Exact(rgb) => color(*rgb),
            Tint::Alpha(of, alpha) => self.tint(of).opacity(*alpha),
            Tint::Mix(a, b, share) => blend(self.tint(a), self.tint(b), *share),
        }
    }

    pub(crate) fn state(&self, s: State) -> Hsla {
        self.states[match s {
            State::Error => 0,
            State::Done => 1,
            State::Blocked => 2,
            State::Working => 3,
            State::Idle => 4,
        }]
    }

    fn paint(&self, paint: &Paint) -> Background {
        match paint {
            Paint::Plain(tint) => self.tint(tint).into(),
            Paint::Gradient(from, to, angle) => {
                linear_gradient(*angle, linear_color_stop(self.tint(from), 0.), linear_color_stop(self.tint(to), 1.))
            }
        }
    }

    /// A border along the inside of the element it is put into. It takes no clicks and no room.
    pub(crate) fn border(&self, paint: &Paint, width: f32, radius: f32) -> impl IntoElement + use<> {
        let frame = div().absolute().inset_0();
        match paint {
            Paint::Plain(tint) => frame.border(px(width)).border_color(self.tint(tint)).rounded(px(radius)),
            // Elements have borders of one color only.
            Paint::Gradient(..) => {
                let paint = self.paint(paint);
                let ring = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                    if let Ok(path) = ring(bounds, px(width), px(radius)) {
                        window.paint_path(path, paint);
                    }
                };
                frame.child(canvas(|_, _, _| (), ring).size_full())
            }
        }
    }
}

/// The outline of a rounded rectangle, inside of it.
fn ring(bounds: Bounds<Pixels>, width: Pixels, radius: Pixels) -> Result<gpui::Path> {
    let b = bounds.inset(width / 2.);
    let r = (radius - width / 2.).max(px(0.)).min(b.size.width / 2.).min(b.size.height / 2.);
    let (l, t, right, bottom) = (b.left(), b.top(), b.right(), b.bottom());
    let mut path = PathBuilder::stroke(width);
    path.move_to(point(l + r, t));
    let mut corner = |line: Point<Pixels>, end: Point<Pixels>| {
        path.line_to(line);
        if r > px(0.) {
            path.arc_to(point(r, r), px(0.), false, true, end);
        }
    };
    corner(point(right - r, t), point(right, t + r));
    corner(point(right, bottom - r), point(right - r, bottom));
    corner(point(l + r, bottom), point(l, bottom - r));
    corner(point(l, t + r), point(l + r, t));
    path.close();
    path.build()
}

/// What a terminal needs to know to fit its frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Dress {
    /// Instead of the window's theme.
    pub theme: Option<Appearance>,
    pub padding: f32,
    /// Of the corners at the top and at the bottom.
    pub radius: (f32, f32),
    /// How solid it paints its background. None leaves that to the window, as painting it
    /// twice would stack the transparency on itself.
    pub backed: Option<f32>,
    /// Behind selected text, and the text itself, if the settings say so.
    pub selection: Option<Hsla>,
    pub selection_text: Option<Hsla>,
}

impl Dress {
    /// The space around the text. It never reaches into round corners.
    pub(crate) fn pad(&self) -> Pixels {
        px(self.padding.max(self.radius.0.max(self.radius.1) * 0.3))
    }

    pub(crate) fn corners(&self) -> Corners<Pixels> {
        let (top, bottom) = (px(self.radius.0), px(self.radius.1));
        Corners { top_left: top, top_right: top, bottom_left: bottom, bottom_right: bottom }
    }
}

/// What is above a pane.
pub(crate) enum Above {
    Text(String),
    Widget(Drawn),
}

/// How one pane looks, after the look and the rules.
pub(crate) struct Worn {
    pub dress: Dress,
    /// Drawn over the edge of the pane.
    pub border: Option<(Paint, f32)>,
    /// A rule asked for the border.
    pub ruled: bool,
    /// The room that the border takes.
    pub inset: f32,
    pub title: Option<Above>,
    pub dim: f32,
    pub opacity: f32,
    /// A line at the top marks the focus.
    pub line: bool,
}

impl WindowView {
    /// `alone`: no other pane is next to it.
    pub(crate) fn worn(
        &self,
        pane: &PaneInfo,
        tab: &TabInfo,
        (floating, alone): (bool, bool),
        colors: &Colors,
        cx: &App,
    ) -> Worn {
        let config = &cx.global::<Settings>().config;
        let (look, window) = (&config.ui.panes, &config.window);
        let focused = pane.id == tab.active_pane;
        let change = if config.rules.is_empty() {
            Default::default()
        } else {
            let hosts: Vec<_> = [servers::called(&self.here, cx), servers::called_short(&self.here, cx)]
                .into_iter()
                .flatten()
                .chain(self.here.host().map(|h| h.to_string()))
                .collect();
            let session = self.workspace.as_ref().map(|w| sessions::name(&w.session)).unwrap_or_default();
            let subject = Subject {
                command: &pane.command,
                directory: &pane.directory,
                title: &pane.title,
                hosts: &hosts,
                session: &session,
                status: pane.status.as_ref().map(|s| s.state),
                floating,
                focused,
            };
            changes(&config.rules, &subject)
        };
        let marked = focused && look.focus == Focus::Border && !alone;
        let ruled = change.border_color.is_some();
        let border = match change.border_color {
            Some(own) => Some((own, if look.border > 0. { look.border } else { THIN })),
            None if look.border > 0. => {
                let active = focused && look.focus == Focus::Border;
                Some((if active { &look.border_color } else { &look.inactive_border }.clone(), look.border))
            }
            None => marked.then(|| (look.border_color.clone(), THIN)),
        };
        // Panes that lie apart from each other have a background of their own.
        let apart = look.gap_in > 0. || look.gap_out > 0. || look.border > 0. || look.radius > 0.;
        let own = apart || change.theme.is_some() || config.ui.colors.backdrop != Tint::Background;
        let title = match (change.title, &look.title) {
            (Some(title), _) => Some(Above::Text(title)),
            (None, Title::No) => None,
            (None, Title::Yes) => Some(Above::Text(tab_name_of(pane))),
            (None, Title::Own(_)) => match self.widgets.shown.get(&Slot::Pane(pane.id.clone())) {
                Drawn::Nothing => None,
                drawn => Some(Above::Widget(drawn.clone())),
            },
        };
        let inner = (look.radius - look.border).max(0.);
        Worn {
            dress: Dress {
                theme: change.theme,
                padding: change.padding.unwrap_or(window.padding),
                radius: (if title.is_some() { 0. } else { inner }, inner),
                backed: (own || window.opacity >= 1.).then_some(window.opacity),
                selection: config.ui.colors.selection.as_ref().map(|t| colors.tint(t)),
                selection_text: config.ui.colors.selection_text.as_ref().map(|t| colors.tint(t)),
            },
            border,
            ruled,
            inset: look.border,
            title,
            dim: change.dim.unwrap_or(if focused { 0. } else { window.dim }),
            opacity: change.opacity.unwrap_or(if focused { 1. } else { look.inactive_opacity }),
            line: focused && look.focus == Focus::Line && !alone,
        }
    }
}

/// The font of everything but the terminals. None is the system's.
pub(crate) fn family(settings: &Settings) -> Option<SharedString> {
    match &settings.config.ui.font.family {
        UiFamily::System => None,
        UiFamily::Terminal => Some(settings.family()),
        UiFamily::Named(name) => Some(name.clone().into()),
    }
}
