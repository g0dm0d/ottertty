//! Draws what the widgets of the settings return, and the parts of the window made of them.
use crate::{
    dress::Colors,
    servers,
    settings::Settings,
    window::{WindowView, tab_name},
};
use gpui::{prelude::FluentBuilder, *};
use ottertty_client::{
    inbox::urgency,
    look::{Edge, Position, StatusBar, Tabs, Ui},
    sessions,
    widget::{
        AgentNote, Click, Context as Known, Drawn, Kind, Node, PaneNote, Place, SessionNote, Shown, Slot, TabNote,
        Widget,
    },
};
use ottertty_proto::api::{PaneInfo, State};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The height of the system's title bar, where its buttons are.
pub(crate) const TITLEBAR: Pixels = px(28.);
/// The room for the buttons of the system.
const LIGHTS: Pixels = px(76.);
/// The least time between two runs of the widgets.
const PAUSE: Duration = Duration::from_millis(50);
/// How often the branch of the focused pane is looked up.
const BRANCH: Duration = Duration::from_secs(2);

/// What the widgets of a window came to, and when they run again.
#[derive(Default)]
pub(crate) struct Widgets {
    pub shown: Shown,
    ran: Option<Instant>,
    /// Draws the window again when a widget may have changed by itself.
    wake: Option<Task<()>>,
    /// Of the directory, as last seen.
    branch: Option<(String, Option<String>)>,
    looking: Option<Task<()>>,
    /// How far down the system's buttons are.
    lights: Option<Pixels>,
}

fn word(s: State) -> &'static str {
    match s {
        State::Blocked => "blocked",
        State::Error => "error",
        State::Done => "done",
        State::Working => "working",
        State::Idle => "idle",
    }
}

fn status(p: &PaneInfo) -> Option<State> {
    p.status.as_ref().map(|s| s.state)
}

/// The branch that is checked out where the directory is, or the start of a commit.
fn branch(directory: &Path) -> Option<String> {
    let git = directory.ancestors().map(|d| d.join(".git")).find(|g| g.exists())?;
    let git = if git.is_file() {
        // A worktree has a file that names the place.
        let text = std::fs::read_to_string(&git).ok()?;
        let place = PathBuf::from(text.strip_prefix("gitdir:")?.trim());
        if place.is_absolute() { place } else { git.parent()?.join(place) }
    } else {
        git
    };
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    let name = head.strip_prefix("ref: refs/heads/").map(str::to_owned);
    name.or_else(|| head.get(..8).map(str::to_owned))
}

