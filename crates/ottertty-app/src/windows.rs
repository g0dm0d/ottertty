//! All windows of the app, and what they have to know about each other.
use crate::{
    dress::Dress,
    menu::NewWindow,
    palette::Item,
    rows::Fonts,
    servers, session,
    settings::{self, Settings},
    widgets::TITLEBAR,
    window::{Pick, Start, WindowView},
};
use futures::{StreamExt, channel::mpsc};
use gpui::*;
use ottertty_client::{
    Address,
    config::{self, Config, Extent, Opening, Shown, TabBar},
    hosts,
    look::Position,
    places,
    places::Place,
    running::{First, Request},
    sessions,
};
use ottertty_server::paths;
use std::{path::PathBuf, time::Duration};

/// How often the settings file is checked for changes.
const RELOAD: Duration = Duration::from_secs(1);
/// A window that is dragged changes its place all the time.
const SAVE: Duration = Duration::from_millis(500);
/// How far a new window is from the one before.
const STEP: Pixels = px(28.);

struct Open {
    window: AnyWindowHandle,
    view: WeakEntity<WindowView>,
    shown: Option<(Address, String)>,
    /// The focused pane, if the user has this window in front of them.
    looking: Option<String>,
    screen: Option<String>,
    bounds: Bounds<Pixels>,
}

#[derive(Default)]
pub struct Windows {
    /// In the order they were opened.
    all: Vec<Open>,
    /// Whether they will be written in a moment.
    saving: bool,
}

impl Global for Windows {}

/// Where a window goes: on which screen, and where there.
type Spot = Option<(DisplayId, Bounds<Pixels>)>;

/// Sets up what all windows share, and says which ones were there the last time.
pub fn begin(cx: &mut App) -> Vec<(Start, Place)> {
    cx.set_global(Windows::default());
    servers::load_names(cx);
    cx.on_window_closed(|cx, closed| {
        let windows = cx.global_mut::<Windows>();
        windows.all.retain(|w| w.window.window_id() != closed);
        if windows.all.is_empty() {
            // What was closed last is there again the next time.
            return cx.quit();
        }
        save(cx);
        cx.refresh_windows();
    })
    .detach();
    cx.spawn(async move |cx| reload(cx).await).detach();
    let (Some(file), Ok(home)) = (file(), Address::local()) else { return vec![] };
    // A server that isn't running yet restores its sessions, so it has to start first.
    let saved = places::load(&file);
    let here = saved.iter().any(|p| p.server(&home) == Some(home.clone()));
    let there: Vec<String> = if here && session::open(&home, None).is_ok() {
        session::list(&home).unwrap_or_default().into_iter().map(|s| s.id).collect()
    } else {
        vec![]
    };
    let start = |p: Place| {
        let at = p.server(&home)?;
        if at.host().is_some() {
            return Some((Start::Far(at, Some(p.session.clone())), p));
        }
        there.contains(&p.session).then(|| (Start::Session(at, p.session.clone()), p))
    };
    saved.into_iter().filter_map(start).collect()
}

fn file() -> Option<PathBuf> {
    paths::socket().ok().map(|s| paths::windows_file(&s))
}

/// Opens a window. `place` is where it was the last time.
pub fn open(
    start: Start,
    place: Option<&Place>,
    problems: Vec<String>,
    first: bool,
    cx: &mut App,
) -> impl Future<Output = Result<WindowHandle<WindowView>>> + use<> {
    let spot = place.and_then(|p| old_spot(p, cx)).or_else(|| next_spot(cx));
    let Opening { remember_size, start: shown, .. } = cx.global::<Settings>().config.opening;
    let wanted = first_size(1., cx);
    // Whether the size is one from the settings and not one that a window had.
    let set = spot.is_none() || !remember_size;
    let bounds = match spot {
        Some((_, old)) if remember_size => old,
        Some((_, old)) => Bounds::new(old.origin, wanted),
        None => Bounds::centered(None, wanted, cx),
    };
    let own_titlebar = cx.global::<Settings>().config.ui.titlebar_hidden;
    let titlebar = TitlebarOptions {
        title: Some("ottertty".into()),
        appears_transparent: own_titlebar,
        ..TitlebarOptions::default()
    };
    let options = WindowOptions {
        window_bounds: Some(match shown {
            Shown::Normal => WindowBounds::Windowed(bounds),
            Shown::Maximized => WindowBounds::Maximized(bounds),
            Shown::Fullscreen => WindowBounds::Fullscreen(bounds),
        }),
        display_id: spot.map(|(d, _)| d),
        titlebar: Some(titlebar),
        window_decorations: Some(if own_titlebar { WindowDecorations::Client } else { WindowDecorations::Server }),
        // On Linux it joins the window with ottertty.desktop: its name and icon in docks and switchers.
        app_id: Some("ottertty".into()),
        ..WindowOptions::default()
    };
    cx.open_window(options, move |window, cx| {
        // Cells are whole pixels of the screen, which only the window knows.
        let exact = first_size(window.scale_factor(), cx);
        if set && shown == Shown::Normal && exact != wanted {
            window.resize(exact);
        }
        cx.new(|cx| WindowView::new(start, problems, (first, own_titlebar), window, cx))
    })
}

