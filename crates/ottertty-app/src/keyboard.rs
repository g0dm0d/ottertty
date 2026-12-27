//! What there is mostly for people who stay on the keyboard. Many of these commands have no usual
//! shortcut and wait for one from the settings.
use crate::{
    menu::*,
    window::{SHELLS, WindowView},
};
use gpui::*;
use ottertty_client::{Client, target};
use ottertty_proto::api::*;

/// How many panes that had the focus are remembered.
const TRAIL: usize = 50;

/// The panes that had the focus in this window, the latest at the end.
#[derive(Default)]
pub(crate) struct Trail(Vec<String>);

impl Trail {
    pub(crate) fn note(&mut self, pane: &str) {
        if self.0.last().is_none_or(|p| p != pane) {
            self.0.retain(|p| p != pane);
            self.0.push(pane.into());
            self.0.drain(..self.0.len().saturating_sub(TRAIL));
        }
    }

    fn latest(&self, fits: impl Fn(&str) -> bool) -> Option<String> {
        self.0.iter().rev().find(|p| fits(p)).cloned()
    }
}

/// The place `by` steps away, going around at the ends.
fn step(at: usize, by: isize, count: usize) -> usize {
    (at as isize + by).rem_euclid(count.max(1) as isize) as usize
}

/// The panes of a layout in reading order.
fn leaves(layout: &LayoutInfo) -> Vec<&str> {
    match layout {
        LayoutInfo::Pane { pane } => vec![pane],
        LayoutInfo::Split { children, .. } => children.iter().flat_map(leaves).collect(),
    }
}

/// The path of every split and how many children it has.
fn splits(layout: &LayoutInfo, path: &[usize]) -> Vec<(Vec<usize>, usize)> {
    let LayoutInfo::Split { children, .. } = layout else { return vec![] };
    let inner = children.iter().enumerate().flat_map(|(i, c)| splits(c, &[path, &[i]].concat()));
    std::iter::once((path.to_vec(), children.len())).chain(inner).collect()
}

