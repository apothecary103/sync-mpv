//! The messages that clients and the server exchange.
//!
//! Each message is one JSON object in one WebSocket text frame. The `type` field
//! names the variant. Positions are in seconds as `f64`. Times are in
//! milliseconds since the Unix epoch on the clock of the side that made them.
//!
//! A client opens a connection and sends [`ClientMessage::Hello`] first. The
//! server answers with [`ServerMessage::Welcome`] or [`ServerMessage::Refused`].
//! After that, either side can send any other message.

use serde::{Deserialize, Serialize};

/// The version of this protocol.
///
/// The server refuses a client with a different version, so that an old client
/// fails with a clear message instead of a confusing one.
pub const PROTOCOL_VERSION: u32 = 1;

/// A point in time, in milliseconds since the Unix epoch.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Millis(pub u64);

impl Millis {
    /// Returns the time in seconds that passed from `earlier` to `self`.
    ///
    /// The result is negative if `earlier` is later than `self`.
    pub fn seconds_since(self, earlier: Millis) -> f64 {
        let difference = self.0 as i128 - earlier.0 as i128;
        difference as f64 / 1000.0
    }
}

/// Identifies a member of a room for as long as the server runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MemberId(pub u64);

/// Identifies an item in the playlist of a room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemId(pub u64);

/// A message from a client to the server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Opens a session. It must be the first message.
    Hello {
        /// Must equal [`PROTOCOL_VERSION`].
        protocol: u32,
        /// The name that other members see.
        name: String,
        /// The room to enter.
        room: RoomRequest,
        /// The password of the server, if it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
    },
    /// Asks for a [`ServerMessage::Pong`], to measure the clock offset.
    Ping {
        /// The time on the client clock when it sent the ping.
        sent: Millis,
    },
    /// Changes the shared playback.
    Playback(PlaybackCommand),
    /// Changes the shared playlist.
    Playlist(PlaylistCommand),
    /// Tells the others how far this member is with loading.
    Status {
        /// The new status.
        status: MemberStatus,
        /// The file or stream that this member has open, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<LocalMedia>,
    },
    /// Tells the server that the current item ended for this member.
    Ended {
        /// The item that ended. The server ignores it if it is no longer current.
        item: ItemId,
    },
    /// Sends a chat message to the room.
    Chat {
        /// The text, at most [`limits::CHAT_LENGTH`](crate::limits::CHAT_LENGTH) characters.
        text: String,
    },
}

/// The room that a client wants to enter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoomRequest {
    /// Creates a new room with a code that the server chooses.
    Create,
    /// Enters the room with this code.
    Join {
        /// The code from the invite.
        code: String,
    },
}

/// A change to the shared playback.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlaybackCommand {
    /// Starts playback at `position`.
    Play {
        /// Where the sender is now.
        position: f64,
        /// Whether to wait for members who are still loading.
        #[serde(default)]
        start: Start,
    },
    /// Pauses playback at `position`.
    Pause {
        /// Where the sender paused.
        position: f64,
    },
    /// Jumps to `position` and keeps playing or staying paused.
    Seek {
        /// The new position.
        position: f64,
    },
}

/// When a [`PlaybackCommand::Play`] starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    /// Waits until no member is loading or buffering.
    #[default]
    WhenReady,
    /// Starts now, even if some members are not ready.
    Now,
}

/// A change to the shared playlist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlaylistCommand {
    /// Adds an item at the end. If nothing is playing, it becomes current.
    Add {
        /// Where every member finds the media.
        source: Source,
        /// The title to show.
        title: String,
        /// The length in seconds, if the sender knows it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration: Option<f64>,
    },
    /// Removes an item.
    Remove {
        /// The item to remove.
        item: ItemId,
    },
    /// Moves an item to another place in the list.
    Move {
        /// The item to move.
        item: ItemId,
        /// Its new index, counted after it was taken out.
        index: usize,
    },
    /// Makes an item current and pauses at its start.
    Select {
        /// The item to play.
        item: ItemId,
    },
}

