//! The protocol and the rules of sync-mpv, without input or output.
//!
//! This crate holds everything that both the server and the app must agree on:
//!
//! - [`protocol`]: the messages on the wire.
//! - [`room`]: the state of a room on the server.
//! - [`session`]: the state of a room on a client, and how it drives the player.
//! - [`clock`] and [`follow`]: how a client keeps its player in time.
//!
//! Nothing here reads a clock, opens a socket or starts a thread. Callers pass in
//! the current time and send what the functions return. `DRAFT.md` at the root of
//! the repository explains the design.

pub mod clock;
pub mod code;
pub mod follow;
pub mod limits;
pub mod protocol;
pub mod room;
pub mod session;
mod validate;