impl WindowView {
    /// Lets the window listen for the commands here.
    pub(crate) fn keyboard(d: Div, cx: &mut Context<Self>) -> Div {
        // Taken here, or Esc would go on to the program.
        d.on_action(|_: &CancelKeys, _, _| {})
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| this.step_pane(1, window, cx)))
            .on_action(cx.listener(|this, _: &FocusPrevious, window, cx| this.step_pane(-1, window, cx)))
            .on_action(cx.listener(Self::recent_pane))
            .on_action(cx.listener(Self::recent_tab))
            .on_action(cx.listener(Self::recent_session))
            .on_action(cx.listener(|this, _: &MoveTabLeft, _, cx| this.push_tab(-1, cx)))
            .on_action(cx.listener(|this, _: &MoveTabRight, _, cx| this.push_tab(1, cx)))
            .on_action(cx.listener(|this, _: &MoveTabFirst, _, cx| this.put_tab(0, cx)))
            .on_action(cx.listener(|this, _: &MoveTabLast, _, cx| this.put_tab(usize::MAX, cx)))
            .on_action(cx.listener(|this, _: &MoveToNextTab, _, cx| this.move_to_tab(1, cx)))
            .on_action(cx.listener(|this, _: &MoveToPreviousTab, _, cx| this.move_to_tab(-1, cx)))
            .on_action(cx.listener(Self::even_panes))
            .on_action(cx.listener(Self::start_resize))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                let Some(w) = &this.workspace else { return };
                let tab = w.tab();
                let panes = tab.panes.iter().map(|p| p.id.clone()).collect();
                let call = Call::TabClose(TabParams { tab: tab.id.clone() });
                this.close_all("tab", panes, call, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseSession, window, cx| {
                let Some(w) = &this.workspace else { return };
                let panes = w.session.panes().map(|p| p.id.clone()).collect();
                let call = Call::SessionClose(SessionParams { session: w.session.id.clone() });
                this.close_all("session", panes, call, window, cx);
            }))
            .on_action(cx.listener(|_, _: &Fullscreen, window, _| window.toggle_fullscreen()))
    }

    /// Looks at every key of this window first: for `resize_mode`, and because a wrong key after the
    /// leader should do nothing. Otherwise it would go to the program, where in Vim it is a command.
    pub(crate) fn watch_keys(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let (this, here) = (cx.weak_entity(), window.window_handle());
        cx.intercept_keystrokes(move |e, window, cx| {
            if window.window_handle() != here {
                return;
            }
            let key = &e.keystroke;
            if this.update(cx, |this, cx| this.resizing && this.resize_key(key, window, cx)).unwrap_or(false) {
                return cx.stop_propagation();
            }
            let mut keys = window.pending_input_keystrokes().unwrap_or_default().to_vec();
            if !cx.global::<Leading>().is_led(&keys) {
                return;
            }
            keys.push(key.clone());
            if cx.key_bindings().borrow().bindings().any(|b| b.match_keystrokes(&keys).is_some()) {
                return;
            }
            cx.stop_propagation();
            // Shift alone may still become a capital letter.
            if !key.is_modifier_key() {
                let esc = stroke("escape").expect("a key");
                window.defer(cx, move |window, cx| _ = window.dispatch_keystroke(esc, cx));
            }
        })
    }

    fn start_resize(&mut self, _: &StartResize, _: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_ref().is_none_or(|w| w.tab().panes.len() < 2) {
            return self.say("There is only one pane.".into(), cx);
        }
        self.resizing = true;
        cx.notify();
    }

    /// Whether the key was for the mode. One with Cmd, Ctrl or Alt ends it and does what it always does.
    fn resize_key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = k.modifiers;
        // Something may have opened with the mouse that is typed into.
        if self.palette.is_some() || ((m.control || m.alt || m.platform) && !k.is_modifier_key()) {
            self.resizing = false;
            cx.notify();
            return false;
        }
        match k.key.as_str() {
            "h" | "left" => self.push_divider(Direction::Row, false, window, cx),
            "l" | "right" => self.push_divider(Direction::Row, true, window, cx),
            "k" | "up" => self.push_divider(Direction::Column, false, window, cx),
            "j" | "down" => self.push_divider(Direction::Column, true, window, cx),
            "=" => self.even_panes(&EvenPanes, window, cx),
            "escape" | "enter" => {
                self.resizing = false;
                cx.notify();
            }
            _ => {}
        }
        true
    }

    /// Focuses the pane `by` places away in the layout.
    fn step_pane(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &self.workspace else { return };
        let panes = leaves(&w.tab().layout);
        let at = panes.iter().position(|p| *p == w.tab().under()).unwrap_or(0);
        let next = panes[step(at, by, panes.len())].to_owned();
        self.focus(&next, window, cx);
    }

    /// Back to the pane of this tab that had the focus before.
    fn recent_pane(&mut self, _: &RecentPane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &self.workspace else { return };
        let panes = leaves(&w.tab().layout);
        if let Some(pane) = self.trail.latest(|p| p != w.pane() && panes.contains(&p)) {
            self.focus(&pane, window, cx);
        }
    }

    /// Back to the tab that was on screen before.
    fn recent_tab(&mut self, _: &RecentTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &self.workspace else { return };
        let others = || w.session.tabs.iter().filter(|t| t.id != w.tab().id);
        let latest = self.trail.latest(|p| others().any(|t| t.panes.iter().any(|q| q.id == p)));
        let tab = latest.and_then(|p| others().find(|t| t.panes.iter().any(|q| q.id == p)));
        if let Some(pane) = tab.map(|t| t.active_pane.clone()) {
            self.focus(&pane, window, cx);
        }
    }

    /// Shows the session that was used last before this one.
    fn recent_session(&mut self, _: &RecentSession, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.workspace.as_ref().map(|w| w.session.id.clone()) else { return };
        // Every server counts for itself, so only sessions of this one compare.
        let all = self.sessions().into_iter().filter(|(at, s)| *at == self.here && s.id != current);
        if let Some((at, s)) = all.max_by_key(|(_, s)| s.used) {
            self.show(&at, &s.id, window, cx);
        }
    }

    fn tab_index(&self) -> Option<(usize, usize)> {
        let w = self.workspace.as_ref()?;
        Some((w.session.tabs.iter().position(|t| t.id == w.tab().id)?, w.session.tabs.len()))
    }

    /// Moves the tab `by` places. At an end it goes around to the other.
    fn push_tab(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some((at, count)) = self.tab_index() {
            self.put_tab(step(at, by, count), cx);
        }
    }

    fn put_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(w) = &mut self.workspace {
            let tab = w.tab().id.clone();
            w.move_tab(&tab, index);
            cx.notify();
        }
    }

    /// Puts the pane at the right of the focused one in the tab `by` places away.
    fn move_to_tab(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some((at, count)) = self.tab_index() else { return };
        if count < 2 {
            return self.say("There is no other tab.".into(), cx);
        }
        let Some(w) = &self.workspace else { return };
        let (pane, other) = (w.pane().to_owned(), w.session.tabs[step(at, by, count)].under().to_owned());
        self.put_beside(&pane, other, Side::Right);
    }

    /// Gives the panes of every split the same space.
    fn even_panes(&mut self, _: &EvenPanes, _: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &mut self.workspace else { return };
        for (path, count) in splits(&w.tab().layout, &[]) {
            w.set_weights(path, vec![1; count]);
        }
        cx.notify();
    }

    /// Closes the panes with `call`. Asks first if that would end more than idle shells.
    pub(crate) fn close_all(
        &mut self,
        what: &'static str,
        panes: Vec<String>,
        call: Call,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.here.clone();
        // The session only says what ran when it last changed, so this asks again.
        let running = cx.background_executor().spawn(async move {
            let Ok(mut client) = Client::connect(&here) else { return vec![] };
            let busy = |id: String| {
                let p: ProcessInfo = client.call(Call::PaneProcess(PaneParams { target: target(&id) })).ok()?;
                let idle = p.exit.is_some() || (p.pid == p.foreground_pid && SHELLS.contains(&p.command.as_str()));
                (!idle).then_some(p.command)
            };
            panes.into_iter().filter_map(busy).collect()
        });
        cx.spawn_in(window, async move |this, cx| {
            let running = running.await;
            if !running.is_empty() {
                let names: Vec<_> = running.iter().map(|c| format!("\"{c}\"")).collect();
                let question = format!("Close the {what} and end {}?", names.join(", "));
                let answer = cx.update(|window, cx| {
                    window.prompt(PromptLevel::Warning, &question, None, &["Close", "Cancel"], cx)
                });
                let Ok(answer) = answer else { return };
                if answer.await != Ok(0) {
                    return;
                }
            }
            let _ = this.update(cx, |this, _| this.change(|_| Some(call)));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    // Not everything: GPUI has its own `test`.
    use super::{Direction, LayoutInfo, Trail, leaves, splits, step};

    #[test]
    fn steps_go_around() {
        assert_eq!([step(0, -1, 3), step(2, 1, 3), step(0, 1, 3), step(0, 1, 1), step(0, 1, 0)], [2, 0, 1, 0, 0]);
    }

    #[test]
    fn the_trail_has_every_pane_once() {
        let mut t = Trail::default();
        ["a", "b", "a", "c", "c"].iter().for_each(|p| t.note(p));
        assert_eq!(t.0, ["b", "a", "c"]);
        assert_eq!(t.latest(|p| p != "c"), Some("a".into()));
        assert_eq!(t.latest(|p| p == "x"), None);
        (0..200).for_each(|n| t.note(&n.to_string()));
        assert_eq!((t.0.len(), t.0.last().unwrap().as_str()), (super::TRAIL, "199"));
    }

    #[test]
    fn layouts_are_walked_in_reading_order() {
        let pane = |p: &str| LayoutInfo::Pane { pane: p.into() };
        let split = |direction, children: Vec<_>| {
            let weights = vec![3; children.len()];
            LayoutInfo::Split { direction, children, weights }
        };
        let l = split(Direction::Row, vec![pane("a"), split(Direction::Column, vec![pane("b"), pane("c"), pane("d")])]);
        assert_eq!(leaves(&l), ["a", "b", "c", "d"]);
        assert_eq!(splits(&l, &[]), [(vec![], 2), (vec![1], 3)]);
        assert_eq!(splits(&pane("a"), &[]), []);
    }
}
