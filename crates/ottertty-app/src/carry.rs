//! Carrying a pane to another place with the mouse, by the handle at its top edge.
use crate::{
    dress::Colors,
    window::{TabPreview, WindowView},
};
use gpui::*;
use ottertty_client::{
    geometry::{Limits, Rect},
    target,
};
use ottertty_proto::api::{Call, Direction, MovePaneParams, Side, SwapParams};

/// What the mouse can take hold of, and the part of it that shows.
const HANDLE: Size<Pixels> = size(px(64.), px(12.));
const BAR: Size<Pixels> = size(px(36.), px(4.));
/// How much of a pane at each edge means "next to it". The middle means "trade places".
const EDGE: f32 = 0.3;

/// A pane that the mouse holds.
pub(crate) struct DraggedPane {
    pub id: String,
    name: String,
    colors: (Hsla, Hsla),
}

/// What happens to a pane that is let go over another one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Zone {
    Swap,
    Beside(Side),
}

/// The zone of a point, given as shares of the pane's width and height. `room` says in which
/// directions the pane can be split.
fn zone(x: f32, y: f32, room: impl Fn(Direction) -> bool) -> Zone {
    let edges = [
        (x, Side::Left, Direction::Row),
        (1. - x, Side::Right, Direction::Row),
        (y, Side::Up, Direction::Column),
        (1. - y, Side::Down, Direction::Column),
    ];
    let near = edges.into_iter().filter(|(far, _, d)| *far < EDGE && room(*d));
    near.min_by(|a, b| a.0.total_cmp(&b.0)).map_or(Zone::Swap, |(_, side, _)| Zone::Beside(side))
}

impl WindowView {
    /// The handle of a pane. It is faint until the mouse is on it.
    pub(crate) fn handle(id: &str, name: String, group: SharedString, colors: &Colors) -> impl IntoElement + use<> {
        let held = DraggedPane { id: id.into(), name, colors: (colors.fg, colors.bg) };
        let own = SharedString::from(format!("handle {id}"));
        let bar = div().w(BAR.width).h(BAR.height).rounded_full().bg(colors.fg).opacity(0.);
        div().absolute().top_0().left_0().right_0().flex().justify_center().child(
            div()
                .id(own.clone())
                .group(own.clone())
                .w(HANDLE.width)
                .h(HANDLE.height)
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .cursor(CursorStyle::OpenHand)
                .on_drag(held, |pane, _, _, cx| cx.new(|_| TabPreview(pane.name.clone().into(), pane.colors)))
                .child(bar.group_hover(group, |s| s.opacity(0.35)).group_hover(own, |s| s.opacity(0.9))),
        )
    }

    /// Notes which part of a pane the held one is over.
    pub(crate) fn carried_over(
        &mut self,
        pane: &str,
        area: Rect,
        limits: &Limits,
        e: &DragMoveEvent<DraggedPane>,
        cx: &mut Context<Self>,
    ) {
        let (at, b) = (e.event.position, e.bounds);
        let now = if b.contains(&at) && e.drag(cx).id != pane {
            let share = |v: Pixels, all: Pixels| f32::from(v) / f32::from(all).max(1.);
            let (x, y) = (share(at.x - b.left(), b.size.width), share(at.y - b.top(), b.size.height));
            Some((pane.to_owned(), zone(x, y, |d| limits.can_split(area, d))))
        } else if self.landing.as_ref().is_some_and(|(p, _)| p == pane) {
            None
        } else {
            return;
        };
        if self.landing != now {
            self.landing = now;
            cx.notify();
        }
    }

    /// Shows where the held pane would go in this one.
    pub(crate) fn landing_mark(&self, pane: &str, accent: Hsla, cx: &App) -> Option<Div> {
        let (_, zone) = self.landing.as_ref().filter(|(p, _)| p == pane && cx.has_active_drag())?;
        let mark = div().absolute().bg(accent.opacity(0.3)).border_2().border_color(accent);
        let half = relative(0.5);
        Some(match zone {
            Zone::Swap => mark.inset_0(),
            Zone::Beside(Side::Left) => mark.top_0().bottom_0().left_0().w(half),
            Zone::Beside(Side::Right) => mark.top_0().bottom_0().right_0().w(half),
            Zone::Beside(Side::Up) => mark.left_0().right_0().top_0().h(half),
            Zone::Beside(Side::Down) => mark.left_0().right_0().bottom_0().h(half),
        })
    }

    /// The held pane was let go over another one.
    pub(crate) fn land(&mut self, held: &DraggedPane, on: &str, cx: &mut Context<Self>) {
        let landing = self.landing.take().filter(|(p, _)| p == on && held.id != on);
        if let Some((on, zone)) = landing {
            match zone {
                Zone::Swap => self.change(|_| {
                    Some(Call::PaneSwap(SwapParams { target: target(&held.id), with: Some(on), side: None }))
                }),
                Zone::Beside(side) => self.put_beside(&held.id, on, side),
            }
        }
        cx.notify();
    }

    pub(crate) fn put_beside(&mut self, pane: &str, other: String, side: Side) {
        self.change(|_| {
            let (target, beside) = (target(pane), Some(other));
            Some(Call::PaneMove(MovePaneParams { target, beside, side: Some(side), new_tab_in: None, focus: true }))
        });
    }

    /// Gives a pane a tab of its own. None is the shown session.
    pub(crate) fn put_in_new_tab(&mut self, pane: &str, session: Option<String>) {
        self.change(|w| {
            let (target, new_tab_in) = (target(pane), session.or_else(|| Some(w.session.id.clone())));
            Some(Call::PaneMove(MovePaneParams { target, beside: None, side: None, new_tab_in, focus: true }))
        });
    }
}

#[cfg(test)]
mod tests {
    // Not everything: GPUI has its own `test`.
    use super::{Direction, Side, Zone, zone};

    #[test]
    fn edges_split_and_the_middle_swaps() {
        let any = |_| true;
        assert_eq!(zone(0.5, 0.5, any), Zone::Swap);
        assert_eq!(zone(0.1, 0.5, any), Zone::Beside(Side::Left));
        assert_eq!(zone(0.95, 0.9, any), Zone::Beside(Side::Right));
        assert_eq!(zone(0.2, 0.05, any), Zone::Beside(Side::Up));
        assert_eq!(zone(0.5, 0.8, any), Zone::Beside(Side::Down));
    }

    #[test]
    fn a_small_pane_is_not_split() {
        assert_eq!(zone(0.1, 0.5, |_| false), Zone::Swap);
        // It may still have room in the other direction.
        assert_eq!(zone(0.05, 0.1, |d| d == Direction::Column), Zone::Beside(Side::Up));
    }
}
