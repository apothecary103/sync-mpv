//! The client side of a room.
//!
//! [`Session`] reads messages from the server and events from the player, and
//! returns what to send to each. Like [`Room`](crate::room::Room), it does no
//! input or output and reads no clock, so the client can be tested without mpv.
//!
//! # Telling own changes from the user's
//!
//! mpv does not say who paused or seeked. The session remembers each change it
//! asked for. When the player reports a change that matches one of them, the
//! session takes it as an echo and sends nothing. Any other change came from the
//! user, and the session tells the server.

use crate::clock::Clock;
use crate::follow::{self, Correction, Follower};
use crate::protocol::{
    Cause, ChatMessage, ClientMessage, Item, ItemId, LocalMedia, Member, MemberId, MemberStatus,
    Millis, Playback, PlaybackCommand, PlaybackState, Playlist, PlaylistCommand, RoomSnapshot,
    ServerMessage, Source, Start,
};
use crate::room::is_safe_source;

/// How far, in seconds, a paused player may be from the shared position before it
/// seeks.
const PAUSED_TOLERANCE: f64 = 0.15;

/// How close, in seconds, a reported seek must be to one the session asked for to
/// count as its echo.
const SEEK_ECHO_TOLERANCE: f64 = 0.5;

/// How long, in milliseconds, the session waits for the echo of a seek.
const SEEK_ECHO_TIMEOUT: u64 = 5_000;

/// The most chat messages that the session keeps.
const CHAT_KEPT: usize = 200;

/// Something the player did.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerEvent {
    /// The item from the last [`PlayerAction::Open`] is loaded and paused.
    Loaded {
        /// The file name or stream title.
        name: String,
        /// The length in seconds, if known.
        duration: Option<f64>,
    },
    /// The client could not find the file for the last [`PlayerAction::Open`].
    Missing,
    /// The player paused or continued.
    Pause {
        /// Whether it is paused now.
        paused: bool,
        /// Its position in seconds.
        position: f64,
    },
    /// The player finished a seek.
    Seeked {
        /// The position in seconds after the seek.
        position: f64,
    },
    /// The player reports its position, about once a second while it plays.
    Position {
        /// The position in seconds.
        position: f64,
    },
    /// The player started or stopped waiting for its cache.
    Buffering {
        /// Whether it waits now.
        buffering: bool,
    },
    /// The player reached the end of the item.
    Ended,
    /// The player window was closed.
    Closed,
}

/// Something the player should do.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerAction {
    /// Opens an item, paused at its start. The client finds a local file for
    /// [`Source::File`], and answers with [`PlayerEvent::Loaded`] or
    /// [`PlayerEvent::Missing`].
    Open(Item),
    /// Pauses or continues.
    Pause(bool),
    /// Jumps to a position in seconds.
    Seek(f64),
    /// Sets the speed, where `1.0` is normal.
    Speed(f64),
    /// Closes the current item.
    Stop,
}

/// Something worth telling the user.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// A change in the room, in words.
    Event(String),
    /// A chat message.
    Chat(ChatMessage),
}

/// What to do after the session handled something.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effects {
    /// Messages for the server.
    pub server: Vec<ClientMessage>,
    /// Commands for the player.
    pub player: Vec<PlayerAction>,
    /// Things to show the user.
    pub notices: Vec<Notice>,
}

#[derive(Clone, Debug)]
struct PendingSeek {
    target: f64,
    sent: Millis,
}

#[derive(Clone, Debug, Default)]
struct PlayerState {
    opening: Option<ItemId>,
    loaded: Option<ItemId>,
    media: Option<LocalMedia>,
    missing: bool,
    paused: bool,
    position: f64,
    position_time: Millis,
    ended: bool,
    buffering: bool,
    expected_pause: Option<bool>,
    pending_seeks: Vec<PendingSeek>,
}

/// The state of a room as one client sees it.
#[derive(Clone, Debug)]
pub struct Session {
    you: MemberId,
    code: String,
    members: Vec<Member>,
    playlist: Playlist,
    playback: Playback,
    chat: Vec<ChatMessage>,
    clock: Clock,
    follower: Follower,
    player: PlayerState,
    status: MemberStatus,
}

impl Session {
    /// Starts a session from the welcome of the server.
    ///
    /// The returned effects open the current item, if the room has one.
    pub fn new(
        you: MemberId,
        room: RoomSnapshot,
        server_time: Millis,
        now: Millis,
    ) -> (Session, Effects) {
        let mut clock = Clock::new();
        clock.set_rough(server_time, now);
        let mut session = Session {
            you,
            code: room.code,
            members: room.members,
            playlist: room.playlist,
            playback: room.playback,
            chat: room.chat,
            clock,
            follower: Follower::new(),
            player: PlayerState::default(),
            status: MemberStatus::Idle,
        };
        let mut effects = Effects::default();
        session.open_current(&mut effects);
        (session, effects)
    }

