//! Finds text in the panes of all sessions.
use crate::{Client, Result, is_code, sessions};
use ottertty_proto::api::*;
use serde::Serialize;

/// A pane that shows the text, or has it in its history.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hit {
    pub session: String,
    pub session_name: String,
    pub pane: String,
    pub command: String,
    pub directory: String,
    /// How many lines have it.
    pub total: usize,
    /// The newest of them, newest first.
    pub lines: Vec<String>,
}

/// Searches every pane of a server, the session used last first.
pub fn everywhere(client: &mut Client, text: &str, limit: usize) -> Result<Vec<Hit>> {
    let mut list = client.call::<SessionList>(Call::SessionList(Empty {}))?.sessions;
    list.sort_by_key(|s| std::cmp::Reverse(s.used));
    let mut hits = vec![];
    for s in &list {
        for p in s.panes() {
            let target = Target { pane: Some(p.id.clone()), session: None };
            let found =
                client.call::<SearchResult>(Call::PaneSearch(SearchParams { target, text: text.into(), limit }));
            if is_code(&found, ErrorCode::NotFound) {
                continue; // It was closed just now.
            }
            let SearchResult { total, lines } = found?;
            if total > 0 {
                hits.push(Hit {
                    session: s.id.clone(),
                    session_name: sessions::name(s),
                    pane: p.id.clone(),
                    command: p.command.clone(),
                    directory: p.directory.clone(),
                    total,
                    lines,
                });
            }
        }
    }
    Ok(hits)
}
