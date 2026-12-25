//! Sessions, tabs and panes that were closed, and how they get back to their places.
use crate::{Direction, Float, Id, Layout, Model, Session, Side, Tab};

/// What was closed at once, as it was before.
#[derive(Clone, Debug)]
pub struct Closed {
    pub session: Id,
    pub label: Option<String>,
    /// The tab that was on screen.
    current: Id,
    whole_session: bool,
    /// With their positions.
    tabs: Vec<(usize, Tab)>,
    /// Only this pane of the only tab was closed.
    pane: Option<Id>,
}

impl Closed {
    /// Every pane that was closed.
    pub fn panes(&self) -> Vec<Id> {
        self.pane.map_or_else(|| self.tabs.iter().flat_map(|(_, t)| t.panes()).collect(), |p| vec![p])
    }

    pub fn is_pane(&self) -> bool {
        self.pane.is_some()
    }

    /// Not a whole session, even if it was the last tab.
    pub fn is_tab(&self) -> bool {
        self.pane.is_none() && !self.whole_session
    }

    /// The label of the tab, if it was a single one.
    pub fn tab_label(&self) -> Option<&str> {
        let [(_, tab)] = &self.tabs[..] else { return None };
        tab.label.as_deref()
    }

    /// The pane that had the focus.
    pub fn focused(&self) -> Id {
        let tab = self.tabs.iter().find(|(_, t)| t.id == self.current).or(self.tabs.first());
        self.pane.unwrap_or_else(|| tab.expect("there is always a tab").1.focused())
    }

    /// A pane has another ID now.
    pub fn rename(&mut self, old: Id, new: Id) {
        let change = |id: &mut Id| {
            if *id == old {
                *id = new;
            }
        };
        for (_, t) in &mut self.tabs {
            t.layout.swap(old, new);
            change(&mut t.active);
            t.floats.iter_mut().for_each(|f| change(&mut f.pane));
            t.floating.iter_mut().for_each(change);
        }
        self.pane.iter_mut().for_each(change);
    }
}

impl Model {
    /// How things are before a pane is closed. The last pane of a tab takes the tab with it.
    pub fn remember_pane(&self, pane: Id) -> Option<Closed> {
        let tab = self.tab_of(pane)?;
        let whole = tab.panes() == [pane];
        Some(Closed { pane: (!whole).then_some(pane), ..self.remember_tab(tab.id)? })
    }

    pub fn remember_tab(&self, tab: Id) -> Option<Closed> {
        let mut closed = self.remember_session(self.session_of_tab(tab)?.id)?;
        closed.whole_session = false;
        closed.tabs.retain(|(_, t)| t.id == tab);
        Some(closed)
    }

    pub fn remember_session(&self, session: Id) -> Option<Closed> {
        let s = self.session(session)?;
        let tabs = s.tabs.iter().cloned().enumerate().collect();
        Some(Closed { session, label: s.label.clone(), current: s.current, whole_session: true, tabs, pane: None })
    }

    /// Puts back what was closed, as well as what is there now allows, and focuses it. No pane of
    /// it may be in the model already. Returns whether the session had to be made again.
    pub fn reopen(&mut self, closed: Closed) -> bool {
        let focus = closed.focused();
        let is_new = self.session(closed.session).is_none();
        match closed.pane {
            Some(pane) => {
                let (_, before) = closed.tabs.into_iter().next().expect("there is always a tab");
                if let Some(now) = self.tab_mut(before.id) {
                    now.take_back(pane, before);
                } else {
                    let tab = Tab { label: before.label, ..Tab::new(pane) };
                    self.put_tabs(closed.session, closed.label, vec![(usize::MAX, tab)]);
                }
            }
            None => self.put_tabs(closed.session, closed.label, closed.tabs),
        }
        self.focus(focus);
        is_new
    }

