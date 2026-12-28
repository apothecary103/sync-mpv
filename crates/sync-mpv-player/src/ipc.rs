//! The JSON IPC protocol of mpv.
//!
//! Each message is one JSON object on one line. A request carries a
//! `request_id`, and its reply carries the same id. Events arrive in between, and
//! a reply may come after events that were sent later.
//!
//! See <https://mpv.io/manual/master/#json-ipc>.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::{mpsc, oneshot};

use crate::Event;

/// The properties that sync-mpv observes, in the order of their observer ids.
pub const OBSERVED: [&str; 3] = ["pause", "paused-for-cache", "eof-reached"];

/// What can go wrong when talking to mpv.
#[derive(Debug)]
pub enum Error {
    /// mpv could not be started.
    Start(std::io::Error),
    /// mpv quit or closed the connection.
    Gone,
    /// mpv refused a command, with its reason, such as `property unavailable`.
    Command(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Start(error) if error.kind() == std::io::ErrorKind::NotFound => {
                write!(
                    formatter,
                    "mpv is not installed, or it is not in PATH. Install mpv, or choose the program in the settings."
                )
            }
            Error::Start(error) => write!(formatter, "Could not start mpv: {error}"),
            Error::Gone => write!(formatter, "mpv quit."),
            Error::Command(reason) => write!(formatter, "mpv refused a command: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, Error>>>>>;

struct Writer {
    half: OwnedWriteHalf,
    next_id: u64,
}

/// A connection to mpv. Clones share it.
#[derive(Clone)]
pub struct Connection {
    writer: Arc<tokio::sync::Mutex<Writer>>,
    waiting: Waiting,
}

impl fmt::Debug for Connection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Connection").finish_non_exhaustive()
    }
}

impl Connection {
    /// Starts reading from mpv, and returns the connection with its events.
    ///
    /// `exited` resolves when the mpv process ends.
    pub fn start(
        stream: UnixStream,
        exited: oneshot::Receiver<()>,
    ) -> (Connection, mpsc::Receiver<Event>) {
        let (read_half, write_half) = stream.into_split();
        let waiting: Waiting = Arc::default();
        let (events, receiver) = mpsc::channel(64);
        tokio::spawn(read(
            BufReader::new(read_half),
            Arc::clone(&waiting),
            events,
            exited,
        ));
        let connection = Connection {
            writer: Arc::new(tokio::sync::Mutex::new(Writer {
                half: write_half,
                next_id: 1,
            })),
            waiting,
        };
        (connection, receiver)
    }

