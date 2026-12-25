//! Finds or creates the session a window shows. Runs off the main thread.
use ottertty_client::{Address, Client, Error, Result};
use ottertty_proto::api::{Call, CreateParams, Empty, ServerStatus, SessionInfo, SessionList, SessionParams};

/// The session `wanted`, else the one used last, else a new one.
pub fn open(at: &Address, wanted: Option<&str>) -> Result<SessionInfo> {
    let mut client = Client::connect_or_start(at)?;
    if let Some(name) = wanted {
        return client.call(Call::SessionGet(SessionParams { session: name.into() }));
    }
    let list: SessionList = client.call(Call::SessionList(Empty {}))?;
    match list.sessions.into_iter().max_by_key(|s| s.used) {
        Some(s) => Ok(s),
        None => client.call(Call::SessionCreate(CreateParams::default())),
    }
}

/// The same session as before if it still exists, else as [`open`] without a wish.
pub fn reopen(at: &Address, id: Option<&str>) -> Result<SessionInfo> {
    match open(at, id) {
        Err(Error::Api(_)) if id.is_some() => open(at, None),
        found => found,
    }
}

/// The session, once a server that is starting again has restored it. Never starts one.
pub fn returned(at: &Address, id: &str) -> Option<SessionInfo> {
    let mut client = Client::connect(at).ok()?;
    client.call(Call::SessionGet(SessionParams { session: id.into() })).ok()
}

/// Which build the server is. Empty if it's too old to say.
pub fn build(at: &Address) -> Result<String> {
    Ok(Client::connect(at)?.call::<ServerStatus>(Call::ServerStatus(Empty {}))?.build)
}

pub fn create(at: &Address) -> Result<SessionInfo> {
    Client::connect_or_start(at)?.call(Call::SessionCreate(CreateParams::default()))
}

pub fn list(at: &Address) -> Result<Vec<SessionInfo>> {
    let list: SessionList = Client::connect(at)?.call(Call::SessionList(Empty {}))?;
    Ok(list.sessions)
}
