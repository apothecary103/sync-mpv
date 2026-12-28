//! Starts mpv and controls it over its JSON IPC.
//!
//! [`Player::launch`] starts mpv with one end of a socket pair, passed as
//! `--input-ipc-client=fd://N`. This keeps the user's own `input-ipc-server`
//! setting working, and no other program can reach the socket.
//!
//! Commands are methods on [`Player`]. What mpv does by itself, such as a pause
//! from the keyboard, arrives as an [`Event`] on the receiver that `launch`
//! returns. mpv only sends events when something happens, so an idle player
//! costs nothing.
//!
//! This crate works on Linux and macOS. Windows needs named pipes and is not
//! supported yet.

mod ipc;
mod spawn;

use std::ffi::OsString;
use std::path::PathBuf;

use serde_json::{Value, json};
use tokio::sync::mpsc;

pub use ipc::Error;

/// Something mpv did.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A file finished loading and is paused at its start. Read its title and
    /// length with [`Player::media`].
    Loaded,
    /// A file could not be opened.
    LoadFailed {
        /// What mpv reported.
        reason: String,
    },
    /// The `pause` property changed.
    Pause(bool),
    /// Playback continued after a seek.
    Seeked,
    /// mpv started or stopped waiting for its cache.
    Buffering(bool),
    /// Playback reached the end of the file. mpv keeps it open and pauses.
    Ended,
    /// The user pressed a key that sync-mpv bound with [`Player::bind_key`].
    Key(String),
    /// mpv quit, for example because the user closed its window.
    Closed,
}

/// How to start mpv.
#[derive(Clone, Debug)]
pub struct Launch {
    /// The mpv program. A bare name is looked up in `PATH`.
    pub program: PathBuf,
    /// Extra arguments, added after the ones that sync-mpv needs.
    pub arguments: Vec<OsString>,
    /// The window title.
    pub title: String,
}

impl Default for Launch {
    fn default() -> Launch {
        Launch {
            program: PathBuf::from("mpv"),
            arguments: Vec::new(),
            title: "sync-mpv".to_owned(),
        }
    }
}

/// A running mpv.
///
/// Dropping the last clone does not stop mpv. Call [`Player::quit`] for that.
#[derive(Clone, Debug)]
pub struct Player {
    connection: ipc::Connection,
}

impl Player {
    /// Starts mpv with an empty window and connects to it.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv cannot be started, for example because it is not
    /// installed, or if it does not answer.
    pub async fn launch(launch: &Launch) -> Result<(Player, mpsc::Receiver<Event>), Error> {
        let (stream, exited) = spawn::start(launch)?;
        let (connection, events) = ipc::Connection::start(stream, exited);
        let player = Player { connection };
        player.observe().await?;
        Ok((player, events))
    }

    async fn observe(&self) -> Result<(), Error> {
        for (id, name) in ipc::OBSERVED.iter().enumerate() {
            self.command(json!(["observe_property", id + 1, name]))
                .await?;
        }
        Ok(())
    }

    async fn command(&self, command: Value) -> Result<Value, Error> {
        self.connection.request(command).await
    }

    /// Opens a file or a URL, paused at its start.
    ///
    /// The result arrives as [`Event::Loaded`] or [`Event::LoadFailed`].
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone.
    pub async fn open(&self, target: &str) -> Result<(), Error> {
        self.command(json!(["set_property", "pause", true])).await?;
        self.command(json!(["loadfile", target, "replace"])).await?;
        Ok(())
    }

    /// Closes the current file and shows the empty window.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone.
    pub async fn stop(&self) -> Result<(), Error> {
        self.command(json!(["stop"])).await?;
        Ok(())
    }

    /// Pauses or continues.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone.
    pub async fn set_pause(&self, paused: bool) -> Result<(), Error> {
        self.command(json!(["set_property", "pause", paused]))
            .await?;
        Ok(())
    }

    /// Jumps to a position in seconds, exactly rather than to a key frame.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone or nothing is loaded.
    pub async fn seek(&self, position: f64) -> Result<(), Error> {
        self.command(json!(["seek", position, "absolute+exact"]))
            .await?;
        Ok(())
    }

    /// Sets the playback speed, where `1.0` is normal.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone.
    pub async fn set_speed(&self, speed: f64) -> Result<(), Error> {
        self.command(json!(["set_property", "speed", speed]))
            .await?;
        Ok(())
    }

    /// Returns the title and the length in seconds of the loaded media.
    ///
    /// The title is the one from the file's tags, or the file name. The length is
    /// `None` for a live stream.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone or nothing is loaded.
    pub async fn media(&self) -> Result<(String, Option<f64>), Error> {
        let title = self.command(json!(["get_property", "media-title"])).await?;
        let duration = match self.command(json!(["get_property", "duration"])).await {
            Ok(value) => value.as_f64(),
            Err(Error::Command(_)) => None,
            Err(error) => return Err(error),
        };
        let title = title.as_str().unwrap_or("").to_owned();
        Ok((title, duration))
    }

    /// Returns the current position in seconds, or `None` if nothing is loaded.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone.
    pub async fn position(&self) -> Result<Option<f64>, Error> {
        match self.command(json!(["get_property", "time-pos"])).await {
            Ok(value) => Ok(value.as_f64()),
            Err(Error::Command(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Shows text on the video for `milliseconds`.
    ///
    /// The text is passed as a value, never through mpv's command parser, so it
    /// cannot run commands. Property expansion is turned off for it.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone.
    pub async fn show_text(&self, text: &str, milliseconds: u32) -> Result<(), Error> {
        let escaped = text.replace('$', "$$");
        self.command(json!(["show-text", escaped, milliseconds]))
            .await?;
        Ok(())
    }

    /// Binds a key in mpv, such as `ctrl+r`. Pressing it sends [`Event::Key`] with
    /// `name`.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is gone or does not know the key.
    pub async fn bind_key(&self, key: &str, name: &str) -> Result<(), Error> {
        let command = format!("script-message sync-mpv-key {name}");
        self.command(json!(["keybind", key, command])).await?;
        Ok(())
    }

    /// Quits mpv.
    ///
    /// # Errors
    ///
    /// Returns an error if mpv is already gone.
    pub async fn quit(&self) -> Result<(), Error> {
        self.command(json!(["quit"])).await?;
        Ok(())
    }
}