impl WindowView {
    /// What widgets can know now.
    fn known(&self, cx: &App) -> Known {
        let Some(w) = &self.workspace else { return Known::default() };
        let tab = w.tab();
        let states = |panes: &[PaneInfo]| panes.iter().filter_map(status).max_by_key(|s| urgency(*s)).map(word);
        let session = |host: Option<String>, s: &ottertty_proto::api::SessionInfo| {
            let current = s.current().and_then(|t| t.panes.iter().find(|p| p.id == t.active_pane));
            SessionNote {
                id: s.id.clone(),
                name: sessions::name(s),
                directory: current.map(|p| p.directory.clone()).unwrap_or_default(),
                host,
                status: s.panes().filter_map(status).max_by_key(|s| urgency(*s)).map(word),
            }
        };
        let host = servers::called_short(&self.here, cx);
        let mut sessions: Vec<_> =
            self.sessions().iter().map(|(at, s)| session(servers::called_short(at, cx), s)).collect();
        // The shown one is known better than the list, and before it.
        let shown = session(host.clone(), &w.session);
        match sessions.iter_mut().find(|s| s.id == shown.id) {
            Some(s) => *s = shown,
            None => sessions.push(shown),
        }
        let all = self.sessions();
        let agents = all.iter().flat_map(|(_, s)| s.panes().map(move |p| (s, p))).filter_map(|(s, p)| {
            let status = p.status.as_ref()?;
            Some(AgentNote {
                app: ottertty_client::inbox::app(p, status),
                title: status.title.clone(),
                message: status.message.clone(),
                status: word(status.state),
                progress: status.progress,
                pane: p.id.clone(),
                session: s.id.clone(),
            })
        });
        let branch = |p: &PaneInfo| self.widgets.branch.as_ref().filter(|(d, _)| *d == p.directory)?.1.clone();
        Known {
            mode: match () {
                () if tab.floating.is_some() => "floating",
                () if tab.zoomed => "zoomed",
                () => "normal",
            },
            host,
            waiting: self.waiting(),
            session: w.session.id.clone(),
            sessions,
            agents: agents.collect(),
            tabs: w
                .session
                .tabs
                .iter()
                .map(|t| TabNote {
                    id: t.id.clone(),
                    title: tab_name(t),
                    active: t.id == tab.id,
                    zoomed: t.zoomed,
                    floating: !t.floats.is_empty(),
                    status: states(&t.panes),
                    pane: t.active_pane.clone(),
                })
                .collect(),
            panes: tab
                .panes
                .iter()
                .map(|p| PaneNote {
                    id: p.id.clone(),
                    command: p.command.clone(),
                    directory: p.directory.clone(),
                    title: p.title.clone(),
                    active: p.id == tab.active_pane,
                    floating: tab.floats.contains(&p.id),
                    status: status(p).map(word),
                    branch: if p.id == tab.active_pane { branch(p) } else { None },
                })
                .collect(),
        }
    }

    /// Runs the widgets if something has changed, but not too often.
    pub(crate) fn run_widgets(&mut self, ui: &Ui, window: &mut Window, cx: &mut Context<Self>) {
        if !ui.has_widgets() || self.workspace.is_none() {
            self.widgets.wake = None;
            return;
        }
        self.look_up_branch(window, cx);
        let known = self.known(cx);
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let now = time.as_secs();
        if self.widgets.shown.is_old(ui, &known, now) {
            let wait = self.widgets.ran.map_or(Duration::ZERO, |r| PAUSE.saturating_sub(r.elapsed()));
            if !wait.is_zero() {
                return self.widgets.wake = Some(Self::draw_after(wait, cx));
            }
            let mut shown = std::mem::take(&mut self.widgets.shown);
            let start = Instant::now();
            cx.global::<Settings>().loaded.draw(ui, &known, now, &mut shown);
            if cx.global::<Settings>().stats {
                eprintln!("widgets ran in {:.1?}", start.elapsed());
            }
            self.widgets.shown = shown;
            self.widgets.ran = Some(Instant::now());
        }
        let next =
            Duration::from_secs(ui.next_run(now)).saturating_sub(Duration::from_nanos(time.subsec_nanos().into()));
        self.widgets.wake = Some(Self::draw_after(next.max(PAUSE), cx));
    }

    fn draw_after(wait: Duration, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
    }

    /// Finds out the branch of the focused pane, off the main thread: a disk may be slow.
    fn look_up_branch(&mut self, _: &Window, cx: &mut Context<Self>) {
        let directory = self.current().directory;
        let known = self.widgets.branch.as_ref().is_some_and(|(d, _)| *d == directory);
        if self.here.host().is_some() || directory.is_empty() || (known && self.widgets.looking.is_some()) {
            return;
        }
        self.widgets.looking = Some(cx.spawn(async move |this, cx| {
            let place = directory.clone();
            let found = cx.background_executor().spawn(async move { branch(Path::new(&place)) }).await;
            let new = Some((directory, found));
            let _ = this.update(cx, |this, cx| {
                if this.widgets.branch != new {
                    this.widgets.branch = new;
                    cx.notify();
                }
            });
            cx.background_executor().timer(BRANCH).await;
            let _ = this.update(cx, |this, cx| {
                this.widgets.looking = None;
                // While nothing else draws the window, nobody would look again.
                if cx.active_window().is_some() {
                    cx.notify();
                }
            });
        }));
    }

