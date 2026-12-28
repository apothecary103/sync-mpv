//! All rooms of the server, and who is connected to them.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};

use axum::extract::ws::Utf8Bytes;
use sync_mpv_core::code::RoomCode;
use sync_mpv_core::protocol::{
    ClientMessage, MemberId, Millis, PROTOCOL_VERSION, Refusal, RoomRequest, ServerMessage,
};
use sync_mpv_core::room::{Outgoing, Room};
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::config::Config;

/// How many messages may wait for a slow client before it is dropped.
pub const QUEUE_LENGTH: usize = 256;

/// How many wrong room codes one address may try in [`ATTEMPT_WINDOW`].
const MAX_FAILED_JOINS: u32 = 20;

/// The time in milliseconds after which failed attempts are forgotten.
const ATTEMPT_WINDOW: u64 = 10 * 60 * 1000;

/// The queue of text frames for one connection.
pub type Sender = mpsc::Sender<Utf8Bytes>;

/// Where a connected member is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    /// The room.
    pub code: RoomCode,
    /// The member in it.
    pub member: MemberId,
}

/// What a client sent in its hello.
pub struct Hello<'a> {
    /// The protocol version of the client.
    pub protocol: u32,
    /// The name the client chose.
    pub name: &'a str,
    /// The room to enter.
    pub room: &'a RoomRequest,
    /// The password the client sent.
    pub password: Option<&'a str>,
}

struct Slot {
    room: Room,
    senders: HashMap<MemberId, Sender>,
    /// Counts how often the room became empty, so that a timer that was started
    /// for an earlier time does not remove the room.
    emptied: u64,
}

struct Attempts {
    failures: u32,
    since: Millis,
}

#[derive(Default)]
struct Inner {
    rooms: HashMap<RoomCode, Slot>,
    next_member: u64,
    attempts: HashMap<IpAddr, Attempts>,
}

/// All rooms, behind one lock.
///
/// The lock is held only while a message is applied and its answers are queued.
/// Nothing waits for the network while holding it.
pub struct Hub {
    config: Config,
    inner: Mutex<Inner>,
}

