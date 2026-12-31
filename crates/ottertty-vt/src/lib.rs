//! The only place that touches `libghostty-vt`.
mod appearance;
mod contrast;
mod find;
mod frame;
#[cfg(test)]
mod handover_tests;
mod keys;
mod link;
mod pictures;
mod pointer;
mod prompts;
mod term;

pub use appearance::Appearance;
pub use find::{Found, Mark};
pub use frame::{Cell, Cursor, CursorShape, Frame, Rgb, Row, Text, Underline};
pub use keys::{KeyError, KeyPress, Modifiers, parse_key};
pub use link::{FilePlace, Link, LinkTo};
pub use pictures::{Picture, PictureId, PictureLayer, Pixels};
pub use pointer::{Mouse, MouseAction, MouseButton, Select};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
pub use term::{CaptureFormat, LineMark, Place, Scroll, StatusEvent, Term};

/// Snapshots can only be read by the same libghostty revision that wrote them.
pub const SNAPSHOT_FORMAT: &str = "ghostty-2ebb50de";
/// The usual history limit per terminal, in bytes.
pub const SCROLLBACK: usize = 64 << 20;

static LIMIT: AtomicUsize = AtomicUsize::new(SCROLLBACK);

/// Changes the history limit of the terminals that this process makes from now on.
pub fn set_scrollback(bytes: usize) {
    LIMIT.store(bytes, Relaxed);
}

pub(crate) fn scrollback() -> usize {
    LIMIT.load(Relaxed)
}

#[derive(Debug, thiserror::Error)]
#[error("terminal error: {0:?}")]
pub struct Error(libghostty_vt::error::Error);

impl From<libghostty_vt::error::Error> for Error {
    fn from(e: libghostty_vt::error::Error) -> Self {
        Error(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
