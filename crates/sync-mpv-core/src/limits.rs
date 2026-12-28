//! Limits that the server enforces on input from clients.
//!
//! Clients are untrusted. These limits keep one client from using up the memory
//! of the server or flooding the screens of others.

/// The most bytes in one message.
pub const MESSAGE_BYTES: usize = 16 * 1024;

/// The most characters in a member name.
pub const NAME_LENGTH: usize = 32;

/// The most characters in a chat message.
pub const CHAT_LENGTH: usize = 500;

/// The most chat messages that a room keeps for members who join later.
pub const CHAT_HISTORY: usize = 100;

/// The most characters in a title, a file name or a URL.
pub const TEXT_LENGTH: usize = 2048;

/// The most items in a playlist.
pub const PLAYLIST_ITEMS: usize = 500;

/// The most members in one room.
pub const ROOM_MEMBERS: usize = 50;