/// Where the members of a room find an item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// A URL that mpv opens directly, or through yt-dlp.
    Url {
        /// An `http` or `https` URL.
        url: String,
    },
    /// A file that each member has on their own computer.
    File {
        /// The file name without folders, used to find the file on other computers.
        name: String,
        /// The size in bytes, used to warn about a different file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u64>,
    },
}

/// How far a member is with loading the current item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberStatus {
    /// The member has no media open. Playback does not wait for them.
    #[default]
    Idle,
    /// The member is opening the current item.
    Loading,
    /// The member can play the current item now.
    Ready,
    /// The member stopped to fill the cache.
    Buffering,
}

impl MemberStatus {
    /// Returns whether playback waits for a member with this status.
    pub fn blocks_playback(self) -> bool {
        matches!(self, MemberStatus::Loading | MemberStatus::Buffering)
    }
}

/// What a member has open, so that others can see a different file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalMedia {
    /// The file name or the title of the stream.
    pub name: String,
    /// The length in seconds, if mpv knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
}

/// A message from the server to a client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Accepts a [`ClientMessage::Hello`].
    Welcome {
        /// The id of the receiver in this room.
        you: MemberId,
        /// Everything the receiver needs to show the room.
        room: RoomSnapshot,
        /// The server clock when it sent this message.
        server_time: Millis,
    },
    /// Refuses a [`ClientMessage::Hello`]. The server closes the connection after it.
    Refused {
        /// Why the server refused.
        reason: Refusal,
    },
    /// Answers a [`ClientMessage::Ping`].
    Pong {
        /// The time from the ping, on the client clock.
        sent: Millis,
        /// The server clock when it answered.
        server_time: Millis,
    },
    /// The shared playback changed.
    Playback(Playback),
    /// The playlist changed.
    Playlist(Playlist),
    /// A member entered the room.
    Joined(Member),
    /// A member left the room.
    Left {
        /// The member who left.
        member: MemberId,
    },
    /// The status or media of a member changed.
    MemberChanged(Member),
    /// A member sent a chat message.
    Chat(ChatMessage),
    /// The server could not apply a message. The connection stays open.
    Error {
        /// What went wrong, in words for the user.
        message: String,
    },
}

/// Why the server refused a client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refusal {
    /// The client speaks another protocol version.
    Version {
        /// The version that the server speaks.
        server: u32,
    },
    /// The password is missing or wrong.
    Password,
    /// No room has this code.
    NoRoom,
    /// The room or the server has no space for more members.
    Full,
    /// The name is empty or too long.
    Name,
    /// This address tried too many wrong codes. It can try again later.
    TooManyAttempts,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Version { server } => write!(
                formatter,
                "The server speaks version {server} of the protocol and this app speaks version {PROTOCOL_VERSION}. Update the older one."
            ),
            Refusal::Password => write!(formatter, "The server password is missing or wrong."),
            Refusal::NoRoom => write!(
                formatter,
                "No room has this code. Check the code, or ask for a new invite."
            ),
            Refusal::Full => write!(formatter, "The room is full."),
            Refusal::Name => write!(formatter, "Choose a name with 1 to 32 characters."),
            Refusal::TooManyAttempts => write!(
                formatter,
                "Too many wrong codes. Wait a few minutes and try again."
            ),
        }
    }
}

/// Everything a new member needs to show a room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomSnapshot {
    /// The code to share.
    pub code: String,
    /// Everyone in the room, including the receiver.
    pub members: Vec<Member>,
    /// The shared playlist.
    pub playlist: Playlist,
    /// The shared playback.
    pub playback: Playback,
    /// Recent chat messages, oldest first.
    pub chat: Vec<ChatMessage>,
}

/// A member of a room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member {
    /// The id of the member.
    pub id: MemberId,
    /// The name the member chose.
    pub name: String,
    /// How far the member is with loading.
    pub status: MemberStatus,
    /// What the member has open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<LocalMedia>,
}

/// The shared playlist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    /// The items in order.
    pub items: Vec<Item>,
    /// The item that plays now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<ItemId>,
}

