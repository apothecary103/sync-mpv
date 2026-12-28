//! The state of one room on the server.
//!
//! [`Room`] holds no sockets and reads no clock. The server passes in each message
//! with the current time, and sends the returned [`Outgoing`] messages. This keeps
//! every rule of the room testable without a network or real time.

use std::collections::VecDeque;

use crate::code::RoomCode;
use crate::limits;
use crate::protocol::{
    Cause, ChatMessage, ClientMessage, Item, ItemId, LocalMedia, Member, MemberId, MemberStatus,
    Millis, Playback, PlaybackCommand, PlaybackState, Playlist, PlaylistCommand, Refusal,
    RoomSnapshot, ServerMessage, Source, Start,
};
use crate::validate;

/// Who receives an [`Outgoing`] message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recipients {
    /// Every member of the room.
    Everyone,
    /// One member.
    Only(MemberId),
    /// Every member except one.
    AllExcept(MemberId),
}

impl Recipients {
    /// Returns whether `member` receives the message.
    pub fn includes(self, member: MemberId) -> bool {
        match self {
            Recipients::Everyone => true,
            Recipients::Only(only) => member == only,
            Recipients::AllExcept(except) => member != except,
        }
    }
}

/// A message that the server sends to some members of a room.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    /// Who receives it.
    pub to: Recipients,
    /// What they receive.
    pub message: ServerMessage,
}

#[derive(Clone, Debug)]
struct Entry {
    member: Member,
    /// Whether the member was ready since the current item started. A member who
    /// joins in the middle buffers while they catch up, and the others should not
    /// wait for that.
    caught_up: bool,
}

/// One room: its members, playlist, playback and chat.
#[derive(Clone, Debug)]
pub struct Room {
    code: RoomCode,
    entries: Vec<Entry>,
    playlist: Playlist,
    next_item: u64,
    playback: Playback,
    chat: VecDeque<ChatMessage>,
}

impl Room {
    /// Creates an empty room.
    pub fn new(code: RoomCode, now: Millis) -> Room {
        Room {
            code,
            entries: Vec::new(),
            playlist: Playlist::default(),
            next_item: 1,
            playback: Playback {
                state: PlaybackState::Paused,
                position: 0.0,
                at: now,
                revision: 0,
                cause: None,
            },
            chat: VecDeque::new(),
        }
    }

    /// Returns the code of the room.
    pub fn code(&self) -> RoomCode {
        self.code
    }

    /// Returns whether nobody is in the room.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of members.
    pub fn member_count(&self) -> usize {
        self.entries.len()
    }

    /// Returns the shared playback.
    pub fn playback(&self) -> &Playback {
        &self.playback
    }

    /// Adds a member and returns the welcome for them and the news for the others.
    ///
    /// If another member has the same name, a number is added to the new name.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::Name`] if the name is empty or too long, and
    /// [`Refusal::Full`] if the room has [`limits::ROOM_MEMBERS`] members.
    pub fn join(
        &mut self,
        id: MemberId,
        name: &str,
        now: Millis,
    ) -> Result<Vec<Outgoing>, Refusal> {
        let name = validate::name(name).ok_or(Refusal::Name)?;
        if self.entries.len() >= limits::ROOM_MEMBERS {
            return Err(Refusal::Full);
        }
        let member = Member {
            id,
            name: self.unique_name(name),
            status: MemberStatus::Idle,
            media: None,
        };
        self.entries.push(Entry {
            member: member.clone(),
            caught_up: false,
        });

        let welcome = ServerMessage::Welcome {
            you: id,
            room: self.snapshot(),
            server_time: now,
        };
        Ok(vec![
            Outgoing {
                to: Recipients::Only(id),
                message: welcome,
            },
            Outgoing {
                to: Recipients::AllExcept(id),
                message: ServerMessage::Joined(member),
            },
        ])
    }

