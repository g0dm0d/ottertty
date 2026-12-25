//! What is waiting to be written to one client.
use bytes::Bytes;
use ottertty_proto::{
    api::{ApiError, ErrorCode, Event, ServerMessage},
    frame::{FrameKind, Header, MAX_PAYLOAD},
};
use serde::Serialize;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt, BufWriter},
    sync::{Notify, mpsc},
};

pub type ClientId = u64;

/// Unread control messages a client may have before it is disconnected.
const MAX_CONTROL: usize = 16 << 20;

enum Control {
    Message(Vec<u8>),
    Close,
}

struct Data {
    kind: FrameKind,
    stream: u32,
    payload: Bytes,
    /// Reduced once the frame is written.
    queued: Option<Arc<AtomicUsize>>,
}

/// The sending side. Never blocks, so a client that stops reading can't hold up anyone else.
#[derive(Clone)]
pub struct Outbox {
    pub client: ClientId,
    control: mpsc::UnboundedSender<Control>,
    control_queued: Arc<AtomicUsize>,
    data: mpsc::UnboundedSender<Data>,
    /// Wakes the connection when it has to be cut off.
    pub overflow: Arc<Notify>,
}

pub struct Writer {
    control: mpsc::UnboundedReceiver<Control>,
    control_queued: Arc<AtomicUsize>,
    data: mpsc::UnboundedReceiver<Data>,
}

pub fn outbox(client: ClientId) -> (Outbox, Writer) {
    let (control, control_rx) = mpsc::unbounded_channel();
    let (data, data_rx) = mpsc::unbounded_channel();
    let control_queued = Arc::new(AtomicUsize::new(0));
    (
        Outbox { client, control, control_queued: control_queued.clone(), data, overflow: Arc::default() },
        Writer { control: control_rx, control_queued, data: data_rx },
    )
}

impl Outbox {
    pub fn json(&self, message: &impl Serialize) {
        let bytes = serde_json::to_vec(message).expect("messages serialize");
        debug_assert!(bytes.len() <= MAX_PAYLOAD);
        if self.control_queued.fetch_add(bytes.len(), SeqCst) > MAX_CONTROL {
            self.overflow.notify_one();
            return;
        }
        let _ = self.control.send(Control::Message(bytes));
    }

    pub fn event(&self, event: &Event) {
        self.json(event);
    }

    /// Ends the connection after the control messages sent so far.
    pub fn close(&self) {
        let _ = self.control.send(Control::Close);
    }

    /// Sends data in frames of a valid size. An empty payload is one empty frame.
    pub fn data(&self, kind: FrameKind, stream: u32, mut payload: Bytes, queued: Option<&Arc<AtomicUsize>>) {
        loop {
            let part = payload.split_to(payload.len().min(MAX_PAYLOAD));
            if let Some(q) = queued {
                q.fetch_add(part.len(), SeqCst);
            }
            let _ = self.data.send(Data { kind, stream, payload: part, queued: queued.cloned() });
            if payload.is_empty() {
                return;
            }
        }
    }
}

impl Writer {
    /// Writes until closed. Control messages always go before waiting data.
    pub async fn run(mut self, socket: impl AsyncWrite + Unpin) -> io::Result<()> {
        let mut w = BufWriter::with_capacity(64 << 10, socket);
        loop {
            if self.control.is_empty() && self.data.is_empty() {
                w.flush().await?;
            }
            tokio::select! {
                biased;
                message = self.control.recv() => match message {
                    Some(Control::Message(m)) => {
                        w.write_all(&Header::new(FrameKind::Control, 0, m.len()).encode()).await?;
                        w.write_all(&m).await?;
                        self.control_queued.fetch_sub(m.len(), SeqCst);
                    }
                    Some(Control::Close) | None => return w.shutdown().await,
                },
                Some(d) = self.data.recv() => {
                    w.write_all(&Header::new(d.kind, d.stream, d.payload.len()).encode()).await?;
                    w.write_all(&d.payload).await?;
                    if let Some(q) = d.queued {
                        q.fetch_sub(d.payload.len(), SeqCst);
                    }
                }
            }
        }
    }
}

/// Answers one request, from whichever thread has the answer.
pub struct Reply {
    pub id: u64,
    pub outbox: Outbox,
}

impl Reply {
    pub fn ok(self, result: &impl Serialize) {
        let result = serde_json::to_value(result).expect("results serialize");
        // Rare enough that serializing twice doesn't matter: thousands of sessions.
        if result.to_string().len() > MAX_PAYLOAD - 100 {
            return self.err(ApiError::new(ErrorCode::Internal, "the result is too large"));
        }
        self.outbox.json(&ServerMessage::Result { id: self.id, result });
    }

    pub fn err(self, error: ApiError) {
        self.outbox.json(&ServerMessage::Error { id: Some(self.id), error });
    }

    pub fn send(self, result: Result<impl Serialize, ApiError>) {
        match result {
            Ok(r) => self.ok(&r),
            Err(e) => self.err(e),
        }
    }
}