    fn put_tabs(&mut self, session: Id, label: Option<String>, tabs: Vec<(usize, Tab)>) {
        if self.session(session).is_none() {
            let current = tabs[0].1.id;
            self.sessions.push(Session { id: session, label, tabs: vec![], current, used: 0 });
        }
        let s = self.sessions.iter_mut().find(|s| s.id == session).expect("it is there now");
        for (at, tab) in tabs {
            s.tabs.insert(at.min(s.tabs.len()), tab);
        }
    }
}

impl Tab {
    /// Puts a pane where it was in `before`.
    fn take_back(&mut self, pane: Id, before: Tab) {
        if let Some(f) = before.floats.iter().find(|f| f.pane == pane) {
            return self.floats.push(*f);
        }
        self.zoomed = false;
        // A floating pane took its place, and gives it back.
        if before.layout == Layout::Pane(pane)
            && let Layout::Pane(now) = self.layout
            && let Some(f) = before.floats.iter().find(|f| f.pane == now)
        {
            self.floats.push(Float { ..*f });
            (self.layout, self.active) = (before.layout, pane);
            return;
        }
        if before.layout.clone().without(pane).as_ref() == Some(&self.layout) {
            self.zoomed = before.zoomed && before.active == pane;
            (self.layout, self.active) = (before.layout, pane);
            return;
        }
        let areas = before.layout.areas();
        let area = |id| areas.iter().find(|(p, _)| *p == id).map(|(_, a)| *a);
        // Best is one that shared a split with it, and so the whole edge.
        let is_far = |n: Id, side: Side| {
            let (Some(a), Some(b)) = (area(n), area(pane)) else { return true };
            let near = |x: f64, y: f64| (x - y).abs() < 1e-6;
            !match side.direction() {
                Direction::Row => near(a.y, b.y) && near(a.height, b.height),
                Direction::Column => near(a.x, b.x) && near(a.width, b.width),
            }
        };
        let sides =
            [(Side::Left, Side::Right), (Side::Up, Side::Down), (Side::Right, Side::Left), (Side::Down, Side::Up)];
        let beside = sides
            .into_iter()
            .filter_map(|(at, side)| Some((before.layout.neighbor(pane, at)?, side)))
            .filter(|(n, _)| self.layout.contains(*n))
            .min_by_key(|(n, side)| is_far(*n, *side));
        let (at, side) = beside.unwrap_or((self.active, Side::Right));
        self.layout.insert(at, side, pane);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Spot};

    fn new() -> Id {
        Id::new(Kind::Pane)
    }

    /// A session with a tab of three panes: a, and b over c on its right.
    fn three() -> (Model, Id, [Id; 3]) {
        let mut m = Model::default();
        let s = m.create(Some("api".into()));
        let (id, a) = (s.id, s.active_pane());
        let (b, c) = (new(), new());
        assert!(m.split(a, Side::Right, b) && m.split(b, Side::Down, c));
        m.set_weights(m.tab_of(a).unwrap().id, &[], &[3, 1]);
        (m, id, [a, b, c])
    }

    fn close(m: &mut Model, closed: &Closed) {
        closed.panes().into_iter().for_each(|p| assert!(m.remove_pane(p).is_some()));
    }

    /// Reopens with new IDs, as the server does.
    fn reopen(m: &mut Model, mut closed: Closed, others: &mut [&mut Closed]) -> bool {
        for old in closed.panes() {
            let id = new();
            closed.rename(old, id);
            others.iter_mut().for_each(|o| o.rename(old, id));
        }
        m.reopen(closed)
    }

    /// The layout without the IDs of panes, and which of them has the focus.
    fn shape(t: &Tab) -> (Vec<crate::Area>, Option<usize>, bool, Vec<Spot>) {
        let areas = t.layout.areas();
        let at = areas.iter().position(|(p, _)| *p == t.focused());
        (areas.into_iter().map(|(_, a)| a).collect(), at, t.zoomed, t.floats.iter().map(|f| f.spot).collect())
    }

