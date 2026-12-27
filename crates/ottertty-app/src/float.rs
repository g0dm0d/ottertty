//! The floating pane: its frame, and moving and resizing it with the mouse.
use crate::{
    dress::{Above, Colors},
    menu::{NewFloating, PutInLayout, ToggleFloating},
    moves::Skin,
    settings::Settings,
    window::{WindowView, blend, dress_up, tab_name_of},
};
use gpui::{prelude::FluentBuilder, *};
use ottertty_client::{
    geometry::{Grip, Limits, Rect, float_rect, float_spot},
    look::{Focus, Paint, Tint},
    target,
};
use ottertty_proto::api::{Call, Direction, FloatParams, Program, Side, Spot};

const TITLE: Pixels = px(24.);
/// How far outside and inside of an edge the mouse grabs it.
const GRAB: Pixels = px(4.);
const WHOLE: Spot = Spot { x: 0, y: 0, width: 10_000, height: 10_000 };
/// Where the server puts a new one.
const USUAL: Spot = Spot { x: 1000, y: 1000, width: 8000, height: 8000 };

/// A floating pane that the mouse moves or resizes. The server hears of it at the end.
pub(crate) struct HeldFloat {
    grip: Grip,
    from: Point<Pixels>,
    start: Rect,
    now: Rect,
    /// The tab it lies in.
    area: Rect,
}

fn cursor(grip: Grip) -> CursorStyle {
    match grip {
        Grip::Whole => CursorStyle::ClosedHand,
        Grip::Edge { y: 0, .. } => CursorStyle::ResizeLeftRight,
        Grip::Edge { x: 0, .. } => CursorStyle::ResizeUpDown,
        Grip::Edge { x, y } if x == y => CursorStyle::ResizeUpLeftDownRight,
        Grip::Edge { .. } => CursorStyle::ResizeUpRightDownLeft,
    }
}

impl WindowView {
    pub(crate) fn toggle_floating(&mut self, _: &ToggleFloating, _: &mut Window, _: &mut Context<Self>) {
        self.float(Program::default(), false);
    }

    pub(crate) fn new_floating(&mut self, _: &NewFloating, _: &mut Window, _: &mut Context<Self>) {
        self.float(Program::default(), true);
    }

    pub(crate) fn float(&mut self, program: Program, new: bool) {
        self.change(|w| Some(Call::PaneFloat(FloatParams { target: target(w.pane()), program, new, shown: None })));
    }

    pub(crate) fn put_in_layout(&mut self, _: &PutInLayout, window: &mut Window, cx: &mut Context<Self>) {
        let floating = self.workspace.as_ref().and_then(|w| w.tab().floating.clone());
        let Some(f) = floating else { return self.say("No floating pane is on screen.".into(), cx) };
        let limits = self.limits(window, cx);
        let wide = self.arrangement.pane(&f.over).is_none_or(|r| limits.can_split(r, Direction::Row));
        self.put_beside(&f.pane, f.over, if wide { Side::Right } else { Side::Down });
    }

    /// Makes the floating pane cover its tab, or puts it back to its usual place. False if none
    /// is on screen.
    pub(crate) fn zoom_floating(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(w) = &mut self.workspace else { return false };
        let Some(spot) = w.tab().floating.as_ref().map(|f| f.spot) else { return false };
        w.place_floating(if spot == WHOLE { USUAL } else { WHOLE });
        cx.notify();
        true
    }

    /// Moves the floating pane by some device pixels. False if none is on screen.
    pub(crate) fn push_floating(&mut self, by: (i32, i32), limits: &Limits, cx: &mut Context<Self>) -> bool {
        let area = self.float_area;
        let Some(w) = &mut self.workspace else { return false };
        let Some(f) = &w.tab().floating else { return false };
        let moved = Grip::Whole.moved(float_rect(f.spot, area), by, area, limits);
        w.place_floating(float_spot(moved, area));
        cx.notify();
        true
    }

    /// Follows the mouse. False if it holds no floating pane.
    pub(crate) fn float_dragged(&mut self, e: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.held_float.is_none() {
            return false;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            // It was released outside of the window.
            self.float_dropped(cx);
            return true;
        }
        let limits = self.limits(window, cx);
        if let Some(h) = &mut self.held_float {
            let device = |p: Pixels| (f32::from(p) * window.scale_factor()).round() as i32;
            let by = (device(e.position.x - h.from.x), device(e.position.y - h.from.y));
            h.now = h.grip.moved(h.start, by, h.area, &limits);
            cx.notify();
        }
        true
    }

    pub(crate) fn float_dropped(&mut self, cx: &mut Context<Self>) {
        if let Some(h) = self.held_float.take().filter(|h| h.now != h.start)
            && let Some(w) = &mut self.workspace
        {
            w.place_floating(float_spot(h.now, h.area));
            cx.notify();
        }
    }

