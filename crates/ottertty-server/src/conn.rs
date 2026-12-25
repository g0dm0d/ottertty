//! One client connection: the handshake, then requests and input.
use crate::{
    hub::Msg,
    outbox::{ClientId, Outbox, Reply, outbox},
};
use ottertty_proto::{
    PROTOCOL_VERSION,
    api::{ApiError, Call, ErrorCode, Hello, HelloReply, Request, ServerMessage, Welcome},
    frame::{Frame, FrameKind, HEADER_LEN, Header},
};
use std::{io, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, BufReader},
    net::UnixStream,
    sync::{Semaphore, mpsc::UnboundedSender, oneshot},
    time::timeout,
};

/// Input from one client that no PTY has taken yet. Past this the client isn't read.
const MAX_INPUT: usize = 4 << 20;

pub async fn serve(stream: UnixStream, id: ClientId, hub: UnboundedSender<Msg>) {
    // SAFETY: getuid has no preconditions.
    let me = unsafe { libc::getuid() };
    match stream.peer_cred() {
        Ok(c) if c.uid() == me => {}
        other => return tracing::warn!("refused a connection from another user: {other:?}"),
    }
    let (reader, writer) = stream.into_split();
    let (out, w) = outbox(id);
    let mut writing = tokio::spawn(w.run(writer));
    let reading = read(BufReader::with_capacity(64 << 10, reader), &out, &hub);
    let gone = tokio::select! {
        r = reading => {
            if let Err(e) = r {
                tracing::debug!(id, "connection ended: {e}");
            }
            false
        }
        _ = &mut writing => true,
        _ = out.overflow.notified() => {
            tracing::warn!(id, "disconnected a client that doesn't read");
            writing.abort();
            true
        }
    };
    let _ = hub.send(Msg::Disconnected(id));
    out.close();
    if !gone {
        // The client may be gone or stuck. Its last messages get a moment, not forever.
        if timeout(Duration::from_secs(1), &mut writing).await.is_err() {
            writing.abort();
        }
    }
}

async fn read(mut r: impl AsyncRead + Unpin, out: &Outbox, hub: &UnboundedSender<Msg>) -> io::Result<()> {
    let Ok(first) = timeout(Duration::from_secs(10), next(&mut r)).await else {
        return Err(io::ErrorKind::TimedOut.into());
    };
    let Some(first) = first? else { return Ok(()) };
    let snapshots = match greet(&first) {
        Ok(snapshots) => snapshots,
        Err(e) => {
            out.json(&HelloReply::Error(e));
            return Ok(());
        }
    };
    // Registered before the welcome: once welcomed, a client can count on the server staying.
    let (registered, wait) = oneshot::channel();
    let _ = hub.send(Msg::Connected { outbox: out.clone(), snapshots, registered });
    if wait.await.is_err() {
        return Ok(()); // Shutting down. The client starts over.
    }
    out.json(&HelloReply::Welcome(Welcome {
        protocol: PROTOCOL_VERSION,
        version: crate::VERSION.into(),
        snapshot_format: ottertty_vt::SNAPSHOT_FORMAT.into(),
        encoding: "json".into(),
    }));

    let budget = Arc::new(Semaphore::new(MAX_INPUT));
    let take = |n: usize| budget.clone().acquire_many_owned(n.clamp(1, MAX_INPUT) as u32);
    loop {
        let frame = match next(&mut r).await {
            Ok(Some(f)) => f,
            Ok(None) => return Ok(()),
            Err(e) => {
                if e.kind() == io::ErrorKind::InvalidData {
                    // Where the next frame starts is unknown, so the connection can't go on.
                    invalid(out, e.to_string());
                }
                return Err(e);
            }
        };
        let message = match frame.kind {
            FrameKind::Control => {
                let request: Request = match serde_json::from_slice(&frame.payload) {
                    Ok(r) => r,
                    Err(e) => {
                        invalid(out, format!("not a request: {e}"));
                        continue;
                    }
                };
                let reply = Reply { id: request.id, outbox: out.clone() };
                match Call::parse(&request.method, request.params) {
                    Ok(call) => {
                        let input = match &call {
                            Call::PaneWrite(p) => p.text.len(),
                            Call::PaneSendKey(p) => p.keys.len() * 16,
                            _ => 0,
                        };
                        let permit = if input > 0 { take(input).await.ok() } else { None };
                        Msg::Call { call, reply, permit }
                    }
                    Err(e) => {
                        reply.err(e);
                        continue;
                    }
                }
            }
            FrameKind::Input => {
                let permit = take(frame.payload.len()).await.ok();
                Msg::Input { client: out.client, stream: frame.stream, bytes: frame.payload, permit }
            }
            other => {
                invalid(out, format!("clients don't send {other:?} frames"));
                return Ok(());
            }
        };
        if hub.send(message).is_err() {
            return Ok(());
        }
    }
}

fn invalid(out: &Outbox, message: String) {
    out.json(&ServerMessage::Error { id: None, error: ApiError::new(ErrorCode::InvalidRequest, message) });
}

/// Checks the first frame. Returns whether snapshots can be exchanged.
fn greet(frame: &Frame) -> Result<bool, ApiError> {
    let bad = |m: String| ApiError::new(ErrorCode::InvalidRequest, m);
    if frame.kind != FrameKind::Control {
        return Err(bad("the first frame must be a hello".into()));
    }
    // Read first and alone: other fields may change between versions.
    let protocol =
        serde_json::from_slice::<serde_json::Value>(&frame.payload).ok().and_then(|v| v["protocol"].as_u64());
    match protocol {
        None => return Err(bad("the first message must be a hello".into())),
        Some(p) if p != PROTOCOL_VERSION as u64 => {
            let side = if p < PROTOCOL_VERSION as u64 { "client" } else { "server" };
            let text = format!("client speaks protocol {p}, server speaks {PROTOCOL_VERSION}: update the {side}");
            return Err(ApiError::new(ErrorCode::Unsupported, text));
        }
        Some(_) => {}
    }
    let hello: Hello = serde_json::from_slice(&frame.payload).map_err(|e| bad(format!("not a hello: {e}")))?;
    if !hello.encodings.iter().any(|e| e == "json") {
        return Err(ApiError::new(ErrorCode::Unsupported, "the server only supports the json encoding"));
    }
    Ok(hello.snapshot_format == ottertty_vt::SNAPSHOT_FORMAT)
}

async fn next(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<Frame>> {
    let mut head = [0; HEADER_LEN];
    if r.read(&mut head[..1]).await? == 0 {
        return Ok(None);
    }
    r.read_exact(&mut head[1..]).await?;
    let h = Header::decode(&head)?;
    let mut payload = vec![0; h.len];
    r.read_exact(&mut payload).await?;
    Ok(Some(Frame { kind: h.kind, stream: h.stream, payload }))
}

/// Returns to the budget of the client once a PTY has taken the input.
pub type InputPermit = Option<tokio::sync::OwnedSemaphorePermit>;
