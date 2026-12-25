//! The only place that touches `libghostty-vt`.
mod appearance;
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
pub use pictures::{Picture, PictureId, PictureLayer, Pixels};
pub use pointer::{Mouse, MouseAction, MouseButton, Select};
pub use term::{CaptureFormat, LineMark, Scroll, StatusEvent, Term};

/// Snapshots can only be read by the same libghostty revision that wrote them.
pub const SNAPSHOT_FORMAT: &str = "ghostty-2ebb50de";
/// History limit per terminal, in bytes.
pub const SCROLLBACK: usize = 64 << 20;

#[derive(Debug, thiserror::Error)]
#[error("terminal error: {0:?}")]
pub struct Error(libghostty_vt::error::Error);

impl From<libghostty_vt::error::Error> for Error {
    fn from(e: libghostty_vt::error::Error) -> Self {
        Error(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
