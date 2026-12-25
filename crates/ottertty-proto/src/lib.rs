//! The ottertty wire protocol: frames and API types. Knows nothing about sockets or terminals.
pub mod api;
pub mod frame;

/// Bumped when old and new sides can no longer talk to each other.
pub const PROTOCOL_VERSION: u32 = 1;