/// The size from the settings, on a screen with this scale.
fn first_size(scale: f32, cx: &App) -> Size<Pixels> {
    let settings = cx.global::<Settings>();
    let c = &settings.config;
    let (cell, _) = Fonts::measure(cx.text_system(), &settings.family(), settings.font_size, c.line_height, scale);
    let around = around(c);
    let extent = |e: Extent, cell: Pixels, around: f32| match e {
        Extent::Points(n) => px(n),
        // A bit more, so that rounding doesn't cost a cell.
        Extent::Cells(n) => (cell * f32::from(n) + px(around)).ceil(),
    };
    size(extent(c.opening.width, cell.width, around.width), extent(c.opening.height, cell.height, around.height))
}

/// What a window with one pane has besides the cells: bars, borders and gaps.
fn around(c: &Config) -> Size<f32> {
    let (ui, panes) = (&c.ui, &c.ui.panes);
    let pad =
        Dress { padding: c.window.padding, radius: ((panes.radius - panes.border).max(0.), 0.), ..Dress::default() };
    let frame = (f32::from(pad.pad()) + panes.border + panes.gap_out) * 2.;
    let tabs = if ui.tabs.position == Position::Hidden || c.tab_bar == TabBar::Auto { 0. } else { ui.tabs.height };
    let status = &ui.status;
    let widgets = !(status.left.is_empty() && status.center.is_empty() && status.right.is_empty());
    let mut all = size(frame, frame + tabs + if widgets { status.height } else { 0. });
    if c.sidebar {
        all.width += ui.sidebar.width;
    }
    // The strip to take the window by, see `WindowView::render`.
    if cfg!(target_os = "macos") && ui.titlebar_hidden && (tabs == 0. || ui.tabs.position == Position::Bottom) {
        all.height += f32::from(TITLEBAR);
    }
    all
}

/// The same place as before, if that screen is there and still shows it.
fn old_spot(place: &Place, cx: &App) -> Spot {
    let [x, y, w, h] = place.area.map(px);
    let bounds = Bounds::new(point(x, y), size(w, h));
    let display = cx.displays().into_iter().find(|d| d.uuid().ok().map(|u| u.to_string()) == place.screen)?;
    // The title bar has to stay within reach.
    let title = Bounds::new(bounds.origin, size(w, px(30.)));
    let seen = title.intersect(&display.bounds()).size;
    (seen.width >= px(100.) && seen.height >= px(20.)).then(|| (display.id(), bounds))
}

/// Next to the window in front.
fn next_spot(cx: &App) -> Spot {
    let all = &cx.global::<Windows>().all;
    let from = all.iter().find(|w| w.looking.is_some()).or(all.last())?;
    let display = cx.displays().into_iter().find(|d| d.uuid().ok().map(|u| u.to_string()) == from.screen)?;
    let (screen, mut bounds) = (display.visible_bounds(), from.bounds);
    bounds.origin += point(STEP, STEP);
    // Back to the corner instead of off the screen.
    if bounds.right() > screen.right() || bounds.bottom() > screen.bottom() {
        bounds.origin = screen.origin;
    }
    Some((display.id(), bounds))
}

