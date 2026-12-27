use crate::{Id, Kind, Layout, Side};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct Session {
    pub id: Id,
    pub label: Option<String>,
    /// Never empty.
    pub tabs: Vec<Tab>,
    /// The tab on screen, one of `tabs`.
    pub current: Id,
    /// Larger for sessions used more recently.
    pub used: u64,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: Id,
    pub label: Option<String>,
    pub layout: Layout,
    /// The focused pane of the layout. While a floating pane is on screen, that has the focus instead.
    pub active: Id,
    /// Whether `active` covers the whole tab.
    pub zoomed: bool,
    /// Panes that lie over the layout, the one used last at the end.
    pub floats: Vec<Float>,
    /// The one of `floats` that is on screen.
    pub floating: Option<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Float {
    pub pane: Id,
    pub spot: Spot,
}

/// The place of a floating pane, in shares of [`Spot::WHOLE`] of its tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Default for Spot {
    fn default() -> Self {
        Spot { x: 1000, y: 1000, width: 8000, height: 8000 }
    }
}

impl Spot {
    pub const WHOLE: u16 = 10_000;
    const LEAST: u16 = 500;

    /// The nearest place that is inside the tab and not too small.
    pub fn fitted(self) -> Self {
        let (width, height) = (self.width.clamp(Self::LEAST, Self::WHOLE), self.height.clamp(Self::LEAST, Self::WHOLE));
        Spot { x: self.x.min(Self::WHOLE - width), y: self.y.min(Self::WHOLE - height), width, height }
    }
}

impl Tab {
    pub(crate) fn new(pane: Id) -> Self {
        Tab {
            id: Id::new(Kind::Tab),
            label: None,
            layout: Layout::Pane(pane),
            active: pane,
            zoomed: false,
            floats: vec![],
            floating: None,
        }
    }

    /// Those of the layout first.
    pub fn panes(&self) -> Vec<Id> {
        self.layout.panes().into_iter().chain(self.floats.iter().map(|f| f.pane)).collect()
    }

    pub fn contains(&self, pane: Id) -> bool {
        self.layout.contains(pane) || self.is_float(pane)
    }

    pub fn is_float(&self, pane: Id) -> bool {
        self.floats.iter().any(|f| f.pane == pane)
    }

    /// The pane that has the focus when the tab is on screen.
    pub fn focused(&self) -> Id {
        self.floating.unwrap_or(self.active)
    }
}

impl Tab {
    /// Returns false if the pane doesn't float here.
    fn show_float(&mut self, pane: Id, on: bool) -> bool {
        let Some(i) = self.floats.iter().position(|f| f.pane == pane) else { return false };
        if on {
            let float = self.floats.remove(i);
            self.floats.push(float);
            self.floating = Some(pane);
        } else {
            self.floating = self.floating.filter(|f| *f != pane);
        }
        true
    }
}

/// Where a moved pane goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Beside(Id, Side),
    /// A new tab at the end of this session.
    NewTab(Id),
}

impl Session {
    pub fn panes(&self) -> Vec<Id> {
        self.tabs.iter().flat_map(Tab::panes).collect()
    }

    /// The pane that commands aimed at the session go to.
    pub fn active_pane(&self) -> Id {
        self.current_tab().focused()
    }