    /// Returns the id of this member.
    pub fn you(&self) -> MemberId {
        self.you
    }

    /// Returns the code of the room.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Returns the members, including this one.
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// Returns the shared playlist.
    pub fn playlist(&self) -> &Playlist {
        &self.playlist
    }

    /// Returns the shared playback.
    pub fn playback(&self) -> &Playback {
        &self.playback
    }

    /// Returns recent chat messages, oldest first.
    pub fn chat(&self) -> &[ChatMessage] {
        &self.chat
    }

    /// Returns the clock estimate.
    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Returns the shared position at local time `now`.
    pub fn position(&self, now: Millis) -> f64 {
        self.playback.position_at(self.clock.to_server(now))
    }

    /// Returns the item that the client could not find a file for, if any.
    ///
    /// The user can then choose the file by hand.
    pub fn missing_item(&self) -> Option<&Item> {
        if !self.player.missing {
            return None;
        }
        self.playlist.current_item()
    }

    /// Returns whether the client should report the player position about once a
    /// second with [`PlayerEvent::Position`].
    ///
    /// This is true only while the room and the player play, so the client does
    /// nothing while paused.
    pub fn wants_positions(&self) -> bool {
        let loaded = self.player.loaded.is_some() && self.player.loaded == self.playlist.current;
        loaded && !self.player.paused && self.playback.state == PlaybackState::Playing
    }

    /// Returns a ping to send now.
    pub fn ping(&self, now: Millis) -> ClientMessage {
        ClientMessage::Ping { sent: now }
    }

    /// Returns the command for the play or pause button of the app.
    pub fn toggle_pause(&self, now: Millis) -> ClientMessage {
        let position = self.position(now);
        let command = match self.playback.state {
            PlaybackState::Playing | PlaybackState::Waiting => PlaybackCommand::Pause { position },
            PlaybackState::Paused => PlaybackCommand::Play {
                position,
                start: Start::WhenReady,
            },
        };
        ClientMessage::Playback(command)
    }

    /// Returns the command that starts playback without waiting for others.
    pub fn start_now(&self, now: Millis) -> ClientMessage {
        ClientMessage::Playback(PlaybackCommand::Play {
            position: self.position(now),
            start: Start::Now,
        })
    }

    /// Returns the names of the members that the room waits for.
    pub fn waiting_for(&self) -> Vec<&str> {
        let mut names = Vec::new();
        for member in &self.members {
            if member.status.blocks_playback() {
                names.push(member.name.as_str());
            }
        }
        names
    }

    /// Handles a message from the server.
    pub fn on_server(&mut self, message: ServerMessage, now: Millis) -> Effects {
        let mut effects = Effects::default();
        match message {
            ServerMessage::Welcome { .. } | ServerMessage::Refused { .. } => {}
            ServerMessage::Pong { sent, server_time } => self.clock.add(sent, server_time, now),
            ServerMessage::Playback(playback) => {
                if playback.revision <= self.playback.revision {
                    return effects;
                }
                if let Some(text) = self.describe(&playback) {
                    effects.notices.push(Notice::Event(text));
                }
                self.playback = playback;
                self.apply_playback(now, &mut effects);
            }
            ServerMessage::Playlist(playlist) => {
                let changed = playlist.current != self.playlist.current;
                self.playlist = playlist;
                if changed {
                    self.player.missing = false;
                    if let Some(item) = self.playlist.current_item() {
                        effects
                            .notices
                            .push(Notice::Event(format!("Now playing {}", item.title)));
                    }
                    self.open_current(&mut effects);
                }
            }
            ServerMessage::Joined(member) => {
                effects
                    .notices
                    .push(Notice::Event(format!("{} joined", member.name)));
                self.members.push(member);
            }
            ServerMessage::Left { member } => {
                if let Some(index) = self.members.iter().position(|entry| entry.id == member) {
                    let left = self.members.remove(index);
                    effects
                        .notices
                        .push(Notice::Event(format!("{} left", left.name)));
                }
            }
            ServerMessage::MemberChanged(member) => {
                if let Some(entry) = self.members.iter_mut().find(|entry| entry.id == member.id) {
                    *entry = member;
                }
            }
            ServerMessage::Chat(message) => {
                if self.chat.len() == CHAT_KEPT {
                    self.chat.remove(0);
                }
                self.chat.push(message.clone());
                effects.notices.push(Notice::Chat(message));
            }
            ServerMessage::Error { message } => effects.notices.push(Notice::Event(message)),
        }
        effects
    }