    /// Sends a command and waits for its reply.
    pub async fn request(&self, command: Value) -> Result<Value, Error> {
        let (sender, receiver) = oneshot::channel();
        {
            let mut writer = self.writer.lock().await;
            let id = writer.next_id;
            writer.next_id += 1;
            let mut line = json!({ "command": command, "request_id": id }).to_string();
            line.push('\n');
            lock(&self.waiting).insert(id, sender);
            if writer.half.write_all(line.as_bytes()).await.is_err() {
                lock(&self.waiting).remove(&id);
                return Err(Error::Gone);
            }
        }
        receiver.await.unwrap_or(Err(Error::Gone))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

async fn read(
    mut reader: BufReader<tokio::net::unix::OwnedReadHalf>,
    waiting: Waiting,
    events: mpsc::Sender<Event>,
    exited: oneshot::Receiver<()>,
) {
    let mut state = State::default();
    let mut buffer = Vec::new();
    tokio::pin!(exited);
    loop {
        buffer.clear();
        let read = tokio::select! {
            read = reader.read_until(b'\n', &mut buffer) => read,
            _ = &mut exited => break,
        };
        match read {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        // mpv can send file names that are not valid UTF-8.
        let line = String::from_utf8_lossy(&buffer);
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(id) = message.get("request_id").and_then(Value::as_u64)
            && message.get("event").is_none()
        {
            let result = reply(&message);
            if let Some(sender) = lock(&waiting).remove(&id) {
                let _ = sender.send(result);
            }
            continue;
        }
        for event in state.translate(&message) {
            if events.send(event).await.is_err() {
                return;
            }
        }
    }
    for (_, sender) in lock(&waiting).drain() {
        let _ = sender.send(Err(Error::Gone));
    }
    let _ = events.send(Event::Closed).await;
}

fn reply(message: &Value) -> Result<Value, Error> {
    let error = message
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("success");
    if error == "success" {
        Ok(message.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(Error::Command(error.to_owned()))
    }
}

/// Turns raw mpv events into [`Event`]s.
#[derive(Default)]
pub(crate) struct State {
    seeking: bool,
    loading: bool,
}

impl State {
    pub(crate) fn translate(&mut self, message: &Value) -> Vec<Event> {
        let Some(name) = message.get("event").and_then(Value::as_str) else {
            return Vec::new();
        };
        match name {
            "start-file" => {
                self.loading = true;
                self.seeking = false;
                Vec::new()
            }
            "seek" => {
                if !self.loading {
                    self.seeking = true;
                }
                Vec::new()
            }
            "playback-restart" => {
                if self.loading {
                    self.loading = false;
                    return vec![Event::Loaded];
                }
                if std::mem::take(&mut self.seeking) {
                    return vec![Event::Seeked];
                }
                Vec::new()
            }
            "end-file" => {
                self.loading = false;
                let reason = message.get("reason").and_then(Value::as_str).unwrap_or("");
                if reason == "error" {
                    let detail = message
                        .get("file_error")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error");
                    return vec![Event::LoadFailed {
                        reason: detail.to_owned(),
                    }];
                }
                Vec::new()
            }
            "client-message" => {
                let arguments = message.get("args").and_then(Value::as_array);
                let mut words = arguments.into_iter().flatten().filter_map(Value::as_str);
                match (words.next(), words.next()) {
                    (Some("sync-mpv-key"), Some(key)) => vec![Event::Key(key.to_owned())],
                    _ => Vec::new(),
                }
            }
            "property-change" => self.property(message),
            "shutdown" => vec![Event::Closed],
            _ => Vec::new(),
        }
    }

    fn property(&mut self, message: &Value) -> Vec<Event> {
        let name = message.get("name").and_then(Value::as_str).unwrap_or("");
        let data = message.get("data");
        let flag = data.and_then(Value::as_bool);
        match (name, flag) {
            ("pause", Some(paused)) => vec![Event::Pause(paused)],
            ("paused-for-cache", Some(waiting)) => vec![Event::Buffering(waiting)],
            ("eof-reached", Some(true)) => vec![Event::Ended],
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(state: &mut State, lines: &[&str]) -> Vec<Event> {
        let mut all = Vec::new();
        for line in lines {
            let message: Value = serde_json::from_str(line).expect("the test lines are valid JSON");
            all.extend(state.translate(&message));
        }
        all
    }

    #[test]
    fn loading_a_file_is_one_loaded_event_and_not_a_seek() {
        let mut state = State::default();

        let seen = events(
            &mut state,
            &[
                r#"{"event":"start-file","playlist_entry_id":1}"#,
                r#"{"event":"file-loaded"}"#,
                r#"{"event":"seek"}"#,
                r#"{"event":"playback-restart"}"#,
            ],
        );

        assert_eq!(seen, vec![Event::Loaded]);
    }

    #[test]
    fn a_seek_ends_with_playback_restart() {
        let mut state = State::default();

        let seen = events(
            &mut state,
            &[r#"{"event":"seek"}"#, r#"{"event":"playback-restart"}"#],
        );

        assert_eq!(seen, vec![Event::Seeked]);
    }

    #[test]
    fn properties_become_events() {
        let mut state = State::default();

        let seen = events(
            &mut state,
            &[
                r#"{"event":"property-change","id":1,"name":"pause","data":true}"#,
                r#"{"event":"property-change","id":2,"name":"paused-for-cache","data":true}"#,
                r#"{"event":"property-change","id":3,"name":"eof-reached","data":false}"#,
                r#"{"event":"property-change","id":3,"name":"eof-reached","data":true}"#,
            ],
        );

        assert_eq!(
            seen,
            vec![Event::Pause(true), Event::Buffering(true), Event::Ended]
        );
    }

    #[test]
    fn a_failed_file_reports_the_reason() {
        let mut state = State::default();

        let seen = events(
            &mut state,
            &[
                r#"{"event":"start-file"}"#,
                r#"{"event":"end-file","reason":"error","file_error":"loading failed"}"#,
            ],
        );

        assert_eq!(
            seen,
            vec![Event::LoadFailed {
                reason: "loading failed".to_owned()
            }]
        );
    }

    #[test]
    fn a_bound_key_arrives_as_a_key_event() {
        let mut state = State::default();

        let seen = events(
            &mut state,
            &[r#"{"event":"client-message","args":["sync-mpv-key","ready"]}"#],
        );

        assert_eq!(seen, vec![Event::Key("ready".to_owned())]);
    }
}