/// Notes what a window shows and where it is. Every window calls it when that may have changed.
pub fn note(view: &WindowView, window: &Window, cx: &mut Context<WindowView>) {
    let shown = view.workspace.as_ref().map(|w| (view.here.clone(), w.session.id.clone()));
    let looking = window.is_window_active().then(|| view.workspace.as_ref().map(|w| w.pane().to_owned())).flatten();
    let screen = window.display(cx).and_then(|d| d.uuid().ok()).map(|u| u.to_string());
    // A window is opened with the size of its content, but tells its own with the title bar.
    let bounds = match window.window_bounds() {
        WindowBounds::Windowed(b) => Bounds::new(b.origin, window.viewport_size()),
        other => other.get_bounds(),
    };
    let (handle, view) = (window.window_handle(), cx.weak_entity());
    let now = Open { window: handle, view, shown, looking, screen, bounds };
    let all = &mut cx.global_mut::<Windows>().all;
    let moved = match all.iter_mut().find(|w| w.window == handle) {
        Some(w) => {
            let moved = (&w.shown, &w.screen, w.bounds) != (&now.shown, &now.screen, now.bounds);
            *w = now;
            moved
        }
        None => {
            all.push(now);
            true
        }
    };
    if moved {
        save(cx);
    }
}

/// Remembers the windows in a moment.
fn save(cx: &mut App) {
    if cx.global::<Windows>().saving {
        return;
    }
    cx.global_mut::<Windows>().saving = true;
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SAVE).await;
        let Some(write) = cx.update(|cx| {
            cx.global_mut::<Windows>().saving = false;
            places(cx).zip(file())
        }) else {
            return;
        };
        let write = async move { places::save(&write.1, &write.0) };
        if let Err(e) = cx.background_executor().spawn(write).await {
            eprintln!("ottertty-app: can't remember the windows: {e:#}");
        }
    })
    .detach();
}

/// None while a window has nothing to show yet: it would be forgotten.
fn places(cx: &App) -> Option<Vec<Place>> {
    let all = &cx.global::<Windows>().all;
    let place = |w: &Open| {
        let (at, session) = w.shown.clone()?;
        let b = w.bounds;
        let area = [b.origin.x, b.origin.y, b.size.width, b.size.height].map(f32::from);
        Some(Place::new(&at, session, w.screen.clone(), area))
    };
    all.iter().map(place).collect::<Option<Vec<_>>>().filter(|p| !p.is_empty())
}

/// The windows in the order they were opened.
pub fn handles(cx: &App) -> Vec<AnyWindowHandle> {
    cx.global::<Windows>().all.iter().map(|w| w.window).collect()
}

/// The windows with what is in them.
pub fn views(cx: &App) -> Vec<(AnyWindowHandle, WeakEntity<WindowView>)> {
    cx.global::<Windows>().all.iter().map(|w| (w.window, w.view.clone())).collect()
}

/// The pane the user looks at, in whichever window.
pub fn looking(cx: &App) -> Option<String> {
    cx.global::<Windows>().all.iter().find_map(|w| w.looking.clone())
}

/// Whether this window speaks for all of them, so that a notification comes only once.
pub fn speaks(window: &Window, cx: &App) -> bool {
    cx.global::<Windows>().all.first().is_none_or(|w| w.window == window.window_handle())
}

/// The sessions that other windows show.
pub fn elsewhere(window: &Window, cx: &App) -> Vec<String> {
    let others = cx.global::<Windows>().all.iter().filter(|w| w.window != window.window_handle());
    others.filter_map(|w| w.shown.as_ref().map(|(_, s)| s.clone())).collect()
}

/// Does something in every window but one, once that one is done with what it is doing.
pub fn each(
    but: Option<AnyWindowHandle>,
    cx: &mut App,
    mut act: impl FnMut(&mut WindowView, &mut Window, &mut Context<WindowView>) + 'static,
) {
    cx.defer(move |cx| {
        let all = &cx.global::<Windows>().all;
        let others: Vec<_> = all.iter().filter(|w| Some(w.window) != but).map(|w| (w.window, w.view.clone())).collect();
        for (window, view) in others {
            let _ = window.update(cx, |_, window, cx| view.update(cx, |v, cx| act(v, window, cx)));
        }
    });
}

/// Brings the window of a session to the front, or opens one.
pub fn present(at: Address, session: String, cx: &mut App) {
    let wanted = (at, session);
    let found = cx.global::<Windows>().all.iter().find(|w| w.shown.as_ref() == Some(&wanted)).map(|w| w.window);
    cx.defer(move |cx| match found {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => {
            let (at, id) = wanted;
            let start = if at.host().is_some() { Start::Far(at, Some(id)) } else { Start::Session(at, id) };
            let opening = open(start, None, vec![], false, cx);
            cx.spawn(async move |_| {
                if let Err(e) = opening.await {
                    eprintln!("ottertty-app: can't open a window: {e:#}");
                }
            })
            .detach();
        }
    });
}