    /// Handles an event from the player.
    pub fn on_player(&mut self, event: PlayerEvent, now: Millis) -> Effects {
        let mut effects = Effects::default();
        match event {
            PlayerEvent::Loaded { name, duration } => {
                self.player.loaded = self.player.opening.take();
                self.player.missing = false;
                self.player.paused = true;
                self.player.ended = false;
                self.player.buffering = false;
                self.player.expected_pause = None;
                self.player.pending_seeks.clear();
                self.set_position(0.0, now);
                self.player.media = Some(LocalMedia { name, duration });
                if self.follower.reset() == Correction::Speed(1.0) {
                    effects.player.push(PlayerAction::Speed(1.0));
                }
                self.send_status(MemberStatus::Ready, &mut effects);
                self.apply_playback(now, &mut effects);
            }
            PlayerEvent::Missing => {
                self.player.opening = None;
                self.player.missing = true;
                self.send_status(MemberStatus::Idle, &mut effects);
                if let Some(item) = self.playlist.current_item() {
                    let text = format!("Choose your copy of {} to watch along", item.title);
                    effects.notices.push(Notice::Event(text));
                }
            }
            PlayerEvent::Pause { paused, position } => {
                self.player_paused(paused, position, now, &mut effects)
            }
            PlayerEvent::Seeked { position } => self.player_seeked(position, now, &mut effects),
            PlayerEvent::Position { position } => {
                self.set_position(position, now);
                self.follow(now, &mut effects);
            }
            PlayerEvent::Buffering { buffering } => {
                self.player.buffering = buffering;
                if self.is_current_loaded() {
                    let status = if buffering {
                        MemberStatus::Buffering
                    } else {
                        MemberStatus::Ready
                    };
                    self.send_status(status, &mut effects);
                }
            }
            PlayerEvent::Ended => {
                if let (true, Some(item)) = (self.is_current_loaded(), self.player.loaded) {
                    self.player.ended = true;
                    effects.server.push(ClientMessage::Ended { item });
                }
            }
            PlayerEvent::Closed => {
                self.player = PlayerState::default();
                self.player.missing = self.playlist.current.is_some();
                self.send_status(MemberStatus::Idle, &mut effects);
            }
        }
        effects
    }

    /// Returns a message that adds a URL or a local file to the playlist.
    ///
    /// Returns `None` for a source that other members' players must not open.
    pub fn add(
        &self,
        source: Source,
        title: String,
        duration: Option<f64>,
    ) -> Option<ClientMessage> {
        if !is_safe_source(&source) {
            return None;
        }
        Some(ClientMessage::Playlist(PlaylistCommand::Add {
            source,
            title,
            duration,
        }))
    }

    fn is_current_loaded(&self) -> bool {
        self.player.loaded.is_some() && self.player.loaded == self.playlist.current
    }

    fn open_current(&mut self, effects: &mut Effects) {
        self.player.loaded = None;
        self.player.media = None;
        let Some(item) = self.playlist.current_item() else {
            self.player.opening = None;
            effects.player.push(PlayerAction::Stop);
            self.send_status(MemberStatus::Idle, effects);
            return;
        };
        if !is_safe_source(&item.source) {
            self.player.opening = None;
            self.player.missing = true;
            effects.player.push(PlayerAction::Stop);
            self.send_status(MemberStatus::Idle, effects);
            return;
        }
        let item = item.clone();
        self.player.opening = Some(item.id);
        effects.player.push(PlayerAction::Open(item));
        self.send_status(MemberStatus::Loading, effects);
    }

    fn send_status(&mut self, status: MemberStatus, effects: &mut Effects) {
        let media = match status {
            MemberStatus::Idle | MemberStatus::Loading => None,
            MemberStatus::Ready | MemberStatus::Buffering => self.player.media.clone(),
        };
        if status == self.status && status != MemberStatus::Ready {
            return;
        }
        self.status = status;
        effects.server.push(ClientMessage::Status { status, media });
    }

    fn set_position(&mut self, position: f64, now: Millis) {
        self.player.position = position;
        self.player.position_time = now;
    }

    fn player_position(&self, now: Millis) -> f64 {
        if self.player.paused || self.player.buffering {
            return self.player.position;
        }
        let elapsed = now.seconds_since(self.player.position_time).max(0.0);
        self.player.position + elapsed * self.follower.speed()
    }