    /// Removes a member and returns the news for the others.
    ///
    /// If the room waited only for this member, it starts playing.
    pub fn leave(&mut self, id: MemberId, now: Millis) -> Vec<Outgoing> {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.member.id != id);
        if self.entries.len() == before {
            return Vec::new();
        }
        let mut outgoing = vec![Outgoing {
            to: Recipients::Everyone,
            message: ServerMessage::Left { member: id },
        }];
        self.start_if_ready(now, &mut outgoing);
        outgoing
    }

    /// Applies a message from a member and returns what to send.
    ///
    /// [`ClientMessage::Hello`] and [`ClientMessage::Ping`] belong to the
    /// connection, not the room. The server answers them before it calls this.
    pub fn handle(&mut self, from: MemberId, message: ClientMessage, now: Millis) -> Vec<Outgoing> {
        if !self.entries.iter().any(|entry| entry.member.id == from) {
            return Vec::new();
        }
        let result = match message {
            ClientMessage::Hello { .. } => Err("You are already in a room."),
            ClientMessage::Ping { .. } => Ok(Vec::new()),
            ClientMessage::Playback(command) => self.playback_command(from, command, now),
            ClientMessage::Playlist(command) => self.playlist_command(command, now),
            ClientMessage::Status { status, media } => Ok(self.status(from, status, media, now)),
            ClientMessage::Ended { item } => Ok(self.ended(item, now)),
            ClientMessage::Chat { text } => self.chat(from, &text, now),
        };
        match result {
            Ok(outgoing) => outgoing,
            Err(message) => vec![Outgoing {
                to: Recipients::Only(from),
                message: ServerMessage::Error {
                    message: message.to_owned(),
                },
            }],
        }
    }

    fn snapshot(&self) -> RoomSnapshot {
        RoomSnapshot {
            code: self.code.to_string(),
            members: self
                .entries
                .iter()
                .map(|entry| entry.member.clone())
                .collect(),
            playlist: self.playlist.clone(),
            playback: self.playback.clone(),
            chat: self.chat.iter().cloned().collect(),
        }
    }

    fn unique_name(&self, name: &str) -> String {
        let taken = |candidate: &str| {
            self.entries
                .iter()
                .any(|entry| entry.member.name == candidate)
        };
        if !taken(name) {
            return name.to_owned();
        }
        let mut number = 2;
        loop {
            let candidate = format!("{name} {number}");
            if !taken(&candidate) {
                return candidate;
            }
            number += 1;
        }
    }

    fn playback_command(
        &mut self,
        from: MemberId,
        command: PlaybackCommand,
        now: Millis,
    ) -> Result<Vec<Outgoing>, &'static str> {
        let Some(item) = self.playlist.current_item() else {
            return Err("Add something to the playlist first.");
        };
        let duration = item.duration;
        let mut outgoing = Vec::new();
        match command {
            PlaybackCommand::Play { position, start } => {
                let position =
                    validate::position(position, duration).ok_or("That position is not valid.")?;
                let state = if start == Start::Now || !self.anyone_blocks() {
                    PlaybackState::Playing
                } else {
                    PlaybackState::Waiting
                };
                self.set_playback(
                    state,
                    position,
                    now,
                    Cause::Played { by: from },
                    &mut outgoing,
                );
            }
            PlaybackCommand::Pause { position } => {
                let position =
                    validate::position(position, duration).ok_or("That position is not valid.")?;
                self.set_playback(
                    PlaybackState::Paused,
                    position,
                    now,
                    Cause::Paused { by: from },
                    &mut outgoing,
                );
            }
            PlaybackCommand::Seek { position } => {
                let position =
                    validate::position(position, duration).ok_or("That position is not valid.")?;
                let from_position = self.playback.position_at(now);
                let cause = Cause::Seeked {
                    by: from,
                    from: from_position,
                };
                self.set_playback(self.playback.state, position, now, cause, &mut outgoing);
            }
        }
        Ok(outgoing)
    }

    fn playlist_command(
        &mut self,
        command: PlaylistCommand,
        now: Millis,
    ) -> Result<Vec<Outgoing>, &'static str> {
        let mut outgoing = Vec::new();
        match command {
            PlaylistCommand::Add {
                source,
                title,
                duration,
            } => {
                if self.playlist.items.len() >= limits::PLAYLIST_ITEMS {
                    return Err("The playlist is full.");
                }
                let source = validate::source(source)
                    .ok_or("Only http and https links and plain file names can be added.")?;
                let title = validate::title(&title, &source);
                let duration = duration.and_then(validate::duration);
                let id = ItemId(self.next_item);
                self.next_item += 1;
                self.playlist.items.push(Item {
                    id,
                    source,
                    title,
                    duration,
                });
                if self.playlist.current.is_none() {
                    self.select(Some(id), now, &mut outgoing);
                }
            }
            PlaylistCommand::Remove { item } => {
                let index = self
                    .index_of(item)
                    .ok_or("That item is no longer in the playlist.")?;
                if self.playlist.current == Some(item) {
                    let next = self.playlist.items.get(index + 1).map(|next| next.id);
                    self.playlist.items.remove(index);
                    self.select(next, now, &mut outgoing);
                } else {
                    self.playlist.items.remove(index);
                }
            }
            PlaylistCommand::Move { item, index } => {
                let from = self
                    .index_of(item)
                    .ok_or("That item is no longer in the playlist.")?;
                let moved = self.playlist.items.remove(from);
                let index = index.min(self.playlist.items.len());
                self.playlist.items.insert(index, moved);
            }
            PlaylistCommand::Select { item } => {
                if self.index_of(item).is_none() {
                    return Err("That item is no longer in the playlist.");
                }
                self.select(Some(item), now, &mut outgoing);
            }
        }
        outgoing.insert(
            0,
            Outgoing {
                to: Recipients::Everyone,
                message: ServerMessage::Playlist(self.playlist.clone()),
            },
        );
        Ok(outgoing)
    }

    fn status(
        &mut self,
        from: MemberId,
        status: MemberStatus,
        media: Option<LocalMedia>,
        now: Millis,
    ) -> Vec<Outgoing> {
        let media = media.and_then(validate::local_media);
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.member.id == from)
        else {
            return Vec::new();
        };
        let was_caught_up = entry.caught_up;
        match status {
            MemberStatus::Ready => entry.caught_up = true,
            MemberStatus::Idle | MemberStatus::Loading => entry.caught_up = false,
            MemberStatus::Buffering => {}
        }
        entry.member.status = status;
        entry.member.media = media;
        let mut outgoing = vec![Outgoing {
            to: Recipients::Everyone,
            message: ServerMessage::MemberChanged(entry.member.clone()),
        }];

        let starts_buffering = status == MemberStatus::Buffering && was_caught_up;
        if starts_buffering && self.playback.state == PlaybackState::Playing {
            let position = self.playback.position_at(now);
            self.set_playback(
                PlaybackState::Waiting,
                position,
                now,
                Cause::Buffering { by: from },
                &mut outgoing,
            );
        } else {
            self.start_if_ready(now, &mut outgoing);
        }
        outgoing
    }

    fn ended(&mut self, item: ItemId, now: Millis) -> Vec<Outgoing> {
        if self.playlist.current != Some(item) {
            return Vec::new();
        }
        let mut outgoing = Vec::new();
        let next = self
            .index_of(item)
            .and_then(|index| self.playlist.items.get(index + 1))
            .map(|next| next.id);
        match next {
            Some(next) => {
                self.select(Some(next), now, &mut outgoing);
                self.set_playback(PlaybackState::Waiting, 0.0, now, Cause::Item, &mut outgoing);
                self.start_if_ready(now, &mut outgoing);
                outgoing.insert(
                    0,
                    Outgoing {
                        to: Recipients::Everyone,
                        message: ServerMessage::Playlist(self.playlist.clone()),
                    },
                );
            }
            None => {
                let position = self.playback.position_at(now);
                let end = self.playlist.current_item().and_then(|item| item.duration);
                let position = end.unwrap_or(position);
                self.set_playback(
                    PlaybackState::Paused,
                    position,
                    now,
                    Cause::Item,
                    &mut outgoing,
                );
            }
        }
        outgoing
    }

    fn chat(
        &mut self,
        from: MemberId,
        text: &str,
        now: Millis,
    ) -> Result<Vec<Outgoing>, &'static str> {
        let text = validate::chat(text).ok_or("Messages can have up to 500 characters.")?;
        let Some(entry) = self.entries.iter().find(|entry| entry.member.id == from) else {
            return Ok(Vec::new());
        };
        let message = ChatMessage {
            from,
            name: entry.member.name.clone(),
            text: text.to_owned(),
            time: now,
        };
        if self.chat.len() == limits::CHAT_HISTORY {
            self.chat.pop_front();
        }
        self.chat.push_back(message.clone());
        Ok(vec![Outgoing {
            to: Recipients::Everyone,
            message: ServerMessage::Chat(message),
        }])
    }

    /// Makes `item` current, pauses at its start and marks everyone with media
    /// as loading, because their players now open the new item.
    fn select(&mut self, item: Option<ItemId>, now: Millis, outgoing: &mut Vec<Outgoing>) {
        self.playlist.current = item;
        for entry in &mut self.entries {
            entry.caught_up = false;
            if entry.member.status != MemberStatus::Idle {
                entry.member.status = MemberStatus::Loading;
                outgoing.push(Outgoing {
                    to: Recipients::Everyone,
                    message: ServerMessage::MemberChanged(entry.member.clone()),
                });
            }
        }
        self.set_playback(PlaybackState::Paused, 0.0, now, Cause::Item, outgoing);
    }

    fn start_if_ready(&mut self, now: Millis, outgoing: &mut Vec<Outgoing>) {
        if self.playback.state == PlaybackState::Waiting && !self.anyone_blocks() {
            let position = self.playback.position;
            self.set_playback(
                PlaybackState::Playing,
                position,
                now,
                Cause::Ready,
                outgoing,
            );
        }
    }

    fn anyone_blocks(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.member.status.blocks_playback())
    }

    fn index_of(&self, item: ItemId) -> Option<usize> {
        self.playlist
            .items
            .iter()
            .position(|entry| entry.id == item)
    }

    fn set_playback(
        &mut self,
        state: PlaybackState,
        position: f64,
        now: Millis,
        cause: Cause,
        outgoing: &mut Vec<Outgoing>,
    ) {
        self.playback = Playback {
            state,
            position,
            at: now,
            revision: self.playback.revision + 1,
            cause: Some(cause),
        };
        outgoing.retain(|message| !matches!(message.message, ServerMessage::Playback(_)));
        outgoing.push(Outgoing {
            to: Recipients::Everyone,
            message: ServerMessage::Playback(self.playback.clone()),
        });
    }
}

/// Returns whether a source names something that is safe to open.
///
/// Both the server and the client check this. The client must check it too,
/// because a modified server could send anything.
pub fn is_safe_source(source: &Source) -> bool {
    validate::source(source.clone()).is_some()
}

#[cfg(test)]
mod tests;
