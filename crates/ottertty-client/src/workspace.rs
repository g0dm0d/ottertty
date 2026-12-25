//! A session as a window sees it: what the server last said about it, and a way to change it.
use crate::Address;
use crate::{Client, Error, Result, is_code};
use crossbeam_channel::{Receiver, Sender, unbounded};
use ottertty_proto::api::*;
use serde_json::Value;
use std::{collections::HashSet, sync::Arc, thread};

/// Whether the session is still there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Live,
    /// Its last program has ended, or somebody closed it.
    Closed,
    /// The server is gone.
    Lost,
}

/// A command that ended in a shell that tells about its commands.
struct Ended {
    pane: String,
    exit: Option<i32>,
}

enum Update {
    /// The session, and the commands that have ended in it.
    Session(Box<SessionInfo>, Vec<Ended>),
    Closed,
    Lost,
    /// The server refused a change.
    Refused(String),
}

/// Whether a tab on screen lets one see how a command in this pane ended. A zoomed neighbor
/// doesn't count: whoever zooms knows what is behind it.
fn shown(tab: &TabInfo, pane: &str) -> bool {
    tab.panes.iter().any(|p| p.id == pane) && (tab.active_pane == pane || !tab.floats.iter().any(|f| f == pane))
}

/// Panes whose command failed while their tab was not on screen. The tab bar shows a sign
/// for them until the tab is shown, since a failure there is easy to miss. A program's own
/// status says more and comes first.
#[derive(Default)]
struct Failed {
    panes: HashSet<String>,
}

impl Failed {
    /// Remembers a command that ended badly, if its tab was hidden. Zero is a success and
    /// 130 is Ctrl+C, so neither is a failure.
    fn ended(&mut self, session: &SessionInfo, pane: &str, exit: Option<i32>) {
        let hidden = session.current().is_none_or(|t| !shown(t, pane));
        let bad = exit.is_some_and(|code| !matches!(code, 0 | 130));
        if bad && hidden {
            self.panes.insert(pane.into());
        }
    }

    /// Forgets panes that are gone or whose tab is on screen now.
    fn keep(&mut self, session: &SessionInfo) {
        self.panes.retain(|pane| {
            session.panes().any(|p| &p.id == pane) && !session.current().is_some_and(|t| shown(t, pane))
        });
    }

    fn has(&self, pane: &str) -> bool {
        self.panes.contains(pane)
    }
}

/// Two connections with a thread each: one listens for events and asks for the session
/// after every one, the other sends changes. Nothing here waits for the server.
pub struct Workspace {
    pub session: SessionInfo,
    status: Status,
    updates: Receiver<Update>,
    changes: Sender<Call>,
    /// Commands that failed while their tab was hidden.
    failed: Failed,
    /// Closed on drop, which ends the listening thread.
    listener: std::os::unix::net::UnixStream,
}