    fn apply_playback(&mut self, now: Millis, effects: &mut Effects) {
        if !self.is_current_loaded() {
            return;
        }
        let target = self.position(now);
        let actual = self.player_position(now);
        match self.playback.state {
            PlaybackState::Playing => {
                if (actual - target).abs() >= follow::SEEK {
                    self.seek(target, now, effects);
                }
                if self.player.paused {
                    self.set_pause(false, effects);
                }
            }
            PlaybackState::Paused | PlaybackState::Waiting => {
                if !self.player.paused {
                    self.set_pause(true, effects);
                }
                if (actual - target).abs() > PAUSED_TOLERANCE {
                    self.seek(target, now, effects);
                }
                if let Correction::Speed(speed) = self.follower.reset() {
                    effects.player.push(PlayerAction::Speed(speed));
                }
            }
        }
    }

    fn set_pause(&mut self, paused: bool, effects: &mut Effects) {
        self.player.expected_pause = Some(paused);
        self.player.paused = paused;
        effects.player.push(PlayerAction::Pause(paused));
    }

    fn seek(&mut self, target: f64, now: Millis, effects: &mut Effects) {
        self.player
            .pending_seeks
            .push(PendingSeek { target, sent: now });
        self.player.ended = false;
        self.set_position(target, now);
        if let Correction::Speed(speed) = self.follower.reset() {
            effects.player.push(PlayerAction::Speed(speed));
        }
        effects.player.push(PlayerAction::Seek(target));
    }

    fn player_paused(&mut self, paused: bool, position: f64, now: Millis, effects: &mut Effects) {
        self.set_position(position, now);
        let expected = self.player.expected_pause.take();
        if expected == Some(paused) {
            return;
        }
        self.player.paused = paused;
        if !self.is_current_loaded() {
            return;
        }
        if paused && self.player.ended {
            // mpv pauses by itself at the end of a file that is kept open.
            return;
        }
        let command = if paused {
            PlaybackCommand::Pause { position }
        } else {
            PlaybackCommand::Play {
                position,
                start: Start::WhenReady,
            }
        };
        effects.server.push(ClientMessage::Playback(command));
    }

    fn player_seeked(&mut self, position: f64, now: Millis, effects: &mut Effects) {
        self.set_position(position, now);
        self.player.ended = false;
        self.player
            .pending_seeks
            .retain(|pending| now.0.saturating_sub(pending.sent.0) < SEEK_ECHO_TIMEOUT);
        let echo = self
            .player
            .pending_seeks
            .iter()
            .position(|pending| (pending.target - position).abs() <= SEEK_ECHO_TOLERANCE);
        if let Some(index) = echo {
            self.player.pending_seeks.drain(..=index);
            return;
        }
        if !self.is_current_loaded() {
            return;
        }
        effects
            .server
            .push(ClientMessage::Playback(PlaybackCommand::Seek { position }));
    }

    fn follow(&mut self, now: Millis, effects: &mut Effects) {
        let pending = !self.player.pending_seeks.is_empty() || self.player.expected_pause.is_some();
        if !self.wants_positions() || pending || self.player.buffering {
            return;
        }
        let target = self.position(now);
        match self.follower.correct(target, self.player.position) {
            Correction::None => {}
            Correction::Speed(speed) => effects.player.push(PlayerAction::Speed(speed)),
            Correction::Seek(position) => self.seek(position, now, effects),
        }
    }

    fn name_of(&self, member: MemberId) -> &str {
        match self.members.iter().find(|entry| entry.id == member) {
            Some(entry) => &entry.name,
            None => "Someone",
        }
    }

    fn describe(&self, playback: &Playback) -> Option<String> {
        let cause = playback.cause.as_ref()?;
        let text = match cause {
            Cause::Played { by } if *by != self.you => match playback.state {
                PlaybackState::Waiting => {
                    format!("{} pressed play. Waiting for everyone", self.name_of(*by))
                }
                _ => format!("{} pressed play", self.name_of(*by)),
            },
            Cause::Paused { by } if *by != self.you => {
                format!(
                    "{} paused at {}",
                    self.name_of(*by),
                    format_position(playback.position)
                )
            }
            Cause::Seeked { by, .. } if *by != self.you => {
                format!(
                    "{} jumped to {}",
                    self.name_of(*by),
                    format_position(playback.position)
                )
            }
            Cause::Buffering { by } if *by != self.you => {
                format!("Waiting for {} to buffer", self.name_of(*by))
            }
            Cause::Ready if playback.state == PlaybackState::Playing => {
                "Everyone is ready".to_owned()
            }
            _ => return None,
        };
        Some(text)
    }
}

/// Writes a position in seconds as `m:ss`, or `h:mm:ss` from one hour on.
pub fn format_position(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0).floor() as u64
    } else {
        0
    };
    let hours = total / 3600;
    let minutes = total / 60 % 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests;