    pub fn current_tab(&self) -> &Tab {
        self.tabs.iter().find(|t| t.id == self.current).expect("the current tab exists")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FindError {
    #[error("no {kind} matches \"{target}\"")]
    NotFound { kind: &'static str, target: String },
    #[error("\"{target}\" matches several {kind}s: {}", .ids.iter().map(Id::as_str).collect::<Vec<_>>().join(", "))]
    Ambiguous { kind: &'static str, target: String, ids: Vec<Id> },
}

/// What removing a pane took with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removed {
    pub session: Id,
    pub session_closed: bool,
}

/// All sessions, oldest first.
#[derive(Debug, Default)]
pub struct Model {
    pub(crate) sessions: Vec<Session>,
    /// The highest `used` so far.
    uses: u64,
}

impl Model {
    /// Sessions that were saved earlier. One that breaks the rules above is left out.
    pub fn restore(sessions: impl IntoIterator<Item = Session>) -> Self {
        let mut model = Model::default();
        let mut seen = HashSet::new();
        for s in sessions {
            let mut ids: Vec<Id> = s.panes();
            ids.extend(s.tabs.iter().map(|t| t.id).chain([s.id]));
            let count = ids.len();
            ids.retain(|id| !seen.contains(id));
            let new: HashSet<Id> = ids.into_iter().collect();
            let fine = |t: &Tab| {
                t.layout.is_valid()
                    && t.layout.contains(t.active)
                    && !(t.zoomed && matches!(t.layout, Layout::Pane(_)))
                    && t.floating.is_none_or(|f| t.is_float(f))
                    && t.floats.iter().all(|f| f.spot == f.spot.fitted())
            };
            if new.len() == count && s.tabs.iter().any(|t| t.id == s.current) && s.tabs.iter().all(fine) {
                model.uses = model.uses.max(s.used);
                seen.extend(new);
                model.sessions.push(s);
            }
        }
        model
    }

    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    /// Adds a session with one tab and one pane.
    pub fn create(&mut self, label: Option<String>) -> &Session {
        let pane = Id::new(Kind::Pane);
        let tab = Tab::new(pane);
        self.uses += 1;
        self.sessions.push(Session {
            id: Id::new(Kind::Session),
            label,
            current: tab.id,
            tabs: vec![tab],
            used: self.uses,
        });
        self.sessions.last().expect("just added")
    }

    pub fn session(&self, id: Id) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn session_of(&self, pane: Id) -> Option<&Session> {
        self.sessions.iter().find(|s| s.panes().contains(&pane))
    }

    /// By full ID, then label, then unique ID prefix.
    pub fn find_session(&self, target: &str) -> Result<&Session, FindError> {
        if let Some(s) = self.sessions.iter().find(|s| s.id.as_str() == target) {
            return Ok(s);
        }
        let labeled: Vec<_> = self.sessions.iter().filter(|s| s.label.as_deref() == Some(target)).collect();
        let found = if labeled.is_empty() {
            self.sessions.iter().filter(|s| is_prefix(target, s.id)).collect()
        } else {
            labeled
        };
        only("session", target, found, |s| s.id)
    }

    /// By full ID, then unique ID prefix. Panes have no labels yet.
    pub fn find_pane(&self, target: &str) -> Result<Id, FindError> {
        let panes: Vec<Id> = self.sessions.iter().flat_map(Session::panes).collect();
        if let Some(id) = panes.iter().find(|p| p.as_str() == target) {
            return Ok(*id);
        }
        only("pane", target, panes.into_iter().filter(|p| is_prefix(target, *p)).collect(), |p| *p)
    }

    /// By full ID, then unique ID prefix. Labels of tabs repeat across sessions, so they don't count.
    pub fn find_tab(&self, target: &str) -> Result<Id, FindError> {
        let tabs: Vec<Id> = self.sessions.iter().flat_map(|s| s.tabs.iter().map(|t| t.id)).collect();
        if let Some(id) = tabs.iter().find(|t| t.as_str() == target) {
            return Ok(*id);
        }
        only("tab", target, tabs.into_iter().filter(|t| is_prefix(target, *t)).collect(), |t| *t)
    }

    pub fn tab(&self, id: Id) -> Option<&Tab> {
        self.sessions.iter().flat_map(|s| &s.tabs).find(|t| t.id == id)
    }

    pub fn tab_of(&self, pane: Id) -> Option<&Tab> {
        self.sessions.iter().flat_map(|s| &s.tabs).find(|t| t.contains(pane))
    }

    pub fn session_of_tab(&self, tab: Id) -> Option<&Session> {
        self.sessions.iter().find(|s| s.tabs.iter().any(|t| t.id == tab))
    }

    pub(crate) fn tab_mut(&mut self, id: Id) -> Option<&mut Tab> {
        self.sessions.iter_mut().flat_map(|s| &mut s.tabs).find(|t| t.id == id)
    }

    fn tab_of_mut(&mut self, pane: Id) -> Option<&mut Tab> {
        self.sessions.iter_mut().flat_map(|s| &mut s.tabs).find(|t| t.contains(pane))
    }

    /// Adds a tab with one pane at the end. The focus stays.
    pub fn add_tab(&mut self, session: Id, pane: Id) -> Option<Id> {
        let s = self.sessions.iter_mut().find(|s| s.id == session)?;
        let tab = Tab::new(pane);
        let id = tab.id;
        s.tabs.push(tab);
        Some(id)
    }

    /// Puts a new pane next to `at`, or to the focused pane under it if `at` floats. The focus
    /// stays, zoom ends. Returns false if `at` is gone.
    pub fn split(&mut self, at: Id, side: Side, new: Id) -> bool {
        self.tab_of_mut(at).is_some_and(|t| {
            t.zoomed = false;
            let at = if t.is_float(at) { t.active } else { at };
            t.layout.insert(at, side, new)
        })
    }

    /// Lays a new pane over the tab of `at`, not on screen yet. Returns false if `at` is gone.
    pub fn add_float(&mut self, at: Id, new: Id) -> bool {
        let float = Float { pane: new, spot: Spot::default() };
        self.tab_of_mut(at).map(|t| t.floats.insert(0, float)).is_some()
    }

    /// Shows a floating pane, or hides it. Unlike [`focus`](Self::focus), this never changes
    /// which tab is on screen. Returns false if the pane doesn't float.
    pub fn show_float(&mut self, pane: Id, on: bool) -> bool {
        self.tab_of_mut(pane).is_some_and(|t| t.show_float(pane, on))
    }

    /// Moves or resizes a floating pane. Returns false if the pane doesn't float.
    pub fn place_float(&mut self, pane: Id, spot: Spot) -> bool {
        let float = self.tab_of_mut(pane).and_then(|t| t.floats.iter_mut().find(|f| f.pane == pane));
        float.map(|f| f.spot = spot.fitted()).is_some()
    }

    /// Moves a pane. Its old tab and session go away if they are left empty.
    /// `None`, changing nothing, if a target is gone or the pane would go next to itself.
    pub fn move_pane(&mut self, pane: Id, to: Place) -> Option<Removed> {
        let old = self.tab_of(pane)?;
        let (old, alone) = (old.id, old.panes() == [pane]);
        let to = match to {
            // Next to a floating pane means next to what is under it.
            Place::Beside(at, side) => {
                Place::Beside(self.tab_of(at).filter(|t| t.is_float(at)).map_or(at, |t| t.active), side)
            }
            to => to,
        };
        match to {
            Place::Beside(at, _) if at == pane || self.tab_of(at).is_none() => None,
            Place::Beside(at, side) => {
                let removed = self.take_out(pane, old);
                self.split(at, side, pane);
                Some(removed)
            }
            Place::NewTab(session) => {
                // A tab that only had this pane keeps its label.
                let label = self.tab(old).filter(|_| alone).and_then(|t| t.label.clone());
                // It is added first, so a session that only had this pane survives.
                let new = self.add_tab(session, pane)?;
                self.rename_tab(new, label);
                // Where the pane was all there was to see, it stays in view.
                if let Some(s) = self.sessions.iter_mut().find(|s| s.id == session && s.current == old && alone) {
                    s.current = new;
                }
                Some(self.take_out(pane, old))
            }
        }
    }

    /// Trades the places of two panes of layouts, also between tabs. Within a tab the focus stays with its
    /// pane; otherwise the newcomer takes it over. Zoom ends.
    /// Returns false, changing nothing, if one of them floats.
    pub fn swap(&mut self, a: Id, b: Id) -> bool {
        if [a, b].iter().any(|p| self.tab_of(*p).is_none_or(|t| t.is_float(*p))) {
            return false;
        }
        let same = self.tab_of(a).map(|t| t.id) == self.tab_of(b).map(|t| t.id);
        for t in self.sessions.iter_mut().flat_map(|s| &mut s.tabs) {
            if !t.contains(a) && !t.contains(b) {
                continue;
            }
            t.layout.swap(a, b);
            t.zoomed = false;
            if !same {
                t.active = if t.active == a {
                    b
                } else if t.active == b {
                    a
                } else {
                    t.active
                };
            }
        }
        true
    }

    /// Turns the layout of the tab with this pane; see [`Layout::turn`]. Zoom ends.
    /// Returns false, changing nothing, if there is no split.
    pub fn turn(&mut self, pane: Id) -> bool {
        let Some(tab) = self.tab_of_mut(pane).filter(|t| !matches!(t.layout, Layout::Pane(_))) else { return false };
        tab.layout.turn();
        tab.zoomed = false;
        true
    }

    /// Moves an edge of a pane; see [`Layout::grow`]. Zoom ends.
    pub fn grow(&mut self, pane: Id, side: Side, by: f64) -> bool {
        self.sessions.iter_mut().flat_map(|s| &mut s.tabs).any(|t| {
            let done = t.layout.grow(pane, side, by);
            t.zoomed &= !done;
            done
        })
    }

    /// Focuses a pane and shows its tab. Zoom ends if another pane of the layout had it, and a
    /// floating pane is hidden when a pane of the layout gets the focus.
    pub fn focus(&mut self, pane: Id) -> bool {
        self.uses += 1;
        let uses = self.uses;
        let Some(s) = self.sessions.iter_mut().find(|s| s.tabs.iter().any(|t| t.contains(pane))) else {
            return false;
        };
        s.used = uses;
        let tab = s.tabs.iter_mut().find(|t| t.contains(pane)).expect("just found");
        s.current = tab.id;
        if !tab.show_float(pane, true) {
            tab.zoomed &= tab.active == pane;
            tab.active = pane;
            tab.floating = None;
        }
        true
    }

    /// Marks a session as the one used last.
    pub fn touch(&mut self, session: Id) {
        self.uses += 1;
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == session) {
            s.used = self.uses;
        }
    }

    /// Makes a pane cover its tab, or stop doing so; `None` switches. It also gets the
    /// focus within its tab. A tab with one pane is never zoomed. Returns false for a floating
    /// pane, whose size is its own.
    pub fn zoom(&mut self, pane: Id, on: Option<bool>) -> bool {
        let Some(tab) = self.tab_of_mut(pane).filter(|t| !t.is_float(pane)) else { return false };
        let now = tab.zoomed && tab.focused() == pane;
        tab.zoomed = on.unwrap_or(!now) && tab.layout != Layout::Pane(pane);
        tab.active = pane;
        tab.floating = None;
        true
    }

    /// Changes the shares in one split of a tab; see [`Layout::set_weights`]. Zoom ends.
    pub fn set_weights(&mut self, tab: Id, path: &[usize], weights: &[u32]) -> bool {
        self.tab_mut(tab).is_some_and(|t| {
            let done = t.layout.set_weights(path, weights);
            t.zoomed &= !done;
            done
        })
    }

    pub fn rename_tab(&mut self, tab: Id, label: Option<String>) {
        if let Some(t) = self.tab_mut(tab) {
            t.label = label;
        }
    }

    /// Moves a tab within its session. A position past the end means the end.
    pub fn move_tab(&mut self, tab: Id, to: usize) {
        for s in &mut self.sessions {
            if let Some(from) = s.tabs.iter().position(|t| t.id == tab) {
                let t = s.tabs.remove(from);
                s.tabs.insert(to.min(s.tabs.len()), t);
            }
        }
    }

    pub fn rename(&mut self, id: Id, label: Option<String>) {
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) {
            s.label = label;
        }
    }

    /// Removes a pane, and its tab and session if they are left empty.
    pub fn remove_pane(&mut self, pane: Id) -> Option<Removed> {
        let tab = self.tab_of(pane)?.id;
        Some(self.take_out(pane, tab))
    }

    /// Removes a pane from this tab, which has it. A pane or tab in its place gets the focus.
    fn take_out(&mut self, pane: Id, tab: Id) -> Removed {
        let at = self.sessions.iter().position(|s| s.tabs.iter().any(|t| t.id == tab)).expect("the tab exists");
        let session = &mut self.sessions[at];
        let i = session.tabs.iter().position(|t| t.id == tab).expect("just found");
        let t = &mut session.tabs[i];
        t.floating = t.floating.filter(|f| *f != pane);
        if t.is_float(pane) {
            t.floats.retain(|f| f.pane != pane);
            return Removed { session: session.id, session_closed: false };
        }
        // Without this, programs nobody sees would end with the last pane that is seen.
        if t.layout == Layout::Pane(pane)
            && let Some(f) = t.floats.pop()
        {
            (t.layout, t.active, t.floating) = (Layout::Pane(f.pane), f.pane, None);
            return Removed { session: session.id, session_closed: false };
        }
        let place = t.layout.panes().iter().position(|p| *p == pane).unwrap_or(0);
        match std::mem::replace(&mut t.layout, Layout::Pane(pane)).without(pane) {
            Some(layout) => {
                if t.active == pane {
                    let panes = layout.panes();
                    t.active = panes[place.min(panes.len() - 1)];
                }
                t.layout = layout;
                t.zoomed = false;
            }
            None => {
                session.tabs.remove(i);
                if session.current == tab && !session.tabs.is_empty() {
                    session.current = session.tabs[i.min(session.tabs.len() - 1)].id;
                }
            }
        }
        let removed = Removed { session: session.id, session_closed: session.tabs.is_empty() };
        if removed.session_closed {
            self.sessions.remove(at);
        }
        removed
    }
}

/// A bare `s_` or an empty string is not a choice, even when only one thing exists.
fn is_prefix(target: &str, id: Id) -> bool {
    target.len() > 2 && id.as_str().starts_with(target)
}

fn only<T>(kind: &'static str, target: &str, mut found: Vec<T>, id: impl Fn(&T) -> Id) -> Result<T, FindError> {
    match found.len() {
        0 => Err(FindError::NotFound { kind, target: target.into() }),
        1 => Ok(found.remove(0)),
        _ => Err(FindError::Ambiguous { kind, target: target.into(), ids: found.iter().map(id).collect() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_by_id_then_label_then_prefix() {
        let mut m = Model::default();
        let a = m.create(Some("api".into())).id;
        // Its label is the full ID of the first session: the ID wins.
        let b = m.create(Some(a.to_string())).id;
        assert_eq!(m.find_session(a.as_str()).unwrap().id, a);
        assert_eq!(m.find_session("api").unwrap().id, a);
        assert_eq!(m.find_session(&b.as_str()[..11]).unwrap().id, b);
        assert!(matches!(m.find_session("s_"), Err(FindError::NotFound { .. })));
        assert!(matches!(m.find_session(""), Err(FindError::NotFound { .. })));
    }

    #[test]
    fn equal_labels_are_ambiguous() {
        let mut m = Model::default();
        let ids = [m.create(Some("x".into())).id, m.create(Some("x".into())).id];
        let e = m.find_session("x").unwrap_err();
        assert!(ids.iter().all(|i| e.to_string().contains(i.as_str())), "{e}");
    }

    #[test]
    fn a_session_closes_with_its_last_pane() {
        let mut m = Model::default();
        let s = m.create(None).clone();
        let pane = s.active_pane();
        assert_eq!(m.find_pane(pane.as_str()), Ok(pane));
        assert_eq!(m.session_of(pane).unwrap().id, s.id);
        assert_eq!(m.remove_pane(pane), Some(Removed { session: s.id, session_closed: true }));
        assert_eq!(m.remove_pane(pane), None);
        assert!(m.sessions().is_empty());
    }

    #[test]
    fn focus_goes_to_what_takes_the_place() {
        let mut m = Model::default();
        let s = m.create(None).clone();
        let a = s.active_pane();
        let [b, c, d] = [(); 3].map(|_| Id::new(Kind::Pane));
        assert!(m.split(a, Side::Right, b) && m.split(b, Side::Right, c));
        let tab = m.add_tab(s.id, d).unwrap();
        assert_eq!(m.sessions()[0].active_pane(), a, "new panes don't take the focus");
        m.focus(b);
        m.remove_pane(b);
        assert_eq!(m.sessions()[0].active_pane(), c);
        m.focus(d);
        assert_eq!(m.sessions()[0].current, tab);
        assert_eq!(m.remove_pane(d), Some(Removed { session: s.id, session_closed: false }));
        assert_eq!(m.sessions()[0].active_pane(), c);
    }

    #[test]
    fn zoom_ends_with_the_focus_or_the_layout() {
        let mut m = Model::default();
        let a = m.create(None).active_pane();
        let [b, c] = [(); 2].map(|_| Id::new(Kind::Pane));
        let zoomed = |m: &Model| m.sessions()[0].tabs[0].zoomed;
        m.zoom(a, None);
        assert!(!zoomed(&m), "a single pane");
        m.split(a, Side::Down, b);
        m.zoom(b, None);
        assert!(zoomed(&m) && m.sessions()[0].active_pane() == b);
        m.focus(b);
        assert!(zoomed(&m));
        m.focus(a);
        assert!(!zoomed(&m));
        m.zoom(a, Some(true));
        m.split(b, Side::Down, c);
        assert!(!zoomed(&m));
    }

    #[test]
    fn panes_move_between_sessions() {
        let mut m = Model::default();
        let (a, b) = (m.create(None).clone(), m.create(None).clone());
        let (pa, pb) = (a.active_pane(), b.active_pane());
        assert_eq!(m.move_pane(pa, Place::Beside(pa, Side::Up)), None);
        assert_eq!(m.move_pane(pa, Place::Beside(Id::new(Kind::Pane), Side::Up)), None);
        // The only pane of a session, into a new tab of the same one.
        m.rename_tab(a.current, Some("x".into()));
        assert_eq!(m.move_pane(pa, Place::NewTab(a.id)), Some(Removed { session: a.id, session_closed: false }));
        assert_eq!(m.session(a.id).unwrap().current_tab().label.as_deref(), Some("x"));
        assert_eq!(
            m.move_pane(pa, Place::Beside(pb, Side::Left)),
            Some(Removed { session: a.id, session_closed: true })
        );
        assert_eq!(m.sessions().len(), 1);
        assert_eq!(m.sessions()[0].panes(), [pa, pb]);
    }

    #[test]
    fn a_floating_pane_has_the_focus_until_another_gets_it() {
        let mut m = Model::default();
        let a = m.create(None).active_pane();
        let [b, f, g] = [(); 3].map(|_| Id::new(Kind::Pane));
        m.split(a, Side::Right, b);
        m.zoom(a, Some(true));
        assert!(m.add_float(a, f) && m.add_float(f, g));
        let tab = |m: &Model| m.sessions()[0].tabs[0].clone();
        assert_eq!(m.sessions()[0].active_pane(), a, "it is not shown at first");
        assert!(m.show_float(f, true) && tab(&m).focused() == f);
        assert!(tab(&m).zoomed, "what is under it stays as it was");
        assert!(m.focus(g) && tab(&m).focused() == g && !m.zoom(g, None));
        assert!(m.show_float(f, false) && tab(&m).focused() == g, "it was hidden already");
        assert_eq!(tab(&m).floats.last().unwrap().pane, g);
        m.focus(a);
        assert_eq!((tab(&m).focused(), tab(&m).floating, tab(&m).zoomed), (a, None, true));
        assert!(!m.show_float(a, true) && !m.place_float(a, Spot::default()));

        // Next to a floating pane is next to the pane under it.
        assert_eq!(m.move_pane(a, Place::Beside(f, Side::Up)), None);
        assert!(m.move_pane(f, Place::Beside(g, Side::Up)).is_some());
        assert_eq!(tab(&m).layout.panes(), [f, a, b]);
        // The last one takes over when nothing else is left.
        for p in [f, a, b] {
            assert!(!m.remove_pane(p).unwrap().session_closed);
        }
        assert_eq!((tab(&m).layout, tab(&m).focused(), tab(&m).floats), (Layout::Pane(g), g, vec![]));
        assert!(m.remove_pane(g).unwrap().session_closed);
    }

    #[test]
    fn a_floating_pane_stays_inside() {
        let spot = |x, y, width, height| Spot { x, y, width, height };
        assert_eq!(spot(9000, 0, 5000, 60000).fitted(), spot(5000, 0, 5000, 10000));
        assert_eq!(spot(10000, 9900, 0, 1).fitted(), spot(9500, 9500, 500, 500));
        assert_eq!(Spot::default().fitted(), Spot::default());
    }

    /// No empty or nested same-way splits, every pane once, focus and zoom on what exists.
    fn check(m: &Model, count: usize) {
        fn tree(l: &Layout, outer: Option<crate::Direction>) {
            if let Layout::Split { direction, children } = l {
                assert!(children.len() > 1 && Some(*direction) != outer, "{l:?}");
                assert!(children.iter().all(|c| c.weight > 0));
                children.iter().for_each(|c| tree(&c.layout, Some(*direction)));
            }
        }
        let mut all = Vec::new();
        for s in m.sessions() {
            assert!(s.tabs.iter().any(|t| t.id == s.current));
            for t in &s.tabs {
                tree(&t.layout, None);
                assert!(t.layout.is_valid(), "{:?}", t.layout);
                assert!(t.layout.contains(t.active));
                assert!(!t.zoomed || t.layout.panes().len() > 1);
                assert!(t.floating.is_none_or(|f| t.is_float(f)));
                all.extend(t.panes());
            }
        }
        assert_eq!(all.len(), count);
        all.sort();
        all.dedup();
        assert_eq!(all.len(), count);
    }

    #[test]
    fn only_sound_sessions_are_restored() {
        let mut m = Model::default();
        let a = m.create(None).active_pane();
        m.split(a, Side::Right, Id::new(Kind::Pane));
        let good = m.create(None).clone();
        let split = m.sessions()[0].clone();
        let with = |change: fn(&mut Session)| {
            let mut s = split.clone();
            change(&mut s);
            Model::restore([s, good.clone()]).sessions().len()
        };
        assert_eq!(with(|_| ()), 2);
        assert_eq!(with(|s| s.current = Id::new(Kind::Tab)), 1);
        assert_eq!(with(|s| s.tabs.clear()), 1);
        assert_eq!(with(|s| s.tabs[0].active = Id::new(Kind::Pane)), 1);
        assert_eq!(with(|s| s.tabs.push(s.tabs[0].clone())), 1);
        assert_eq!(with(|s| children(s)[0].weight = 0), 1);
        assert_eq!(with(|s| drop(children(s).pop())), 1);
        assert_eq!(with(|s| children(s)[0].layout = children(s)[1].layout.clone()), 1);
        assert_eq!(Model::restore([good.clone(), good.clone()]).sessions().len(), 1);
    }

    fn children(s: &mut Session) -> &mut Vec<crate::Child> {
        let Layout::Split { children, .. } = &mut s.tabs[0].layout else { panic!("a split") };
        children
    }

    #[test]
    fn any_sequence_of_changes_keeps_the_model_valid() {
        for seed in 1..200u64 {
            let mut state = seed;
            // A small generator, so a failure can be repeated from its seed.
            let mut below = |n: usize| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (state >> 33) as usize % n
            };
            let mut m = Model::default();
            m.create(None);
            m.create(None);
            let mut count = 2;
            for _ in 0..80 {
                let panes: Vec<Id> = m.sessions().iter().flat_map(Session::panes).collect();
                if panes.is_empty() {
                    break;
                }
                let (pane, other) = (panes[below(panes.len())], panes[below(panes.len())]);
                let side = [Side::Left, Side::Right, Side::Up, Side::Down][below(4)];
                let session = m.session_of(other).unwrap().id;
                let floats = |p: Id| m.tab_of(p).unwrap().is_float(p);
                let (floating, under) = (floats(pane), m.tab_of(other).unwrap().active);
                let at = if floats(other) { under } else { other };
                match below(13) {
                    0..=2 => {
                        assert!(m.split(pane, side, Id::new(Kind::Pane)));
                        count += 1;
                    }
                    3 => {
                        m.add_tab(session, Id::new(Kind::Pane));
                        count += 1;
                    }
                    4 => {
                        m.remove_pane(pane);
                        count -= 1;
                    }
                    5 => assert_eq!(m.move_pane(pane, Place::Beside(other, side)).is_some(), pane != at),
                    6 => assert!(m.move_pane(pane, Place::NewTab(session)).is_some()),
                    7 => assert_eq!(m.zoom(pane, None), !floating),
                    8 => {
                        assert!(m.add_float(pane, Id::new(Kind::Pane)));
                        count += 1;
                    }
                    9 => assert_eq!(m.show_float(pane, below(2) == 0), floating),
                    10 => {
                        let split = m.tab_of(pane).unwrap().layout.panes().len() > 1;
                        assert_eq!(m.turn(pane), split);
                    }
                    _ => assert!(m.focus(pane)),
                }
                check(&m, count);
            }
        }
    }
}