impl Workspace {
    /// `wake` runs on another thread whenever there is something to [`pump`](Self::pump).
    pub fn open(to: impl Into<Address>, session: &str, wake: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let to = to.into();
        let (mut events, mut requests) = (Client::connect(&to)?, Client::connect(&to)?);
        let id: SessionInfo = events.call(get(session))?;
        let id = id.id;
        events.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams { session: Some(id.clone()) }))?;
        // Again, for what changed before the subscription.
        let session: SessionInfo = events.call(get(&id))?;
        let listener = events.try_clone_socket()?;
        let (tx, updates) = unbounded();
        let (changes, jobs) = unbounded::<Call>();
        let wake = Arc::new(wake);
        let (answers, wake_too) = (tx.clone(), Arc::clone(&wake));
        thread::Builder::new().name("workspace-events".into()).spawn(move || {
            loop {
                let update = next(&mut events, &id);
                let last = !matches!(update, Update::Session(..));
                if tx.send(update).is_err() {
                    return;
                }
                wake();
                if last {
                    return;
                }
            }
        })?;
        thread::Builder::new().name("workspace-changes".into()).spawn(move || {
            // Ends when the workspace is dropped.
            for call in jobs {
                match requests.call::<Value>(call) {
                    Ok(_) => {}
                    Err(Error::Api(e)) => {
                        let _ = answers.send(Update::Refused(e.message));
                        wake_too();
                    }
                    // Over a network this connection can break alone. A window that goes on
                    // without it would look alive and do nothing.
                    Err(_) => {
                        let _ = answers.send(Update::Lost);
                        return wake_too();
                    }
                }
            }
        })?;
        Ok(Workspace { session, status: Status::Live, updates, changes, failed: Failed::default(), listener })
    }

    /// Takes in what the server has said. Returns what it refused to do.
    pub fn pump(&mut self) -> Vec<String> {
        let mut refused = vec![];
        for update in self.updates.try_iter() {
            match update {
                Update::Session(session, ended) => {
                    self.session = *session;
                    for Ended { pane, exit } in ended {
                        self.failed.ended(&self.session, &pane, exit);
                    }
                    self.failed.keep(&self.session);
                }
                Update::Closed => self.status = Status::Closed,
                Update::Lost => self.status = Status::Lost,
                Update::Refused(why) => refused.push(why),
            }
        }
        refused
    }

    pub fn status(&self) -> Status {
        self.status
    }

    /// Asks the server for a change. The answer comes as a new session.
    pub fn change(&self, call: Call) {
        // Fails only without a connection, which `status` reports.
        let _ = self.changes.send(call);
    }

    /// The tab on screen.
    pub fn tab(&self) -> &TabInfo {
        self.session.current().unwrap_or(&self.session.tabs[0])
    }

    /// The focused pane.
    pub fn pane(&self) -> &str {
        &self.tab().active_pane
    }

    /// Whether a command in this pane failed while its tab was hidden.
    pub fn failed(&self, pane: &str) -> bool {
        self.failed.has(pane)
    }

    /// Focuses a pane, here at once, so that keys pressed right after a click go there.
    pub fn focus(&mut self, pane: &str) {
        let Some(tab) = self.session.tabs.iter_mut().find(|t| t.panes.iter().any(|p| p.id == pane)) else { return };
        if tab.active_pane == pane && self.session.current_tab == tab.id {
            return;
        }
        if tab.floats.iter().any(|f| f == pane) {
            // Only the server knows its place.
            if tab.active_pane != pane {
                return self.change(Call::PaneFocus(FocusParams { target: target(pane), side: None }));
            }
        } else {
            tab.zoomed &= tab.under() == pane;
            tab.floating = None;
            tab.active_pane = pane.into();
        }
        self.session.current_tab.clone_from(&tab.id);
        self.change(Call::PaneFocus(FocusParams { target: target(pane), side: None }));
        self.failed.keep(&self.session);
    }

    /// Puts a tab at the place of another one, here at once.
    pub fn move_tab(&mut self, tab: &str, index: usize) {
        let Some(from) = self.session.tabs.iter().position(|t| t.id == tab) else { return };
        let moved = self.session.tabs.remove(from);
        let index = index.min(self.session.tabs.len());
        self.session.tabs.insert(index, moved);
        self.change(Call::TabMove(MoveTabParams { tab: tab.into(), index }));
    }

    /// Moves or resizes the floating pane on screen, here at once.
    pub fn place_floating(&mut self, spot: Spot) {
        let id = self.tab().id.clone();
        let tab = self.session.tabs.iter_mut().find(|t| t.id == id);
        if let Some(f) = tab.and_then(|t| t.floating.as_mut()) {
            f.spot = spot;
            let target = target(&f.pane);
            self.change(Call::PanePlaceFloating(PlaceFloatingParams { target, spot }));
        }
    }

    /// Changes the shares in a split of the current tab, here at once.
    pub fn set_weights(&mut self, path: Vec<usize>, weights: Vec<u32>) {
        let id = self.tab().id.clone();
        if let Some(tab) = self.session.tabs.iter_mut().find(|t| t.id == id) {
            crate::geometry::set_weights(&mut tab.layout, &path, &weights);
        }
        self.change(Call::LayoutSetWeights(WeightsParams { tab: id, path, weights }));
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = self.listener.shutdown(std::net::Shutdown::Both);
    }
}