impl Hub {
    /// Creates a hub without rooms.
    pub fn new(config: Config) -> Hub {
        Hub {
            config,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Returns the settings.
    pub fn config(&self) -> &Config {
        &self.config
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while the lock was held leaves the rooms as they were after the
        // last complete message, which is still usable.
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Returns the number of rooms and of connected members.
    pub fn counts(&self) -> (usize, usize) {
        let inner = self.lock();
        let members = inner.rooms.values().map(|slot| slot.senders.len()).sum();
        (inner.rooms.len(), members)
    }

    /// Checks a hello and puts the client in a room.
    ///
    /// On success, the welcome is already in the queue of `sender`.
    ///
    /// # Errors
    ///
    /// Returns why the client may not enter.
    pub fn enter(
        &self,
        hello: Hello<'_>,
        address: IpAddr,
        sender: Sender,
        now: Millis,
    ) -> Result<Seat, Refusal> {
        if hello.protocol != PROTOCOL_VERSION {
            return Err(Refusal::Version {
                server: PROTOCOL_VERSION,
            });
        }
        let mut inner = self.lock();
        inner
            .attempts
            .retain(|_, attempts| now.0.saturating_sub(attempts.since.0) < ATTEMPT_WINDOW);
        let failures = inner
            .attempts
            .get(&address)
            .map_or(0, |attempts| attempts.failures);
        if failures >= MAX_FAILED_JOINS {
            return Err(Refusal::TooManyAttempts);
        }
        if let Some(expected) = &self.config.password {
            let given = hello.password.unwrap_or("");
            if !same_secret(given, expected) {
                record_failure(&mut inner, address, now);
                return Err(Refusal::Password);
            }
        }

        let code = match hello.room {
            RoomRequest::Create => {
                if inner.rooms.len() >= self.config.max_rooms {
                    return Err(Refusal::Full);
                }
                let code = new_code(&inner)?;
                inner.rooms.insert(
                    code,
                    Slot {
                        room: Room::new(code, now),
                        senders: HashMap::new(),
                        emptied: 0,
                    },
                );
                info!(room = %code, "created a room");
                code
            }
            RoomRequest::Join { code } => {
                let found = RoomCode::parse(code).filter(|code| inner.rooms.contains_key(code));
                match found {
                    Some(code) => code,
                    None => {
                        record_failure(&mut inner, address, now);
                        return Err(Refusal::NoRoom);
                    }
                }
            }
        };

        inner.next_member += 1;
        let member = MemberId(inner.next_member);
        let slot = inner
            .rooms
            .get_mut(&code)
            .expect("the room was found or created above while holding the lock");
        let outgoing = match slot.room.join(member, hello.name, now) {
            Ok(outgoing) => outgoing,
            Err(refusal) => {
                let is_unused = slot.room.is_empty() && slot.emptied == 0;
                if is_unused {
                    inner.rooms.remove(&code);
                }
                return Err(refusal);
            }
        };
        slot.senders.insert(member, sender);
        deliver(slot, outgoing);
        Ok(Seat { code, member })
    }

    /// Applies a message from a member.
    pub fn handle(&self, seat: Seat, message: ClientMessage, now: Millis) {
        let mut inner = self.lock();
        let Some(slot) = inner.rooms.get_mut(&seat.code) else {
            return;
        };
        let outgoing = slot.room.handle(seat.member, message, now);
        deliver(slot, outgoing);
    }

    /// Removes a member whose connection closed.
    ///
    /// If the room is empty now, returns a number to pass to
    /// [`Hub::remove_if_still_empty`] after the grace period.
    pub fn leave(&self, seat: Seat, now: Millis) -> Option<u64> {
        let mut inner = self.lock();
        let slot = inner.rooms.get_mut(&seat.code)?;
        slot.senders.remove(&seat.member);
        let outgoing = slot.room.leave(seat.member, now);
        deliver(slot, outgoing);
        if !slot.room.is_empty() {
            return None;
        }
        slot.emptied += 1;
        Some(slot.emptied)
    }

    /// Removes a room if nobody entered it since it became empty.
    pub fn remove_if_still_empty(&self, code: RoomCode, emptied: u64) {
        let mut inner = self.lock();
        let still_empty = inner
            .rooms
            .get(&code)
            .is_some_and(|slot| slot.room.is_empty() && slot.emptied == emptied);
        if still_empty {
            inner.rooms.remove(&code);
            info!(room = %code, "removed an empty room");
        }
    }
}

fn record_failure(inner: &mut Inner, address: IpAddr, now: Millis) {
    let attempts = inner.attempts.entry(address).or_insert(Attempts {
        failures: 0,
        since: now,
    });
    attempts.failures += 1;
    if attempts.failures == MAX_FAILED_JOINS {
        warn!(%address, "too many failed attempts to enter a room");
    }
}

fn new_code(inner: &Inner) -> Result<RoomCode, Refusal> {
    for _ in 0..16 {
        let mut bytes = [0; 8];
        if getrandom::fill(&mut bytes).is_err() {
            warn!("the system has no randomness to make a room code");
            return Err(Refusal::Full);
        }
        let code = RoomCode::from_random(bytes);
        if !inner.rooms.contains_key(&code) {
            return Ok(code);
        }
    }
    Err(Refusal::Full)
}

/// Compares two secrets in a time that does not depend on where they differ.
fn same_secret(given: &str, expected: &str) -> bool {
    let given = given.as_bytes();
    let expected = expected.as_bytes();
    let mut difference = given.len() ^ expected.len();
    for (index, byte) in expected.iter().enumerate() {
        let other = given.get(index).copied().unwrap_or(0);
        difference |= usize::from(byte ^ other);
    }
    difference == 0
}

/// Queues each message for its recipients.
///
/// A client whose queue is full is too slow to follow the room. Its queue is
/// dropped, which closes its connection. It can reconnect and start fresh.
fn deliver(slot: &mut Slot, outgoing: Vec<Outgoing>) {
    let mut dropped = Vec::new();
    for message in outgoing {
        let text = match serde_json::to_string(&message.message) {
            Ok(text) => Utf8Bytes::from(text),
            Err(error) => {
                warn!(%error, "could not write a message");
                continue;
            }
        };
        for (member, sender) in &slot.senders {
            if message.to.includes(*member) && sender.try_send(text.clone()).is_err() {
                dropped.push(*member);
            }
        }
    }
    for member in dropped {
        slot.senders.remove(&member);
    }
}

/// Makes a server message ready to send.
pub fn encode(message: &ServerMessage) -> Option<Utf8Bytes> {
    match serde_json::to_string(message) {
        Ok(text) => Some(Utf8Bytes::from(text)),
        Err(error) => {
            warn!(%error, "could not write a message");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_secret_compares_whole_strings() {
        assert!(same_secret("hunter2", "hunter2"));
        assert!(!same_secret("hunter", "hunter2"));
        assert!(!same_secret("hunter22", "hunter2"));
        assert!(!same_secret("", "hunter2"));
    }

    fn hello<'a>(room: &'a RoomRequest, password: Option<&'a str>) -> Hello<'a> {
        Hello {
            protocol: PROTOCOL_VERSION,
            name: "Ada",
            room,
            password,
        }
    }

    #[test]
    fn wrong_codes_are_limited_per_address() {
        let hub = Hub::new(Config::default());
        let address = IpAddr::from([192, 0, 2, 1]);
        let room = RoomRequest::Join {
            code: "2222-2222".to_owned(),
        };

        for _ in 0..MAX_FAILED_JOINS {
            let (sender, _receiver) = mpsc::channel(QUEUE_LENGTH);
            let result = hub.enter(hello(&room, None), address, sender, Millis(0));
            assert_eq!(result, Err(Refusal::NoRoom));
        }
        let (sender, _receiver) = mpsc::channel(QUEUE_LENGTH);
        let blocked = hub.enter(hello(&room, None), address, sender, Millis(1_000));
        let (sender, _receiver) = mpsc::channel(QUEUE_LENGTH);
        let later = hub.enter(
            hello(&room, None),
            address,
            sender,
            Millis(ATTEMPT_WINDOW + 1),
        );

        assert_eq!(blocked, Err(Refusal::TooManyAttempts));
        assert_eq!(later, Err(Refusal::NoRoom));
    }

    #[test]
    fn a_password_is_required_when_set() {
        let config = Config {
            password: Some("secret".to_owned()),
            ..Config::default()
        };
        let hub = Hub::new(config);
        let address = IpAddr::from([192, 0, 2, 1]);
        let (sender, _receiver) = mpsc::channel(QUEUE_LENGTH);
        let (other_sender, _other_receiver) = mpsc::channel(QUEUE_LENGTH);

        let refused = hub.enter(
            hello(&RoomRequest::Create, Some("wrong")),
            address,
            sender,
            Millis(0),
        );
        let accepted = hub.enter(
            hello(&RoomRequest::Create, Some("secret")),
            address,
            other_sender,
            Millis(0),
        );

        assert_eq!(refused, Err(Refusal::Password));
        assert!(accepted.is_ok());
    }

    #[test]
    fn an_empty_room_is_removed_only_if_nobody_came_back() {
        let hub = Hub::new(Config::default());
        let address = IpAddr::from([192, 0, 2, 1]);
        let (sender, _receiver) = mpsc::channel(QUEUE_LENGTH);
        let seat = hub
            .enter(
                hello(&RoomRequest::Create, None),
                address,
                sender,
                Millis(0),
            )
            .expect("a new room accepts its creator");

        let first = hub.leave(seat, Millis(0)).expect("the room is empty now");
        let room = RoomRequest::Join {
            code: seat.code.to_string(),
        };
        let (sender, _receiver) = mpsc::channel(QUEUE_LENGTH);
        let again = hub
            .enter(hello(&room, None), address, sender, Millis(0))
            .expect("an empty room still accepts members");
        hub.remove_if_still_empty(seat.code, first);
        assert_eq!(hub.counts(), (1, 1));

        let second = hub
            .leave(again, Millis(0))
            .expect("the room is empty again");
        hub.remove_if_still_empty(seat.code, second);
        assert_eq!(hub.counts(), (0, 0));
    }
}
