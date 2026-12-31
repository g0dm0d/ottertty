//! The mouse: selecting, links, the wheel and reports to programs.
use crate::{
    settings::Settings,
    view::{FileAt, TerminalView, Wish},
};
use gpui::*;
use ottertty_client::{
    Client, Screen,
    config::{LinkKey, Scrollbar},
};
use ottertty_proto::api::{Call, FindFileParams, FindFileResult, FoundFile, Target};
use ottertty_vt::{Link, LinkTo, Mark, Modifiers, Mouse, MouseAction, MouseButton as Button, Place, Scroll, Select};
use std::time::{Duration, Instant};

/// How often a selection held past the edge scrolls by a line.
const AUTOSCROLL: Duration = Duration::from_millis(40);
/// How long to wait for the word whether a file exists.
const PATIENCE: Duration = Duration::from_secs(5);

pub struct Pointer {
    /// Double clicks are timed from here.
    start: Instant,
    /// The last position, in device pixels from the corner of the grid.
    at: (f64, f64),
    doing: Doing,
    /// Held Option selects a rectangle.
    rectangle: bool,
    /// Parts of a line left over from the wheel.
    wheel: f32,
    /// Whether it is over the pane, and not over something that covers it.
    over: bool,
    held: gpui::Modifiers,
    /// The link under it, while the key is held that opens it.
    link: Option<(Goal, Vec<Mark>)>,
    files: Files,
    autoscroll: Option<Task<()>>,
}

/// Where a link leads.
#[derive(Clone, PartialEq)]
enum Goal {
    Url(String),
    File(FileAt),
}

/// Asks the pane's computer which names in the text are files.
#[derive(Default)]
struct Files {
    /// Kept while the key is held, since a connection to another computer takes a moment.
    client: Option<Client>,
    asking: Option<Task<()>>,
    /// The names asked for last, and which of them is a file.
    known: Option<(Vec<String>, Option<FoundFile>)>,
    /// A click came before the answer.
    clicked: bool,
}

/// What the pressed button started. It goes on until the button is released,
/// even if the program changes its mind about the mouse.
#[derive(Clone, Copy, PartialEq)]
enum Doing {
    Nothing,
    Selecting,
    Reporting(Button),
    /// Dragging the scrollbar, held this far below the top of its handle.
    Scrolling(Pixels),
}

/// The scrollbar's width.
const BAR: Pixels = px(6.);
/// The least height of its handle, to get hold of it.
const HANDLE: Pixels = px(24.);

/// Where the scrollbar is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    track: Bounds<Pixels>,
    pub thumb: Bounds<Pixels>,
}

impl Bar {
    /// None if it doesn't show.
    pub fn new(place: Place, when: Scrollbar, pane: Bounds<Pixels>) -> Option<Bar> {
        let hidden = when == Scrollbar::Never || (when == Scrollbar::Auto && place.is_at_end());
        if hidden || place.total <= place.shown || pane.size.height < HANDLE * 2. {
            return None;
        }
        let corner = point(pane.right() - BAR, pane.top());
        let track = Bounds::new(corner, size(BAR, pane.size.height));
        let height = (track.size.height * (place.shown as f32 / place.total as f32)).max(HANDLE);
        let share = place.above as f32 / (place.total - place.shown) as f32;
        let top = track.top() + (track.size.height - height) * share.min(1.);
        // A bit narrower than what takes clicks.
        let thumb = Bounds::new(point(track.left() + px(1.), top), size(BAR - px(2.), height));
        Some(Bar { track, thumb })
    }

    /// How many rows are above the view when the top of the handle is at `top`.
    fn above(&self, top: Pixels, place: Place) -> u64 {
        let room = (self.track.size.height - self.thumb.size.height).max(px(1.));
        let share = ((top - self.track.top()) / room).clamp(0., 1.);
        (share * place.total.saturating_sub(place.shown) as f32).round() as u64
    }
}

/// Whether the key is held that makes a click open links.
fn opens_links(m: gpui::Modifiers, key: LinkKey) -> bool {
    match key {
        LinkKey::Ctrl => m.control,
        LinkKey::Alt => m.alt,
        LinkKey::Cmd => m.platform,
    }
}

pub fn modifiers(m: gpui::Modifiers) -> Modifiers {
    Modifiers { ctrl: m.control, alt: m.alt, shift: m.shift, cmd: m.platform }
}

fn button(b: MouseButton) -> Option<Button> {
    match b {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Middle => Some(Button::Middle),
        MouseButton::Right => Some(Button::Right),
        MouseButton::Navigate(_) => None,
    }
}

