//! `length u32 | type u8 | stream u32 | payload`, little endian. `length` counts the payload only.
use std::io::{self, Read, Write};

pub const HEADER_LEN: usize = 9;
pub const MAX_PAYLOAD: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameKind {
    /// JSON: handshake, requests, responses, events. The stream is always 0.
    Control = 1,
    /// Part of a terminal snapshot.
    Snapshot = 2,
    /// The snapshot is complete. It replaces the client's copy.
    SnapshotEnd = 3,
    /// Raw bytes from the PTY.
    Output = 4,
    /// The pane has a new size: columns and rows, both u16.
    Resized = 5,
    /// The program has ended and the stream is over.
    Exit = 6,
    /// Raw bytes for the PTY, from client to server.
    Input = 7,
    /// Part of a capture.
    Capture = 8,
    /// The capture is complete.
    CaptureEnd = 9,
}

impl TryFrom<u8> for FrameKind {
    type Error = FrameError;
    fn try_from(v: u8) -> Result<Self, FrameError> {
        use FrameKind::*;
        [Control, Snapshot, SnapshotEnd, Output, Resized, Exit, Input, Capture, CaptureEnd]
            .into_iter()
            .find(|k| *k as u8 == v)
            .ok_or(FrameError::UnknownKind(v))
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("frame payload of {0} bytes is over the limit of {MAX_PAYLOAD}")]
    TooLong(usize),
    #[error("unknown frame type {0}")]
    UnknownKind(u8),
}

impl From<FrameError> for io::Error {
    fn from(e: FrameError) -> Self {
        io::Error::new(io::ErrorKind::InvalidData, e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub len: usize,
    pub kind: FrameKind,
    pub stream: u32,
}

impl Header {
    /// Panics if `len` is over [`MAX_PAYLOAD`]: senders split their data first.
    pub fn new(kind: FrameKind, stream: u32, len: usize) -> Self {
        assert!(len <= MAX_PAYLOAD, "frame payload too long: {len}");
        Header { len, kind, stream }
    }

    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut b = [0; HEADER_LEN];
        b[..4].copy_from_slice(&(self.len as u32).to_le_bytes());
        b[4] = self.kind as u8;
        b[5..].copy_from_slice(&self.stream.to_le_bytes());
        b
    }

    pub fn decode(b: &[u8; HEADER_LEN]) -> Result<Self, FrameError> {
        let len = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
        if len > MAX_PAYLOAD {
            return Err(FrameError::TooLong(len));
        }
        let stream = u32::from_le_bytes([b[5], b[6], b[7], b[8]]);
        Ok(Header { len, kind: b[4].try_into()?, stream })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: FrameKind,
    pub stream: u32,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn write_to(&self, w: &mut impl Write) -> io::Result<()> {
        w.write_all(&Header::new(self.kind, self.stream, self.payload.len()).encode())?;
        w.write_all(&self.payload)
    }

    /// `None` when the other side closed the connection between frames.
    pub fn read_from(r: &mut impl Read) -> io::Result<Option<Frame>> {
        let mut head = [0; HEADER_LEN];
        let mut n = 0;
        while n < HEADER_LEN {
            match r.read(&mut head[n..]) {
                Ok(0) if n == 0 => return Ok(None),
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(k) => n += k,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        let h = Header::decode(&head)?;
        let mut payload = vec![0; h.len];
        r.read_exact(&mut payload)?;
        Ok(Some(Frame { kind: h.kind, stream: h.stream, payload }))
    }
}

/// The size of a terminal, as a resize frame tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    /// The size of a cell in pixels, which pictures depend on. Older servers don't tell.
    pub cell: Option<(u16, u16)>,
}

pub fn encode_size(cols: u16, rows: u16, cell: (u16, u16)) -> [u8; 8] {
    let ([a, b], [c, d]) = (cols.to_le_bytes(), rows.to_le_bytes());
    let ([e, f], [g, h]) = (cell.0.to_le_bytes(), cell.1.to_le_bytes());
    [a, b, c, d, e, f, g, h]
}

pub fn decode_size(b: &[u8]) -> Option<Size> {
    let n = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    match b.len() {
        4 => Some(Size { cols: n(0), rows: n(2), cell: None }),
        8 => Some(Size { cols: n(0), rows: n(2), cell: Some((n(4), n(6))) }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns at most `step` bytes at a time.
    struct Slow<'a>(&'a [u8], usize);
    impl Read for Slow<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.1.min(buf.len()).min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    fn sample() -> (Vec<Frame>, Vec<u8>) {
        let frames = vec![
            Frame { kind: FrameKind::Control, stream: 0, payload: b"{}".to_vec() },
            Frame { kind: FrameKind::Output, stream: 0x01020304, payload: vec![0, 255, 27] },
            Frame { kind: FrameKind::SnapshotEnd, stream: 7, payload: vec![] },
        ];
        let mut bytes = vec![];
        frames.iter().for_each(|f| f.write_to(&mut bytes).unwrap());
        (frames, bytes)
    }

    #[test]
    fn survives_any_chunking() {
        let (frames, bytes) = sample();
        for step in 1..=bytes.len() {
            let mut r = Slow(&bytes, step);
            let mut got = vec![];
            while let Some(f) = Frame::read_from(&mut r).unwrap() {
                got.push(f);
            }
            assert_eq!(got, frames, "step {step}");
        }
    }

    #[test]
    fn a_cut_at_any_byte_is_never_a_wrong_frame() {
        let (frames, bytes) = sample();
        for cut in 0..bytes.len() {
            let mut r = &bytes[..cut];
            let mut got = vec![];
            while let Ok(Some(f)) = Frame::read_from(&mut r) {
                got.push(f);
            }
            assert_eq!(got[..], frames[..got.len()], "cut {cut}");
            assert!(got.len() < frames.len());
        }
    }

    #[test]
    fn rejects_bad_headers_before_reading_the_payload() {
        let mut head = Header::new(FrameKind::Output, 1, 0).encode();
        head[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Header::decode(&head), Err(FrameError::TooLong(u32::MAX as usize)));
        let mut head = Header::new(FrameKind::Output, 1, 0).encode();
        head[4] = 200;
        assert_eq!(Header::decode(&head), Err(FrameError::UnknownKind(200)));
    }

    #[test]
    fn layout_is_fixed() {
        assert_eq!(Header::new(FrameKind::Output, 0x01020304, 5).encode(), [5, 0, 0, 0, 4, 4, 3, 2, 1]);
        let size = Size { cols: 80, rows: 24, cell: Some((9, 18)) };
        assert_eq!(decode_size(&encode_size(80, 24, (9, 18))), Some(size));
        // From a server that doesn't tell the cell yet.
        assert_eq!(decode_size(&[80, 0, 24, 0]), Some(Size { cell: None, ..size }));
        assert_eq!(decode_size(&[80, 0, 24, 0, 9]), None);
    }
}