    /// The widgets of a place next to each other, if there are any.
    pub(crate) fn place(&self, place: Place, colors: &Colors, cx: &Context<Self>) -> Option<AnyElement> {
        let ui = cx.global::<Settings>().config.ui.clone();
        let (_, widgets): (_, &[Widget]) = ui.places().into_iter().find(|(p, _)| *p == place)?;
        if widgets.is_empty() {
            return None;
        }
        let in_column = matches!(place, Place::SidebarTop | Place::SidebarBottom);
        let all = (0..widgets.len()).map(|i| {
            let drawn = self.widgets.shown.get(&Slot::At(place, i)).clone();
            self.drawn(&drawn, &format!("{place:?} {i}"), colors, cx)
        });
        let all: Vec<_> = all.collect();
        let line = div().flex().gap_2();
        let line = if in_column { line.flex_col() } else { line.h_full().items_center() };
        Some(line.children(all).into_any_element())
    }

    /// The line of widgets, if there are any.
    pub(crate) fn status_bar(&self, look: &StatusBar, colors: &Colors, cx: &Context<Self>) -> Option<Div> {
        if look.position == Position::Hidden || [&look.left, &look.center, &look.right].iter().all(|w| w.is_empty()) {
            return None;
        }
        let size = px(cx.global::<Settings>().config.ui.font.size);
        let part = |w: Option<AnyElement>| div().h_full().flex_1().min_w_0().flex().overflow_hidden().children(w);
        Some(
            div()
                .size_full()
                .flex()
                .px_2()
                .gap_2()
                .bg(colors.bar)
                .text_size(size)
                .text_color(colors.fg)
                .child(part(self.place(Place::StatusLeft, colors, cx)))
                .children(self.place(Place::StatusCenter, colors, cx).map(|w| div().h_full().flex_shrink_0().child(w)))
                .child(part(self.place(Place::StatusRight, colors, cx)).justify_end()),
        )
    }

    /// Whether the system's buttons lie over the window. Only macOS puts them there.
    pub(crate) fn has_lights(&self, window: &Window) -> bool {
        cfg!(target_os = "macos") && self.own_titlebar && !window.is_fullscreen()
    }