/// Shows the sessions that `ottertty open` and other starts of the app ask for.
pub fn take_requests(first: First, cx: &mut App) {
    let (tx, mut rx) = mpsc::unbounded();
    // On another thread, and an error goes back to whoever asked.
    let act = move |r: Request| {
        let at = r.host.map_or_else(Address::local, |h| hosts::parse(&h))?;
        let session = session::open(&at, r.session.as_deref())?;
        Ok(tx.unbounded_send((at, session.id))?)
    };
    if let Err(e) = first.listen(act) {
        eprintln!("ottertty-app: other programs can't open windows here: {e:#}");
        return;
    }
    cx.spawn(async move |cx| {
        while let Some((at, session)) = rx.next().await {
            cx.update(|cx| {
                cx.activate(true);
                present(at, session, cx);
            });
        }
    })
    .detach();
    // Before it quits, so that a request doesn't come too late to be heard.
    let mut first = Some(first);
    cx.on_app_quit(move |_| {
        first.take();
        async {}
    })
    .detach();
}

/// Goes to a pane a notification was about, in the window that has it, if any.
pub fn reveal(pane: String, cx: &mut App) {
    let all: Vec<_> = cx.global::<Windows>().all.iter().map(|w| (w.window, w.view.clone())).collect();
    let has = |v: &WeakEntity<WindowView>| {
        v.read_with(cx, |v, _| v.workspace.as_ref().is_some_and(|w| w.session.panes().any(|p| p.id == pane)))
            .unwrap_or(false)
    };
    let active = cx.active_window();
    let best = all.iter().find(|(_, v)| has(v)).or(all.iter().find(|(w, _)| Some(*w) == active)).or(all.first());
    if let Some((window, view)) = best.cloned() {
        let _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            let _ = view.update(cx, |v, cx| v.go(&pane, window, cx));
        });
    }
}

/// Follows the settings file as long as the app runs.
async fn reload(cx: &mut AsyncApp) {
    let mut last = config::stamp();
    loop {
        cx.background_executor().timer(RELOAD).await;
        let now = cx.background_executor().spawn(async { config::stamp() }).await;
        if now == last {
            continue;
        }
        last = now;
        cx.update(|cx| {
            let old = cx.global::<Settings>().config.clone();
            let problems = settings::load(cx);
            let new = &cx.global::<Settings>().config;
            let sidebar = (new.sidebar != old.sidebar).then_some(new.sidebar);
            if new.restore != old.restore {
                // The server here was told already.
                for at in servers::remembered().all() {
                    let restore = new.restore.clone();
                    cx.background_executor().spawn(async move { settings::tell(&at, restore) }).detach();
                }
            }
            each(None, cx, move |view, window, cx| view.settings_changed(problems.clone(), sidebar, window, cx));
        });
    }
}

impl WindowView {
    /// Opens a window with a new session on the computer of the shown one.
    pub(crate) fn new_window(&mut self, _: &NewWindow, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.here.clone();
        let to = at.clone();
        let create = cx.background_executor().spawn(async move { session::create(&to) });
        cx.spawn_in(window, async move |this, cx| {
            let created = create.await;
            let _ = this.update(cx, |this, cx| match created {
                Ok(s) => present(at, s.id, cx),
                Err(e) => this.say(format!("Can't start a session: {e:#}."), cx),
            });
        })
        .detach();
    }

    /// Asks which session to show in a window of its own.
    pub(crate) fn session_in_window(
        &mut self,
        _: &crate::menu::SessionInWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let shown = self.workspace.as_ref().map(|w| w.session.id.clone());
        let others = self.sessions().into_iter().filter(|(_, s)| Some(&s.id) != shown.as_ref());
        let item = |(at, s): (Address, _)| Item {
            title: sessions::name(&s),
            note: servers::called_short(&at, cx).unwrap_or_default(),
            value: Pick::Window(at, s.id),
        };
        let items: Vec<_> = others.map(item).collect();
        if items.is_empty() {
            return self.say("There is no other session.".into(), cx);
        }
        self.ask("Session to open in a new window", String::new(), Some(items), None, window, cx);
    }
}