impl Pointer {
    pub fn new() -> Self {
        Pointer {
            start: Instant::now(),
            at: (0., 0.),
            doing: Doing::Nothing,
            rectangle: false,
            wheel: 0.,
            over: false,
            held: gpui::Modifiers::default(),
            link: None,
            files: Files::default(),
            autoscroll: None,
        }
    }

    /// Forgets about held keys.
    pub fn let_go(&mut self) {
        self.held = gpui::Modifiers::default();
    }

    /// The cells of the link under the mouse.
    pub fn link_marks(&self) -> &[Mark] {
        self.link.as_ref().map_or(&[], |(_, marks)| marks)
    }

    pub fn is_scrolling(&self) -> bool {
        matches!(self.doing, Doing::Scrolling(_))
    }

    /// Listens to the mouse until the next drawing. Moves and releases count anywhere,
    /// so a selection may leave the window.
    pub fn listen(
        view: &Entity<TerminalView>,
        origin: Point<Pixels>,
        hitbox: &Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let this = view.read(cx);
        let style = match () {
            _ if this.pointer.link.is_some() => CursorStyle::PointingHand,
            _ if this.tracks_mouse() => CursorStyle::Arrow,
            _ => CursorStyle::IBeam,
        };
        window.set_cursor_style(style, hitbox);
        let (v, h) = (view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && h.is_hovered(window) {
                v.update(cx, |this, cx| this.mouse_down(e, origin, window, cx));
            }
        });
        let (v, h) = (view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let over = h.is_hovered(window);
                let follows = cx.global::<Settings>().config.mouse.focus_follows;
                v.update(cx, |this, cx| {
                    let idle = e.pressed_button.is_none() && !cx.has_active_drag() && window.is_window_active();
                    if follows && over && idle && !this.focus.is_focused(window) {
                        cx.emit(Wish::Focus);
                    }
                    this.mouse_move(e, origin, over, cx);
                });
            }
        });
        let (v, h) = (view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let dragged = v.update(cx, |this, _| this.dragged.take());
            match dragged.filter(|_| cx.has_active_drag() && h.is_hovered_at(e.position, window)) {
                Some(files) => {
                    cx.stop_active_drag(window);
                    cx.stop_propagation();
                    v.update(cx, |this, cx| this.hand_over(files, None, cx));
                }
                None => v.update(cx, |this, cx| this.mouse_up(e, origin, cx)),
            }
        });
        let (v, h) = (view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && h.should_handle_scroll(window) {
                v.update(cx, |this, cx| this.wheel(e, origin, cx));
            }
        });
    }
}

impl TerminalView {
    fn tracks_mouse(&self) -> bool {
        self.screen.as_ref().and_then(Screen::term).is_some_and(|t| t.is_mouse_tracking().unwrap_or(false))
    }

    fn move_to(&mut self, position: Point<Pixels>, origin: Point<Pixels>) -> (f64, f64) {
        let at = position - origin;
        let scale = f64::from(self.fonts.scale);
        self.pointer.at = (f64::from(at.x) * scale, f64::from(at.y) * scale);
        self.pointer.at
    }