    /// What to resize the window by, on a desktop that leaves that to it.
    pub(crate) fn edges(&self, window: &Window) -> Vec<Div> {
        let Decorations::Client { tiling } = window.window_decorations() else { return vec![] };
        if window.is_fullscreen() || window.is_maximized() {
            return vec![];
        }
        let (wide, corner) = (px(4.), px(10.));
        let side = |d: Div, cursor: CursorStyle, edge: ResizeEdge| {
            d.absolute().occlude().cursor(cursor).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            })
        };
        let (across, along) = (CursorStyle::ResizeUpDown, CursorStyle::ResizeLeftRight);
        let (falling, rising) = (CursorStyle::ResizeUpLeftDownRight, CursorStyle::ResizeUpRightDownLeft);
        let square = || div().size(corner);
        let all = [
            (tiling.top, side(div().top_0().left_0().right_0().h(wide), across, ResizeEdge::Top)),
            (tiling.bottom, side(div().bottom_0().left_0().right_0().h(wide), across, ResizeEdge::Bottom)),
            (tiling.left, side(div().left_0().top_0().bottom_0().w(wide), along, ResizeEdge::Left)),
            (tiling.right, side(div().right_0().top_0().bottom_0().w(wide), along, ResizeEdge::Right)),
            (tiling.top || tiling.left, side(square().top_0().left_0(), falling, ResizeEdge::TopLeft)),
            (tiling.top || tiling.right, side(square().top_0().right_0(), rising, ResizeEdge::TopRight)),
            (tiling.bottom || tiling.left, side(square().bottom_0().left_0(), rising, ResizeEdge::BottomLeft)),
            (tiling.bottom || tiling.right, side(square().bottom_0().right_0(), falling, ResizeEdge::BottomRight)),
        ];
        all.into_iter().filter(|(held, _)| !held).map(|(_, d)| d).collect()
    }

    /// The room at the start of the tabs for the system's buttons.
    pub(crate) fn lights(&self, tabs: &Tabs, window: &Window, cx: &App) -> Option<Div> {
        let sidebar = self.sidebar && cx.global::<Settings>().config.ui.sidebar.side == Edge::Left;
        let there = !sidebar && tabs.position != Position::Bottom && self.has_lights(window);
        there.then(|| self.grip().w(LIGHTS).h_full().flex_shrink_0())
    }

    /// Puts the system's buttons in the middle of a bar of this height.
    pub(crate) fn center_lights(&mut self, bar: Pixels, window: &Window) {
        let y = ((bar - px(14.)) / 2.).max(px(0.));
        if self.widgets.lights != Some(y) {
            self.widgets.lights = Some(y);
            #[cfg(target_os = "macos")]
            window.set_traffic_light_position(point(px(12.), y));
            #[cfg(not(target_os = "macos"))]
            let _ = window;
        }
    }

    /// A place to move the window by.
    pub(crate) fn grip(&self) -> Div {
        div().on_mouse_down(MouseButton::Left, |e, window, cx| {
            cx.stop_propagation();
            if e.click_count == 2 { window.titlebar_double_click() } else { window.start_window_move() }
        })
    }

    /// What a widget returned. `id` tells it from others.
    pub(crate) fn drawn(&self, drawn: &Drawn, id: &str, colors: &Colors, cx: &Context<Self>) -> AnyElement {
        match drawn {
            Drawn::Nothing => Empty.into_any_element(),
            Drawn::Tree(node) => element(node, id, colors, cx),
            Drawn::Broken(why) => div()
                .id(SharedString::from(id.to_owned()))
                .flex_shrink_0()
                .text_color(colors.state(State::Error))
                .child("✕")
                .tooltip(tip(format!("A widget doesn't work: {why}"), colors))
                .into_any_element(),
        }
    }
}

/// What appears under the mouse.
struct Tip(SharedString, Hsla, Hsla);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let look = div().px_2().py_1().max_w(px(400.)).rounded(px(5.)).border_1().border_color(self.1.opacity(0.2));
        look.bg(self.2).text_color(self.1).text_size(px(12.)).child(self.0.clone())
    }
}

fn tip(text: String, colors: &Colors) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (text, fg, bg) = (SharedString::from(text), colors.fg, colors.bg);
    move |_, cx| cx.new(|_| Tip(text.clone(), fg, bg)).into()
}

