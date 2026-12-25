//! The mouse: selecting, links, the wheel and reports to programs.
use crate::view::{TerminalView, Wish};
use gpui::*;
use ottertty_client::Screen;
use ottertty_vt::{Modifiers, Mouse, MouseAction, MouseButton as Button, Select};
use std::time::{Duration, Instant};

/// How often a selection held past the edge scrolls by a line.
const AUTOSCROLL: Duration = Duration::from_millis(40);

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
    over_link: bool,
    autoscroll: Option<Task<()>>,
}

/// What the pressed button started. It goes on until the button is released,
/// even if the program changes its mind about the mouse.
#[derive(Clone, Copy, PartialEq)]
enum Doing {
    Nothing,
    Selecting,
    Reporting(Button),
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
            over_link: false,
            autoscroll: None,
        }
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
            _ if this.pointer.over_link => CursorStyle::PointingHand,
            _ if this.tracks_mouse() => CursorStyle::Arrow,
            _ => CursorStyle::IBeam,
        };
        window.set_cursor_style(style, hitbox);
        let (v, h) = (view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && h.is_hovered(window) {
                v.update(cx, |this, cx| this.mouse_down(e, origin, cx));
            }
        });
        let (v, h) = (view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let over = h.is_hovered(window);
                v.update(cx, |this, cx| this.mouse_move(e, origin, over, cx));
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

    fn mouse_down(&mut self, e: &MouseDownEvent, origin: Point<Pixels>, cx: &mut Context<Self>) {
        let (x, y) = self.move_to(e.position, origin);
        let Some(button) = button(e.button) else { return };
        if self.pointer.doing != Doing::Nothing {
            return;
        }
        if button == Button::Left && e.modifiers.platform {
            if let Some(Ok(Some(url))) = self.screen.as_ref().map(|s| s.link_at(x, y)) {
                cx.emit(Wish::Follow(url));
            }
        } else if self.tracks_mouse() && !e.modifiers.shift {
            self.pointer.doing = Doing::Reporting(button);
            self.report(MouseAction::Press, Some(button), e.modifiers, cx);
        } else if button == Button::Left {
            self.pointer.doing = Doing::Selecting;
            let time = self.pointer.start.elapsed();
            self.act(cx, |s| s.select(Select::Press { time }, x, y).map(drop));
        }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, origin: Point<Pixels>, over: bool, cx: &mut Context<Self>) {
        let (x, y) = self.move_to(e.position, origin);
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
            Doing::Reporting(button) => self.report(MouseAction::Move, Some(button), e.modifiers, cx),
            // What the mouse carries over a program is not meant for it.
            Doing::Nothing if over && !cx.has_active_drag() => {
                self.point_at_link(e.modifiers.platform, cx);
                if self.tracks_mouse() && !e.modifiers.shift {
                    self.report(MouseAction::Move, None, e.modifiers, cx);
                }
            }
            Doing::Nothing => {}
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, origin: Point<Pixels>, cx: &mut Context<Self>) {
        let (x, y) = self.move_to(e.position, origin);
        match self.pointer.doing {
            Doing::Selecting if e.button == MouseButton::Left => {
                self.pointer.autoscroll = None;
                self.act(cx, |s| s.select(Select::Release, x, y).map(drop));
            }
            Doing::Reporting(b) if button(e.button) == Some(b) => {
                self.report(MouseAction::Release, Some(b), e.modifiers, cx);
            }
            _ => return,
        }
        self.pointer.doing = Doing::Nothing;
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
        self.pointer.wheel += e.delta.pixel_delta(height).y / height;
        let lines = self.pointer.wheel.trunc();
        self.pointer.wheel -= lines;
        if lines != 0. {
            self.act(cx, |s| s.wheel(lines as i32, modifiers(e.modifiers), x, y));
        }
    }

    /// Shows a hand over a link while Cmd is held.
    pub fn point_at_link(&mut self, cmd: bool, cx: &mut Context<Self>) {
        let (x, y) = self.pointer.at;
        let over = cmd && self.screen.as_ref().is_some_and(|s| matches!(s.link_at(x, y), Ok(Some(_))));
        if over != self.pointer.over_link {
            self.pointer.over_link = over;
            cx.notify();
        }
    }
}