impl Playlist {
    /// Returns the current item.
    pub fn current_item(&self) -> Option<&Item> {
        let current = self.current?;
        self.items.iter().find(|item| item.id == current)
    }
}

/// An entry in the playlist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The id of the item.
    pub id: ItemId,
    /// Where members find the media.
    pub source: Source,
    /// The title to show.
    pub title: String,
    /// The length in seconds, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
}

/// The shared playback of a room.
///
/// While the state is [`PlaybackState::Playing`], the expected position at server
/// time `t` is `position + (t - at)` in seconds. In any other state, it is
/// `position`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playback {
    /// Whether the room plays.
    pub state: PlaybackState,
    /// The position at time `at`, in seconds.
    pub position: f64,
    /// The server time at which `position` was true.
    pub at: Millis,
    /// Counts the changes, so that a client can ignore an older one.
    pub revision: u64,
    /// What caused the latest change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
}

impl Playback {
    /// Returns where playback is expected to be at server time `now`.
    pub fn position_at(&self, now: Millis) -> f64 {
        match self.state {
            PlaybackState::Playing => {
                let elapsed = now.seconds_since(self.at).max(0.0);
                self.position + elapsed
            }
            PlaybackState::Paused | PlaybackState::Waiting => self.position,
        }
    }
}

/// Whether a room plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    /// Someone paused.
    #[default]
    Paused,
    /// Someone pressed play, and the room waits for members who are loading.
    Waiting,
    /// Everyone plays.
    Playing,
}

/// What caused a change of the shared playback, so that clients can say so.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Cause {
    /// A member pressed play.
    Played {
        /// The member.
        by: MemberId,
    },
    /// A member paused.
    Paused {
        /// The member.
        by: MemberId,
    },
    /// A member jumped to another position.
    Seeked {
        /// The member.
        by: MemberId,
        /// The position before the jump.
        from: f64,
    },
    /// A member started to buffer, so the room waits.
    Buffering {
        /// The member.
        by: MemberId,
    },
    /// The last member who was loading is ready.
    Ready,
    /// Another item became current.
    Item,
}

/// A chat message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// The sender.
    pub from: MemberId,
    /// The name of the sender when they sent it.
    pub name: String,
    /// The text.
    pub text: String,
    /// The server time when the server received it.
    pub time: Millis,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_has_a_readable_shape() -> Result<(), serde_json::Error> {
        let hello = ClientMessage::Hello {
            protocol: PROTOCOL_VERSION,
            name: "Ada".to_owned(),
            room: RoomRequest::Join {
                code: "KX4M-9TQP".to_owned(),
            },
            password: None,
        };

        let json = serde_json::to_string(&hello)?;

        assert_eq!(
            json,
            r#"{"type":"hello","protocol":1,"name":"Ada","room":{"kind":"join","code":"KX4M-9TQP"}}"#
        );
        assert_eq!(serde_json::from_str::<ClientMessage>(&json)?, hello);
        Ok(())
    }

    #[test]
    fn play_waits_for_others_when_start_is_left_out() -> Result<(), serde_json::Error> {
        let json = r#"{"type":"playback","action":"play","position":12.5}"#;

        let message: ClientMessage = serde_json::from_str(json)?;

        assert_eq!(
            message,
            ClientMessage::Playback(PlaybackCommand::Play {
                position: 12.5,
                start: Start::WhenReady,
            })
        );
        Ok(())
    }

    #[test]
    fn playing_position_moves_with_time() {
        let playback = Playback {
            state: PlaybackState::Playing,
            position: 10.0,
            at: Millis(1_000),
            revision: 1,
            cause: None,
        };

        assert_eq!(playback.position_at(Millis(3_500)), 12.5);
        assert_eq!(playback.position_at(Millis(500)), 10.0);
    }

    #[test]
    fn paused_position_stays() {
        let playback = Playback {
            state: PlaybackState::Paused,
            position: 10.0,
            at: Millis(1_000),
            revision: 1,
            cause: None,
        };

        assert_eq!(playback.position_at(Millis(60_000)), 10.0);
    }
}