fn clicked(
    click: &Click,
    cx: &Context<WindowView>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static + use<> {
    let click = click.clone();
    let view = cx.weak_entity();
    move |_, window, cx| {
        cx.stop_propagation();
        let _ = view.update(cx, |this, cx| {
            let effects = cx.global::<Settings>().loaded.click(&click, this.current());
            this.take_effects(effects, window, cx);
        });
    }
}

fn element(node: &Node, id: &str, colors: &Colors, cx: &Context<WindowView>) -> AnyElement {
    let s = &node.style;
    let size = px(s.size.unwrap_or(14.));
    // Drawings don't take over the color of what they are in, so it is told to them.
    let paint = s.color.as_ref().map(|c| colors.tint(c));
    let button = node.kind == Kind::Button;
    let children = node.children.iter().enumerate().map(|(i, n)| {
        let mut n = n.clone();
        if n.style.color.is_none() {
            n.style.color.clone_from(&s.color);
        }
        element(&n, &format!("{id}.{i}"), colors, cx)
    });
    let children: Vec<_> = children.collect();
    let inside = match &node.kind {
        Kind::Icon(drawing) => svg()
            .data(drawing.as_bytes())
            .size(size)
            .flex_shrink_0()
            .text_color(paint.unwrap_or(colors.fg))
            .into_any_element(),
        Kind::IconFile(path) => svg()
            .external_path(path.to_string_lossy().into_owned())
            .size(size)
            .flex_shrink_0()
            .text_color(paint.unwrap_or(colors.fg))
            .into_any_element(),
        Kind::Image(path) => img(path.clone()).h(size).into_any_element(),
        Kind::Text(text) => div().whitespace_nowrap().child(text.clone()).into_any_element(),
        Kind::Progress(share) => div()
            .w_full()
            .h(px(4.))
            .rounded_full()
            .bg(colors.fg.opacity(0.15))
            .child(div().h_full().w(relative(*share)).rounded_full().bg(paint.unwrap_or(colors.accent)))
            .into_any_element(),
        Kind::Space => Empty.into_any_element(),
        Kind::Row | Kind::Column | Kind::Button => Empty.into_any_element(),
    };
    let group = matches!(node.kind, Kind::Row | Kind::Column | Kind::Button);
    let (sides, ends) = s.padding.unwrap_or(if button { (6., 2.) } else { (0., 0.) });
    let radius = s.radius.unwrap_or(if button { 5. } else { 0. });
    let hover = match (&s.hover_background, button) {
        (Some(own), _) => Some(colors.tint(own)),
        (None, true) => Some(colors.hover.unwrap_or(colors.fg.opacity(0.1))),
        (None, false) => None,
    };
    let hover_color = s.hover_color.as_ref().map(|c| colors.tint(c));
    div()
        .id(SharedString::from(id.to_owned()))
        .flex()
        .when(node.kind != Kind::Column, |d| d.items_center())
        .when(node.kind == Kind::Column, |d| d.flex_col())
        .when(node.kind == Kind::Space && s.width.is_none(), |d| d.flex_1())
        .when(node.kind != Kind::Space, |d| d.flex_shrink_0())
        .px(px(sides))
        .py(px(ends))
        .rounded(px(radius))
        .when_some(s.gap, |d, gap| d.gap(px(gap)))
        .when_some(s.width, |d, width| d.w(px(width)))
        .when_some(paint, |d, paint| d.text_color(paint))
        .when_some(s.background.as_ref(), |d, b| d.bg(colors.tint(b)))
        .when_some(s.border.as_ref(), |d, b| d.border_1().border_color(colors.tint(b)))
        .when_some(s.size.filter(|_| matches!(node.kind, Kind::Text(_)) || group), |d, size| d.text_size(px(size)))
        .when_some(s.bold, |d, bold| d.font_weight(if bold { FontWeight::BOLD } else { FontWeight::NORMAL }))
        .when_some(hover, |d, hover| d.hover(move |d| d.bg(hover)))
        .when_some(hover_color, |d, color| d.hover(move |d| d.text_color(color)))
        .when_some(s.tooltip.clone(), |d, text| d.tooltip(tip(text, colors)))
        .when_some(node.on_click.as_ref(), |d, c| d.cursor_pointer().on_mouse_down(MouseButton::Left, clicked(c, cx)))
        .when_some(node.on_right_click.as_ref(), |d, c| d.on_mouse_down(MouseButton::Right, clicked(c, cx)))
        .map(|d| if group { d.children(children) } else { d.child(inside) })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::branch;

    #[test]
    fn it_finds_the_branch() {
        let dir = std::env::temp_dir().join(format!("ottertty-branch-{}", std::process::id()));
        let (repo, tree) = (dir.join("repo"), dir.join("tree/src"));
        let git = repo.join(".git/worktrees/tree");
        std::fs::create_dir_all(&git).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/fix/a\n").unwrap();
        std::fs::write(git.join("HEAD"), "0123456789abcdef\n").unwrap();
        std::fs::write(dir.join("tree/.git"), format!("gitdir: {}\n", git.display())).unwrap();
        let found = (branch(&repo), branch(&tree), branch(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, (Some("fix/a".into()), Some("01234567".into()), None));
    }
}