    /// The floating pane on screen, over the panes in `area`.
    pub(crate) fn floating(
        &mut self,
        area: Rect,
        colors: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.float_area = area;
        let Some(tab) = self.workspace.as_ref().map(|w| w.tab()) else { return vec![] };
        let Some((f, view)) = tab.floating.as_ref().and_then(|f| Some((f, self.views.get(&f.pane)?.clone()))) else {
            self.held_float = None;
            self.moves.no_floating_but(None);
            return self.moves.ghosts(true, colors);
        };
        let r = self.held_float.as_ref().map_or_else(|| float_rect(f.spot, area), |h| h.now);
        let Some(info) = tab.panes.iter().find(|p| p.id == f.pane) else { return vec![] };
        let pane = f.pane.clone();
        let look = cx.global::<Settings>().config.ui.panes.clone();
        let mut worn = self.worn(info, tab, (true, false), colors, cx);
        let name = match worn.title.take() {
            Some(Above::Text(text)) => div().child(text),
            Some(Above::Widget(drawn)) => div().child(self.drawn(&drawn, &format!("title {}", f.pane), colors, cx)),
            None => div().child(tab_name_of(info)),
        };
        let paint = match worn.border.take() {
            Some((paint, _)) if worn.ruled || look.focus == Focus::Border => paint,
            _ => Paint::Plain(Tint::Accent),
        };
        let (line, radius) = (look.border.max(1.), look.radius.max(6.));
        // The title is above the terminal, so only the lower corners are round.
        worn.dress.radius = (0., radius - line);
        worn.dress.backed = worn.dress.backed.map(|_| 1.);
        let under = worn.dress.theme.as_ref().map_or(colors.bg, |t| crate::rows::color(t.background));
        dress_up(&view, worn.dress, cx);
        let scale = window.scale_factor();
        let logical = |v: i32| px(v as f32 / scale);
        let hold = |grip: Grip| {
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if grip == Grip::Whole && e.click_count == 2 {
                    this.held_float = None;
                    if let Some(w) = &mut this.workspace {
                        w.place_floating(USUAL);
                    }
                    return cx.notify();
                }
                this.held_float = Some(HeldFloat { grip, from: e.position, start: r, now: r, area });
                cx.notify();
            })
        };
        let title = div()
            .flex_shrink_0()
            .h(TITLE)
            .px_2()
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(colors.fg.opacity(0.8))
            .rounded_t(px(radius - line))
            .bg(blend(colors.bg, colors.fg, 0.12))
            .cursor(CursorStyle::OpenHand)
            .on_mouse_down(MouseButton::Left, hold(Grip::Whole))
            .child(name.min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis());
        let (left, top, width, height) = (logical(r.x), logical(r.y), logical(r.width), logical(r.height));
        let edge = px(line);
        let skin = Skin {
            view: view.clone(),
            inside: Bounds::new(point(edge, edge + TITLE), size(width - edge * 2., height - edge * 2. - TITLE)),
            under: under.opacity(1.),
            radius,
        };
        let spot = self.moves.floating_spot(&pane, r, skin);
        let shown = spot.rect;
        let frame = div()
            .absolute()
            .left(logical(shown.x))
            .top(logical(shown.y))
            .w(logical(shown.width))
            .h(logical(shown.height))
            .occlude()
            .overflow_hidden()
            .rounded(px(radius))
            .when(worn.opacity * spot.opacity < 1., |d| d.opacity(worn.opacity * spot.opacity))
            // Whatever the window's opacity is, two texts over each other can't be read.
            .bg(under.opacity(1.))
            .shadow_lg()
            .child(
                // As large as it will be, while the frame around it may still grow.
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(width)
                    .h(height)
                    .flex()
                    .flex_col()
                    .p(edge)
                    .child(title)
                    .child(div().flex_1().min_h_0().relative().child(div().absolute().inset_0().child(view))),
            )
            .child(colors.border(&paint, line, radius));
        let mut out = self.moves.ghosts(true, colors);
        out.push(frame.into_any_element());
        // Corners come last, as they lie over the ends of the edges.
        for (x, y) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let span = |side: i8, start: Pixels, length: Pixels| match side {
                -1 => (start - GRAB, GRAB * 2.),
                0 => (start, length),
                _ => (start + length - GRAB, GRAB * 2.),
            };
            let ((x0, w), (y0, h)) = (span(x, left, width), span(y, top, height));
            let grip = Grip::Edge { x, y };
            let edge = div().absolute().left(x0).top(y0).w(w).h(h).occlude().cursor(cursor(grip));
            out.push(edge.on_mouse_down(MouseButton::Left, hold(grip)).into_any_element());
        }
        // The frame hides the mouse from everything under it, so while the mouse holds it,
        // something above it has to follow.
        if let Some(h) = &self.held_float {
            let layer = div().absolute().inset_0().occlude().cursor(cursor(h.grip));
            let layer = layer.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                this.float_dragged(e, window, cx);
            }));
            let drop = cx.listener(|this, _: &MouseUpEvent, _, cx| this.float_dropped(cx));
            out.push(layer.on_mouse_up(MouseButton::Left, drop).into_any_element());
        }
        out
    }
}