    #[test]
    fn a_pane_gets_its_place_and_size_back() {
        let (mut m, s, panes) = three();
        for (i, pane) in panes.into_iter().enumerate() {
            let mut m2 = Model::restore(m.sessions().to_vec());
            m2.focus(pane);
            let before = shape(m2.session(s).unwrap().current_tab());
            let closed = m2.remember_pane(pane).unwrap();
            assert!(closed.is_pane());
            close(&mut m2, &closed);
            assert!(!reopen(&mut m2, closed, &mut []));
            assert_eq!(shape(m2.session(s).unwrap().current_tab()), before);
            assert_eq!(before.1, Some(i));
        }
        // The tab has changed: next to the old neighbor, where there is still one.
        let closed = m.remember_pane(panes[2]).unwrap();
        close(&mut m, &closed);
        assert!(m.split(panes[0], Side::Left, new()));
        reopen(&mut m, closed, &mut []);
        let t = m.session(s).unwrap().current_tab();
        assert_eq!(t.layout.neighbor(panes[1], Side::Down), Some(t.focused()));
        assert_eq!(t.layout.panes().len(), 4);
    }

    #[test]
    fn tabs_and_sessions_come_back_step_by_step() {
        let (mut m, s, [a, b, c]) = three();
        let first = m.tab_of(a).unwrap().id;
        m.rename_tab(first, Some("work".into()));
        let second = m.add_tab(s, new()).unwrap();
        // One after the other: c, the first tab, the session.
        let mut one = m.remember_pane(c).unwrap();
        close(&mut m, &one);
        let mut two = m.remember_tab(first).unwrap();
        assert_eq!((two.panes(), two.tab_label()), (vec![a, b], Some("work")));
        close(&mut m, &two);
        let three = m.remember_session(s).unwrap();
        close(&mut m, &three);
        assert!(m.sessions().is_empty());

        assert!(reopen(&mut m, three, &mut [&mut one, &mut two]));
        assert_eq!(m.session(s).unwrap().tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [second]);
        assert_eq!(m.session(s).unwrap().label.as_deref(), Some("api"));
        assert!(!reopen(&mut m, two, &mut [&mut one]));
        assert_eq!(m.session(s).unwrap().tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [first, second]);
        assert!(!reopen(&mut m, one, &mut []));
        let t = m.session(s).unwrap().current_tab();
        assert_eq!((t.id, t.layout.panes().len(), t.label.as_deref()), (first, 3, Some("work")));
        assert_eq!(shape(t).1, Some(2));
    }

    #[test]
    fn a_pane_whose_tab_is_gone_gets_a_new_one() {
        let (mut m, s, panes) = three();
        let closed = m.remember_pane(panes[0]).unwrap();
        for p in panes {
            m.remove_pane(p);
        }
        assert!(reopen(&mut m, closed, &mut []));
        assert_eq!(m.session(s).unwrap().panes().len(), 1);
    }

    #[test]
    fn floating_panes_float_again() {
        let (mut m, s, [a, b, c]) = three();
        let (f, spot) = (new(), Spot { x: 0, y: 0, width: 5000, height: 5000 });
        assert!(m.add_float(a, f) && m.place_float(f, spot) && m.show_float(f, true));
        let closed = m.remember_pane(f).unwrap();
        close(&mut m, &closed);
        reopen(&mut m, closed, &mut []);
        let t = m.session(s).unwrap().current_tab();
        let f = t.floating.unwrap();
        assert_eq!((t.floats.len(), t.floats[0].spot, t.focused()), (1, spot, f));

        // It takes the place of the last other pane, and gives it back.
        m.remove_pane(b);
        m.remove_pane(c);
        let closed = m.remember_pane(a).unwrap();
        close(&mut m, &closed);
        assert_eq!(m.session(s).unwrap().current_tab().layout, Layout::Pane(f));
        reopen(&mut m, closed, &mut []);
        let t = m.session(s).unwrap().current_tab();
        assert!(t.is_float(f) && t.floats[0].spot == spot && !t.is_float(t.focused()) && t.floating.is_none());
    }
}