pub fn target(pane: &str) -> Target {
    Target { pane: Some(pane.into()), session: None }
}

fn get(session: &str) -> Call {
    Call::SessionGet(SessionParams { session: session.into() })
}

/// Waits for an event and returns what the session looks like after it.
fn next(events: &mut Client, id: &str) -> Update {
    let first = match events.event() {
        Ok(e) if e.kind == EventKind::SessionClosed => return Update::Closed,
        Ok(e) => e,
        Err(_) => return Update::Lost,
    };
    let session = events.call::<SessionInfo>(get(id));
    // Whatever was announced before this answer is in it already, except for how commands ended.
    let ended = std::iter::once(first).chain(events.take_events()).filter_map(|e| match e.kind {
        EventKind::PaneCommandEnded { pane, exit } => Some(Ended { pane, exit }),
        _ => None,
    });
    let ended = ended.collect();
    match session {
        Ok(s) => Update::Session(Box::new(s), ended),
        Err(_) if is_code(&session, ErrorCode::NotFound) => Update::Closed,
        Err(_) => Update::Lost,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ottertty_proto::api::{LayoutInfo, PaneInfo, TabInfo};

    /// Two tabs with one pane each; `t_1` is the one on screen.
    fn session() -> SessionInfo {
        let pane = |id: &str| PaneInfo {
            id: id.into(),
            command: "zsh".into(),
            directory: "/tmp".into(),
            title: String::new(),
            cols: 80,
            rows: 24,
            exit: None,
            status: None,
            resume: None,
            shell: None,
        };
        let tab = |id: &str, active: &str| TabInfo {
            id: id.into(),
            label: None,
            layout: LayoutInfo::Pane { pane: active.into() },
            active_pane: active.into(),
            zoomed: false,
            floating: None,
            floats: vec![],
            panes: vec![pane(active)],
        };
        SessionInfo {
            id: "s_1".into(),
            label: None,
            tabs: vec![tab("t_1", "p_1"), tab("t_2", "p_2")],
            current_tab: "t_1".into(),
            used: 0,
        }
    }

    #[test]
    fn a_command_that_fails_in_another_tab_is_remembered() {
        let mut failed = Failed::default();
        let s = session();
        failed.ended(&s, "p_2", Some(1));
        failed.keep(&s);
        assert!(failed.has("p_2"));
        // One that fails in the tab on the screen needs no sign.
        failed.ended(&s, "p_1", Some(1));
        failed.keep(&s);
        assert!(!failed.has("p_1"));
    }

    #[test]
    fn only_a_failure_is_remembered() {
        for exit in [Some(0), Some(130), None] {
            let mut failed = Failed::default();
            let s = session();
            failed.ended(&s, "p_2", exit);
            failed.keep(&s);
            assert!(!failed.has("p_2"), "{exit:?}");
        }
    }

    #[test]
    fn showing_the_tab_forgets_it() {
        let mut failed = Failed::default();
        let mut s = session();
        failed.ended(&s, "p_2", Some(1));
        failed.keep(&s);
        assert!(failed.has("p_2"));
        s.current_tab = "t_2".into();
        failed.keep(&s);
        assert!(!failed.has("p_2"));
    }

    #[test]
    fn closing_the_pane_forgets_it() {
        let mut failed = Failed::default();
        let mut s = session();
        failed.ended(&s, "p_2", Some(1));
        failed.keep(&s);
        assert!(failed.has("p_2"));
        s.tabs[1].panes.clear();
        failed.keep(&s);
        assert!(!failed.has("p_2"));
    }
}