    fn report(&mut self, action: MouseAction, button: Option<Button>, mods: gpui::Modifiers, cx: &mut Context<Self>) {
        let (x, y) = self.pointer.at;
        self.act(cx, |s| s.mouse(&Mouse { action, button, mods: modifiers(mods), x, y }));
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, origin: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (x, y) = self.move_to(e.position, origin);
        let Some(button) = button(e.button) else { return };
        if self.pointer.doing != Doing::Nothing {
            return;
        }
        let input = &cx.global::<Settings>().config.mouse;
        let (key, pastes) = (input.link_key, input.middle_click_paste);
        if let Some(bar) = self.bar.filter(|b| button == Button::Left && b.track.contains(&e.position)) {
            let on_it = (bar.thumb.top()..bar.thumb.bottom()).contains(&e.position.y);
            let held = if on_it { e.position.y - bar.thumb.top() } else { bar.thumb.size.height / 2. };
            self.pointer.doing = Doing::Scrolling(held);
            return self.drag_bar(e.position.y - held, cx);
        }
        if button == Button::Left && opens_links(e.modifiers, key) {
            self.pointer.over = true;
            self.point_at_link(e.modifiers, cx);
            if self.pointer.link.is_some() {
                return self.follow_link(cx);
            }
            self.pointer.files.clicked = self.pointer.files.asking.is_some() && e.modifiers.platform;
        }
        // Programs can't be told about this key, but Ctrl and Alt mean something to some.
        if button == Button::Left && e.modifiers.platform {
            return;
        }
        if self.tracks_mouse() && !e.modifiers.shift {
            self.pointer.doing = Doing::Reporting(button);
            self.report(MouseAction::Press, Some(button), e.modifiers, cx);
        } else if button == Button::Left {
            self.pointer.doing = Doing::Selecting;
            let time = self.pointer.start.elapsed();
            self.act(cx, |s| s.select(Select::Press { time }, x, y).map(drop));
        } else if button == Button::Middle && pastes {
            #[cfg(target_os = "linux")]
            let copied = cx.read_from_primary();
            #[cfg(not(target_os = "linux"))]
            let copied = cx.read_from_clipboard();
            if let Some(copied) = copied {
                self.paste(copied, window, cx);
            }
        }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, origin: Point<Pixels>, over: bool, cx: &mut Context<Self>) {
        let (x, y) = self.move_to(e.position, origin);
        // What the mouse carries over a program is not meant for it.
        let over = over && !cx.has_active_drag();
        self.pointer.over = over;
        match self.pointer.doing {
            Doing::Selecting => {
                let rectangle = e.modifiers.alt;
                self.pointer.rectangle = rectangle;
                let mut past_edge = false;
                self.act(cx, |s| {
                    past_edge = s.select(Select::Drag { rectangle }, x, y)?;
                    Ok(())
                });
                if !past_edge {
                    self.pointer.autoscroll = None;
                } else if self.pointer.autoscroll.is_none() {
                    self.pointer.autoscroll = Some(Self::autoscroll(cx));
                }
            }
            Doing::Scrolling(held) => self.drag_bar(e.position.y - held, cx),
            Doing::Reporting(button) => self.report(MouseAction::Move, Some(button), e.modifiers, cx),
            Doing::Nothing => {
                self.pointer.files.clicked = false;
                self.point_at_link(e.modifiers, cx);
                if over && self.tracks_mouse() && !e.modifiers.shift {
                    self.report(MouseAction::Move, None, e.modifiers, cx);
                }
            }
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, origin: Point<Pixels>, cx: &mut Context<Self>) {
        let (x, y) = self.move_to(e.position, origin);
        match self.pointer.doing {
            Doing::Selecting if e.button == MouseButton::Left => {
                self.pointer.autoscroll = None;
                self.act(cx, |s| s.select(Select::Release, x, y).map(drop));
                if cx.global::<Settings>().config.mouse.copy_on_select {
                    self.copy_selected(cx);
                }
            }
            Doing::Scrolling(_) if e.button == MouseButton::Left => cx.notify(),
            Doing::Reporting(b) if button(e.button) == Some(b) => {
                self.report(MouseAction::Release, Some(b), e.modifiers, cx);
            }
            _ => return,
        }
        self.pointer.doing = Doing::Nothing;
    }

    fn copy_selected(&self, cx: &mut Context<Self>) {
        // A click alone selects nothing, and then the clipboard stays.
        let Some(Ok(Some(text))) = self.screen.as_ref().map(Screen::selected_text) else { return };
        #[cfg(target_os = "linux")]
        cx.write_to_primary(ClipboardItem::new_string(text.clone()));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Scrolls to where the top of the scrollbar's handle is now.
    fn drag_bar(&mut self, top: Pixels, cx: &mut Context<Self>) {
        let place = self.screen.as_ref().and_then(Screen::term).and_then(|t| t.place().ok());
        let Some((bar, place)) = self.bar.zip(place) else { return };
        let lines = bar.above(top, place) as isize - place.above as isize;
        self.act(cx, |s| s.scroll(Scroll::Lines(lines)));
    }

    /// Goes on selecting while the mouse is held past the edge, where it may not move at all.
    fn autoscroll(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSCROLL).await;
                let ticked = this.update(cx, |this, cx| {
                    let ((x, y), rectangle) = (this.pointer.at, this.pointer.rectangle);
                    this.act(cx, |s| s.select(Select::Tick { rectangle }, x, y).map(drop));
                });
                if ticked.is_err() {
                    return;
                }
            }
        })
    }

    fn wheel(&mut self, e: &ScrollEvent, origin: Point<Pixels>, cx: &mut Context<Self>) {
        let (x, y) = self.move_to(e.position, origin);
        let height = self.fonts.cell.height;
        let factor = cx.global::<Settings>().config.mouse.scroll;
        self.pointer.wheel += e.delta.pixel_delta(height).y / height * factor;
        let lines = self.pointer.wheel.trunc();
        self.pointer.wheel -= lines;
        if lines != 0. {
            self.act(cx, |s| s.wheel(lines as i32, modifiers(e.modifiers), x, y));
        }
    }

    /// Shows the link under the mouse while the key is held that opens it.
    pub fn point_at_link(&mut self, held: gpui::Modifiers, cx: &mut Context<Self>) {
        self.pointer.held = held;
        if self.find_link(cx) {
            cx.notify();
        }
    }

    /// Looks what is under the mouse now. Returns whether that is another link than before.
    pub(crate) fn find_link(&mut self, cx: &mut Context<Self>) -> bool {
        let p = &self.pointer;
        let link = if !opens_links(p.held, cx.global::<Settings>().config.mouse.link_key) {
            // Files may come and go until the next time.
            self.pointer.files = Files::default();
            None
        } else if !p.over || p.doing != Doing::Nothing {
            None
        } else {
            let (x, y) = p.at;
            let links = self.screen.as_ref().and_then(|s| s.links_at(x, y).ok()).unwrap_or_default();
            match links.first().map(|l| &l.to) {
                None => None,
                Some(LinkTo::Url(url)) => Some((Goal::Url(url.clone()), links[0].marks.clone())),
                Some(LinkTo::File(_)) => self.find_file(links, cx),
            }
        };
        let changed = self.pointer.link != link;
        self.pointer.link = link;
        changed
    }

    /// The first of the names that is a file, as far as that is known. Else it asks.
    fn find_file(&mut self, links: Vec<Link>, cx: &mut Context<Self>) -> Option<(Goal, Vec<Mark>)> {
        let mut places = vec![];
        for link in links {
            if let LinkTo::File(place) = link.to {
                places.push((place, link.marks));
            }
        }
        let paths: Vec<_> = places.iter().map(|(p, _)| p.path.clone()).collect();
        let files = &mut self.pointer.files;
        match &files.known {
            Some((asked, found)) if *asked == paths => {
                let found = found.as_ref()?;
                let (place, marks) = places.into_iter().nth(found.index)?;
                let file = FileAt { path: found.path.clone(), line: place.line, column: place.column };
                return Some((Goal::File(file), marks));
            }
            // One question at a time. The answer looks again at what is under the mouse then.
            _ if files.asking.is_some() => return None,
            _ => {}
        }
        let (client, server) = (files.client.take(), self.server.clone());
        let target = Target { pane: Some(self.pane.clone()), session: None };
        let call = Call::PaneFindFile(FindFileParams { target, paths: paths.clone() });
        let ask = cx.background_executor().spawn(async move {
            let mut client = match client {
                Some(c) => c,
                None => {
                    let c = Client::connect(&server)?;
                    c.set_timeout(PATIENCE)?;
                    c
                }
            };
            let found = client.call::<FindFileResult>(call)?;
            Ok::<_, ottertty_client::Error>((client, found.file))
        });
        self.pointer.files.asking = Some(cx.spawn(async move |this, cx| {
            // Without an answer, as from an older server, it is just text.
            let (client, found) = ask.await.map_or((None, None), |(c, f)| (Some(c), f));
            let _ = this.update(cx, |this, cx| {
                let files = &mut this.pointer.files;
                (files.client, files.known, files.asking) = (client, Some((paths, found)), None);
                if this.find_link(cx) {
                    cx.notify();
                }
                let files = &mut this.pointer.files;
                if files.asking.is_none() && std::mem::take(&mut files.clicked) {
                    this.follow_link(cx);
                }
            });
        }));
        None
    }

    fn follow_link(&mut self, cx: &mut Context<Self>) {
        match self.pointer.link.clone() {
            Some((Goal::Url(url), _)) => cx.emit(Wish::Follow(url)),
            Some((Goal::File(file), _)) => cx.emit(Wish::Edit(file)),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI has a `test` attribute of its own.
    use super::{Bar, Bounds, HANDLE, Place, Scrollbar, point, px, size};

    #[test]
    fn the_scrollbar_shows_where_the_view_is() {
        let pane = Bounds::new(point(px(10.), px(20.)), size(px(300.), px(400.)));
        let at = |above| Place { total: 200, above, shown: 50 };
        assert_eq!(Bar::new(at(150), Scrollbar::Auto, pane), None);
        assert_eq!(Bar::new(at(0), Scrollbar::Never, pane), None);
        assert_eq!(Bar::new(Place { total: 50, above: 0, shown: 50 }, Scrollbar::Always, pane), None);
        let end = Bar::new(at(150), Scrollbar::Always, pane).unwrap();
        assert_eq!((end.thumb.bottom(), end.thumb.size.height), (px(420.), px(100.)));
        for above in [0, 1, 75, 149] {
            let bar = Bar::new(at(above), Scrollbar::Auto, pane).unwrap();
            assert_eq!(bar.above(bar.thumb.top(), at(above)), above);
        }
        assert_eq!((end.above(px(-50.), at(3)), end.above(px(9999.), at(3))), (0, 150));
        let long = Bar::new(Place { total: 1_000_000, above: 0, shown: 50 }, Scrollbar::Auto, pane).unwrap();
        assert_eq!(long.thumb.size.height, HANDLE);
    }
}
