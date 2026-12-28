//! The part of the app that talks to the server and to mpv.
//!
//! The controller runs on its own thread with a Tokio runtime. The user interface
//! sends it [`Command`]s and gets updates through [`Ui`]. All rules about the room
//! live in [`Session`]. The controller only moves messages between the session,
//! the server and mpv, and keeps timers.
//!
//! Timers run only when needed: positions are read while the room plays, and
//! pings are sent while connected. A paused app in a room wakes up once every 15
//! seconds for a ping, and not at all outside a room.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use sync_mpv_core::protocol::{
    ClientMessage, ItemId, Millis, PROTOCOL_VERSION, PlaybackCommand, PlaylistCommand, Refusal,
    RoomRequest, ServerMessage, Source,
};
use sync_mpv_core::session::{Effects, Notice, PlayerAction, PlayerEvent, Session};
use sync_mpv_player::{Event, Launch, Player};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::address::{Invite, Server};
use crate::settings::{self, Settings};
use crate::ui::Ui;
use crate::view::PlayerProblem;
use crate::{media, view};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// How long a connection attempt may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How often the app reads the player position while the room plays.
const TICK: Duration = Duration::from_secs(1);

/// Pings at the start of a session, to measure the clock offset quickly.
const FIRST_PINGS: u32 = 5;
const FIRST_PING_INTERVAL: Duration = Duration::from_millis(400);

/// Pings after that, which also keep the connection open through proxies.
const PING_INTERVAL: Duration = Duration::from_secs(15);

/// How long mpv must wait for its cache before the room waits too. Short stalls
/// after a seek are normal and should not pause everyone.
const BUFFERING_DELAY: Duration = Duration::from_secs(1);

/// How long a toast stays.
const TOAST_TIME: Duration = Duration::from_secs(4);

/// The longest wait between reconnection attempts.
const MAX_RECONNECT_DELAY: Duration = Duration::from_secs(30);

/// Something for the controller to do.
#[derive(Debug)]
pub enum Command {
    /// Creates a room.
    Create {
        /// The name of the user.
        name: String,
        /// The server address as typed.
        server: String,
    },
    /// Joins a room.
    Join {
        /// The name of the user.
        name: String,
        /// The server address as typed.
        server: String,
        /// A room code or an invite link.
        invite: String,
    },
    /// Stops connecting.
    Cancel,
    /// Leaves the room.
    Leave,
    /// Plays or pauses for everyone.
    TogglePause,
    /// Starts without waiting for others.
    StartNow,
    /// Seeks to a fraction of the current item.
    Seek(f32),
    /// Fixes a problem with the local player.
    FixPlayer,
    /// Asks for a file to add.
    AddFile,
    /// Adds a link.
    AddLink(String),
    /// Plays an item.
    Select(i32),
    /// Removes an item.
    Remove(i32),
    /// Sends a chat message.
    Send(String),
    /// Applies changed settings.
    Settings(Settings),
    /// Asks for a media folder to add.
    AddFolder,
    /// Removes a media folder.
    RemoveFolder(usize),
    /// Quits mpv and stops the controller.
    Quit,

    /// A connection attempt finished.
    Connected {
        /// Which attempt it was, so that a canceled one is ignored.
        attempt: u64,
        /// The socket, or what went wrong.
        result: Result<Box<Socket>, String>,
    },
    /// The user chose a file in a dialog.
    FileChosen {
        /// Why the dialog was shown.
        purpose: FilePurpose,
        /// The file.
        path: PathBuf,
    },
    /// The user chose a folder in a dialog.
    FolderChosen(PathBuf),
    /// A search of the media folders finished.
    Found {
        /// The item that was searched for.
        item: ItemId,
        /// The file, if one was found.
        path: Option<PathBuf>,
    },
}

/// Why a file dialog was shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilePurpose {
    /// To add the file to the playlist.
    Add,
    /// To provide the current item, which was not found.
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Home,
    Connecting,
    Greeting,
    Room,
    Reconnecting,
}

struct Target {
    server: Server,
    name: String,
    request: RoomRequest,
}

/// What mpv has open.
#[derive(Clone, Debug)]
struct Loaded {
    source: Source,
    title: String,
    duration: Option<f64>,
}

/// Everything the controller keeps. See the module documentation.
pub struct Controller {
    ui: Ui,
    commands: mpsc::UnboundedReceiver<Command>,
    sender: mpsc::UnboundedSender<Command>,
    settings: Settings,

    phase: Phase,
    attempt: u64,
    target: Option<Target>,
    socket: Option<Box<Socket>>,
    session: Option<Session>,

    player: Option<Player>,
    events: Option<mpsc::Receiver<Event>>,
    player_closed: bool,
    opening: Option<Source>,
    loaded: Option<Loaded>,
    chosen: HashMap<String, PathBuf>,

    next_tick: Option<Instant>,
    next_ping: Option<Instant>,
    pings_sent: u32,
    buffering_at: Option<Instant>,
    buffering_reported: bool,
    reconnect_at: Option<Instant>,
    reconnect_delay: Duration,
    toast_until: Option<Instant>,
}

/// Returns the local clock as the protocol counts time.
fn now() -> Millis {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO);
    Millis(u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX))
}

async fn sleep_if(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

async fn next_frame(
    socket: &mut Option<Box<Socket>>,
) -> Option<Result<Message, tokio_tungstenite::tungstenite::Error>> {
    match socket {
        Some(socket) => socket.next().await,
        None => std::future::pending().await,
    }
}

async fn next_event(events: &mut Option<mpsc::Receiver<Event>>) -> Option<Event> {
    match events {
        Some(events) => events.recv().await,
        None => std::future::pending().await,
    }
}

enum Step {
    Command(Option<Command>),
    Frame(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
    Player(Option<Event>),
    Tick,
    Ping,
    Buffering,
    Reconnect,
    ClearToast,
}

impl Controller {
    /// Creates a controller that reads commands from `commands`.
    ///
    /// `sender` must send to `commands`. Tasks that the controller starts, such as
    /// file dialogs, use it to report back.
    pub fn new(
        ui: Ui,
        settings: Settings,
        commands: mpsc::UnboundedReceiver<Command>,
        sender: mpsc::UnboundedSender<Command>,
    ) -> Controller {
        Controller {
            ui,
            commands,
            sender,
            settings,
            phase: Phase::Home,
            attempt: 0,
            target: None,
            socket: None,
            session: None,
            player: None,
            events: None,
            player_closed: false,
            opening: None,
            loaded: None,
            chosen: HashMap::new(),
            next_tick: None,
            next_ping: None,
            pings_sent: 0,
            buffering_at: None,
            buffering_reported: false,
            reconnect_at: None,
            reconnect_delay: Duration::from_secs(1),
            toast_until: None,
        }
    }

    /// Runs until [`Command::Quit`] or until the user interface is gone.
    pub async fn run(mut self) {
        loop {
            let step = tokio::select! {
                command = self.commands.recv() => Step::Command(command),
                frame = next_frame(&mut self.socket) => Step::Frame(frame),
                event = next_event(&mut self.events) => Step::Player(event),
                () = sleep_if(self.next_tick) => Step::Tick,
                () = sleep_if(self.next_ping) => Step::Ping,
                () = sleep_if(self.buffering_at) => Step::Buffering,
                () = sleep_if(self.reconnect_at) => Step::Reconnect,
                () = sleep_if(self.toast_until) => Step::ClearToast,
            };
            match step {
                Step::Command(None) | Step::Command(Some(Command::Quit)) => break,
                Step::Command(Some(command)) => self.command(command).await,
                Step::Frame(frame) => self.frame(frame).await,
                Step::Player(event) => self.player_event(event).await,
                Step::Tick => self.tick().await,
                Step::Ping => self.ping().await,
                Step::Buffering => {
                    self.buffering_at = None;
                    self.buffering_reported = true;
                    self.feed(PlayerEvent::Buffering { buffering: true }).await;
                }
                Step::Reconnect => {
                    self.reconnect_at = None;
                    self.connect();
                }
                Step::ClearToast => {
                    self.toast_until = None;
                    self.ui.toast(String::new());
                }
            }
            self.schedule();
            self.refresh();
        }
        self.shut_down().await;
    }

    async fn shut_down(&mut self) {
        if let Some(socket) = &mut self.socket {
            let _ = socket.close(None).await;
        }
        if let Some(player) = &self.player {
            let _ = player.quit().await;
        }
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::Create { name, server } => self.start(name, &server, None),
            Command::Join {
                name,
                server,
                invite,
            } => self.start(name, &server, Some(invite)),
            Command::Cancel => {
                self.attempt += 1;
                self.socket = None;
                self.go_home(String::new());
            }
            Command::Leave => self.leave().await,
            Command::TogglePause => {
                if let Some(session) = &self.session {
                    let message = session.toggle_pause(now());
                    self.send(message).await;
                }
            }
            Command::StartNow => {
                if let Some(session) = &self.session {
                    let message = session.start_now(now());
                    self.send(message).await;
                }
            }
            Command::Seek(fraction) => self.seek_to_fraction(fraction).await,
            Command::FixPlayer => self.fix_player().await,
            Command::AddFile => self.ask_for_file(FilePurpose::Add),
            Command::AddLink(url) => self.add_link(&url).await,
            Command::Select(id) => {
                let item = ItemId(u64::try_from(id).unwrap_or(0));
                self.send(ClientMessage::Playlist(PlaylistCommand::Select { item }))
                    .await;
            }
            Command::Remove(id) => {
                let item = ItemId(u64::try_from(id).unwrap_or(0));
                self.send(ClientMessage::Playlist(PlaylistCommand::Remove { item }))
                    .await;
            }
            Command::Send(text) => {
                let text = text.trim().to_owned();
                if !text.is_empty() {
                    self.send(ClientMessage::Chat { text }).await;
                    self.ui.clear_draft();
                }
            }
            Command::Settings(mut changed) => {
                changed.folders = std::mem::take(&mut self.settings.folders);
                let accent_changed = changed.accent != self.settings.accent;
                self.settings = changed;
                settings::save(&self.settings);
                if accent_changed {
                    self.ui.theme(self.settings.accent_color());
                }
            }
            Command::AddFolder => {
                let sender = self.sender.clone();
                tokio::spawn(async move {
                    if let Some(folder) = rfd::AsyncFileDialog::new()
                        .set_title("Add a media folder")
                        .pick_folder()
                        .await
                    {
                        let _ = sender.send(Command::FolderChosen(folder.path().to_owned()));
                    }
                });
            }
            Command::FolderChosen(folder) => {
                if !self.settings.folders.contains(&folder) {
                    self.settings.folders.push(folder);
                    settings::save(&self.settings);
                    self.ui.settings(&self.settings);
                }
            }
            Command::RemoveFolder(index) => {
                if index < self.settings.folders.len() {
                    self.settings.folders.remove(index);
                    settings::save(&self.settings);
                    self.ui.settings(&self.settings);
                }
            }
            Command::Quit => {}
            Command::Connected { attempt, result } => {
                if attempt == self.attempt {
                    self.connected(result).await;
                }
            }
            Command::FileChosen { purpose, path } => self.file_chosen(purpose, path).await,
            Command::Found { item, path } => self.found(item, path).await,
        }
    }

    fn start(&mut self, name: String, server_text: &str, invite: Option<String>) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            self.ui.error("Enter your name first.".to_owned());
            return;
        }
        let typed_server = Server::parse(server_text);
        let request = match &invite {
            None => RoomRequest::Create,
            Some(text) => {
                match Invite::parse(text) {
                    Some(invite) => {
                        let server = invite.server.or(typed_server.clone());
                        let Some(server) = server else {
                            self.ui.error(
                                "Enter the server address, or paste the whole invite link."
                                    .to_owned(),
                            );
                            return;
                        };
                        return self.begin(Target {
                            server,
                            name,
                            request: RoomRequest::Join {
                                code: invite.code.to_string(),
                            },
                        });
                    }
                    None => {
                        self.ui.error("That is not a room code or an invite link. A code looks like KX4M-9TQP.".to_owned());
                        return;
                    }
                }
            }
        };
        let Some(server) = typed_server else {
            self.ui
                .error("Enter a server address, such as watch.example.com.".to_owned());
            return;
        };
        self.begin(Target {
            server,
            name,
            request,
        });
    }

    fn begin(&mut self, target: Target) {
        self.settings.name = target.name.clone();
        self.settings.server = target.server.display();
        settings::save(&self.settings);
        self.ui.server(self.settings.server.clone());
        self.target = Some(target);
        self.phase = Phase::Connecting;
        self.ui.connecting();
        self.connect();
    }

    fn connect(&mut self) {
        let Some(target) = &self.target else {
            return;
        };
        self.attempt += 1;
        let attempt = self.attempt;
        let url = target.server.websocket_url();
        let sender = self.sender.clone();
        tokio::spawn(async move {
            let result = match timeout(CONNECT_TIMEOUT, connect_async(url.as_str())).await {
                Ok(Ok((socket, _response))) => Ok(Box::new(socket)),
                Ok(Err(error)) => Err(describe_connect_error(&error)),
                Err(_) => Err("The server did not answer in time.".to_owned()),
            };
            let _ = sender.send(Command::Connected { attempt, result });
        });
    }

    async fn connected(&mut self, result: Result<Box<Socket>, String>) {
        let socket = match result {
            Ok(socket) => socket,
            Err(message) => {
                if self.phase == Phase::Reconnecting {
                    self.schedule_reconnect();
                } else {
                    self.go_home(message);
                }
                return;
            }
        };
        let Some(target) = &self.target else {
            return;
        };
        let request = match (&self.session, &target.request) {
            (Some(session), _) => RoomRequest::Join {
                code: session.code().to_owned(),
            },
            (None, request) => request.clone(),
        };
        let password = if self.settings.password.is_empty() {
            None
        } else {
            Some(self.settings.password.clone())
        };
        let hello = ClientMessage::Hello {
            protocol: PROTOCOL_VERSION,
            name: target.name.clone(),
            room: request,
            password,
        };
        self.socket = Some(socket);
        if self.phase != Phase::Reconnecting {
            self.phase = Phase::Greeting;
        }
        self.send(hello).await;
    }

    async fn frame(
        &mut self,
        frame: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
    ) {
        let text = match frame {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Close(_)) | Err(_)) | None => {
                self.disconnected();
                return;
            }
            Some(Ok(_)) => return,
        };
        let Ok(message) = serde_json::from_str::<ServerMessage>(&text) else {
            return;
        };
        match message {
            ServerMessage::Welcome {
                you,
                room,
                server_time,
            } => self.welcome(you, room, server_time).await,
            ServerMessage::Refused { reason } => self.refused(reason),
            other => {
                let Some(session) = &mut self.session else {
                    return;
                };
                let effects = session.on_server(other, now());
                self.apply(effects).await;
            }
        }
    }

    async fn welcome(
        &mut self,
        you: sync_mpv_core::protocol::MemberId,
        room: sync_mpv_core::protocol::RoomSnapshot,
        server_time: Millis,
    ) {
        let rejoined = self.phase == Phase::Reconnecting;
        let (session, effects) = Session::new(you, room, server_time, now());
        if let Some(target) = &self.target {
            self.ui.room(
                session.code().to_owned(),
                target.server.invite_link(session.code()),
            );
        }
        self.session = Some(session);
        self.phase = Phase::Room;
        self.reconnect_delay = Duration::from_secs(1);
        self.ui.reconnecting(false);
        self.pings_sent = 0;
        self.next_ping = Some(Instant::now());
        self.ui.clear_models();
        if rejoined {
            self.toast("Back in the room".to_owned());
        }
        self.apply(effects).await;
    }

    fn refused(&mut self, reason: Refusal) {
        self.socket = None;
        if self.phase == Phase::Reconnecting && reason == Refusal::NoRoom {
            self.end_session();
            self.go_home("The room closed while you were away.".to_owned());
            return;
        }
        if self.phase == Phase::Reconnecting {
            self.schedule_reconnect();
            return;
        }
        self.go_home(reason.to_string());
    }

    fn disconnected(&mut self) {
        self.socket = None;
        match self.phase {
            Phase::Room | Phase::Reconnecting => {
                self.phase = Phase::Reconnecting;
                self.ui.reconnecting(true);
                self.schedule_reconnect();
            }
            Phase::Connecting | Phase::Greeting => {
                self.go_home("The server closed the connection.".to_owned());
            }
            Phase::Home => {}
        }
    }

    fn schedule_reconnect(&mut self) {
        self.reconnect_at = Some(Instant::now() + self.reconnect_delay);
        self.reconnect_delay = (self.reconnect_delay * 2).min(MAX_RECONNECT_DELAY);
    }

    fn go_home(&mut self, error: String) {
        self.phase = Phase::Home;
        self.reconnect_at = None;
        self.ui.home(error);
    }

    fn end_session(&mut self) {
        self.session = None;
        self.target = None;
        self.next_tick = None;
        self.next_ping = None;
        self.buffering_at = None;
        self.buffering_reported = false;
    }

    async fn leave(&mut self) {
        self.attempt += 1;
        if let Some(socket) = &mut self.socket {
            let _ = socket.close(None).await;
        }
        self.socket = None;
        self.end_session();
        if let Some(player) = self.player.take() {
            let _ = player.quit().await;
        }
        self.events = None;
        self.loaded = None;
        self.opening = None;
        self.player_closed = false;
        self.go_home(String::new());
    }

    async fn send(&mut self, message: ClientMessage) {
        let Some(socket) = &mut self.socket else {
            return;
        };
        let Ok(text) = serde_json::to_string(&message) else {
            return;
        };
        if socket.send(Message::text(text)).await.is_err() {
            self.disconnected();
        }
    }

    /// Carries out effects, and the effects that follow from them, in order.
    async fn apply(&mut self, effects: Effects) {
        let mut queue = VecDeque::from([effects]);
        while let Some(effects) = queue.pop_front() {
            for message in effects.server {
                self.send(message).await;
            }
            for action in effects.player {
                if let Some(event) = self.perform(action).await
                    && let Some(session) = &mut self.session
                {
                    queue.push_back(session.on_player(event, now()));
                }
            }
            for notice in effects.notices {
                self.notice(notice).await;
            }
        }
    }

    async fn feed(&mut self, event: PlayerEvent) {
        let Some(session) = &mut self.session else {
            return;
        };
        let effects = session.on_player(event, now());
        self.apply(effects).await;
    }

    /// Carries out a player action. Returns an event to give to the session at
    /// once, if the action finished without mpv.
    async fn perform(&mut self, action: PlayerAction) -> Option<PlayerEvent> {
        match action {
            PlayerAction::Open(item) => {
                if let Some(loaded) = &self.loaded
                    && loaded.source == item.source
                    && self.player.is_some()
                {
                    // After a reconnection the room still plays the same item.
                    return Some(PlayerEvent::Loaded {
                        name: loaded.title.clone(),
                        duration: loaded.duration,
                    });
                }
                self.loaded = None;
                match &item.source {
                    Source::Url { url } => self.open(item.source.clone(), url.clone()).await,
                    Source::File { name, size } => {
                        if let Some(path) =
                            self.chosen.get(name).filter(|path| path.is_file()).cloned()
                        {
                            return self
                                .open(item.source.clone(), path.to_string_lossy().into_owned())
                                .await;
                        }
                        if self.settings.folders.is_empty() {
                            return Some(PlayerEvent::Missing);
                        }
                        let folders = self.settings.folders.clone();
                        let name = name.clone();
                        let size = *size;
                        let sender = self.sender.clone();
                        let id = item.id;
                        tokio::task::spawn_blocking(move || {
                            let path = media::find(&folders, &name, size);
                            let _ = sender.send(Command::Found { item: id, path });
                        });
                        None
                    }
                }
            }
            PlayerAction::Pause(paused) => {
                let player = self.player.clone()?;
                self.check(player.set_pause(paused).await)
            }
            PlayerAction::Seek(position) => {
                let player = self.player.clone()?;
                self.check(player.seek(position).await)
            }
            PlayerAction::Speed(speed) => {
                let player = self.player.clone()?;
                self.check(player.set_speed(speed).await)
            }
            PlayerAction::Stop => {
                self.loaded = None;
                self.opening = None;
                let player = self.player.clone()?;
                self.check(player.stop().await)
            }
        }
    }

    /// Turns a failed command into [`PlayerEvent::Closed`] if mpv is gone.
    fn check(&mut self, result: Result<(), sync_mpv_player::Error>) -> Option<PlayerEvent> {
        match result {
            Ok(()) | Err(sync_mpv_player::Error::Command(_)) => None,
            Err(_) => Some(self.player_gone()),
        }
    }

    fn player_gone(&mut self) -> PlayerEvent {
        self.player = None;
        self.events = None;
        self.loaded = None;
        self.opening = None;
        self.player_closed = self.session.is_some();
        PlayerEvent::Closed
    }

    async fn open(&mut self, source: Source, target: String) -> Option<PlayerEvent> {
        let player = match self.player.clone() {
            Some(player) => player,
            None => {
                let launch = Launch {
                    program: if self.settings.program.trim().is_empty() {
                        PathBuf::from("mpv")
                    } else {
                        PathBuf::from(self.settings.program.trim())
                    },
                    title: "sync-mpv".to_owned(),
                    ..Launch::default()
                };
                match Player::launch(&launch).await {
                    Ok((player, events)) => {
                        self.player = Some(player.clone());
                        self.events = Some(events);
                        player
                    }
                    Err(error) => {
                        self.toast(error.to_string());
                        self.player_closed = true;
                        return Some(PlayerEvent::Missing);
                    }
                }
            }
        };
        self.player_closed = false;
        self.opening = Some(source);
        match player.open(&target).await {
            Ok(()) => None,
            Err(sync_mpv_player::Error::Command(reason)) => {
                self.toast(format!("mpv could not open the file: {reason}"));
                self.opening = None;
                Some(PlayerEvent::Missing)
            }
            Err(_) => Some(self.player_gone()),
        }
    }

    async fn found(&mut self, item: ItemId, path: Option<PathBuf>) {
        let current = self
            .session
            .as_ref()
            .and_then(|session| session.playlist().current_item().cloned());
        let Some(current) = current.filter(|current| current.id == item) else {
            return;
        };
        match path {
            Some(path) => {
                if let Source::File { name, .. } = &current.source {
                    self.chosen.insert(name.clone(), path.clone());
                }
                let target = path.to_string_lossy().into_owned();
                if let Some(event) = self.open(current.source.clone(), target).await {
                    self.feed(event).await;
                }
            }
            None => self.feed(PlayerEvent::Missing).await,
        }
    }

    async fn player_event(&mut self, event: Option<Event>) {
        let Some(event) = event else {
            let closed = self.player_gone();
            self.feed(closed).await;
            return;
        };
        match event {
            Event::Loaded => {
                let Some(player) = self.player.clone() else {
                    return;
                };
                let (title, duration) = player.media().await.unwrap_or_default();
                let Some(source) = self.opening.take() else {
                    return;
                };
                self.loaded = Some(Loaded {
                    source,
                    title: title.clone(),
                    duration,
                });
                self.feed(PlayerEvent::Loaded {
                    name: title,
                    duration,
                })
                .await;
            }
            Event::LoadFailed { reason } => {
                self.opening = None;
                self.toast(format!("mpv could not open it: {reason}"));
                self.feed(PlayerEvent::Missing).await;
            }
            Event::Pause(paused) => {
                let position = self.position().await;
                self.feed(PlayerEvent::Pause { paused, position }).await;
            }
            Event::Seeked => {
                let position = self.position().await;
                self.feed(PlayerEvent::Seeked { position }).await;
            }
            Event::Buffering(true) => {
                if self.buffering_at.is_none() && !self.buffering_reported {
                    self.buffering_at = Some(Instant::now() + BUFFERING_DELAY);
                }
            }
            Event::Buffering(false) => {
                self.buffering_at = None;
                if self.buffering_reported {
                    self.buffering_reported = false;
                    self.feed(PlayerEvent::Buffering { buffering: false }).await;
                }
            }
            Event::Ended => self.feed(PlayerEvent::Ended).await,
            Event::Key(_) => {}
            Event::Closed => {
                let closed = self.player_gone();
                self.feed(closed).await;
            }
        }
    }

    async fn position(&mut self) -> f64 {
        let Some(player) = self.player.clone() else {
            return 0.0;
        };
        player.position().await.ok().flatten().unwrap_or(0.0)
    }

    async fn tick(&mut self) {
        self.next_tick = None;
        let position = self.position().await;
        self.feed(PlayerEvent::Position { position }).await;
    }

    async fn ping(&mut self) {
        let Some(session) = &self.session else {
            self.next_ping = None;
            return;
        };
        let message = session.ping(now());
        self.pings_sent += 1;
        let interval = if self.pings_sent < FIRST_PINGS {
            FIRST_PING_INTERVAL
        } else {
            PING_INTERVAL
        };
        self.next_ping = Some(Instant::now() + interval);
        self.send(message).await;
    }

    /// Starts or stops the position timer to match the session.
    fn schedule(&mut self) {
        let wants = self.session.as_ref().is_some_and(Session::wants_positions);
        if !wants {
            self.next_tick = None;
        } else if self.next_tick.is_none() {
            self.next_tick = Some(Instant::now() + TICK);
        }
        if self.socket.is_none() {
            self.next_ping = None;
        }
    }

    fn refresh(&mut self) {
        let Some(session) = &self.session else {
            return;
        };
        let problem = if self.player_closed {
            PlayerProblem::Closed
        } else if matches!(
            session.missing_item().map(|item| &item.source),
            Some(Source::File { .. })
        ) {
            PlayerProblem::FileMissing
        } else {
            PlayerProblem::None
        };
        let local_duration = self.loaded.as_ref().and_then(|loaded| loaded.duration);
        self.ui.update(
            view::members(session),
            view::items(session),
            view::messages(session),
            view::now_playing(session, problem, local_duration, now()),
        );
    }

    async fn notice(&mut self, notice: Notice) {
        let on_video = self.settings.chat_on_video;
        match notice {
            Notice::Event(text) => {
                if on_video && let Some(player) = &self.player {
                    let _ = player.show_text(&text, 3000).await;
                }
                self.toast(text);
            }
            Notice::Chat(message) => {
                let is_own = self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.you() == message.from);
                if on_video
                    && !is_own
                    && let Some(player) = &self.player
                {
                    let text = format!("{}: {}", message.name, message.text);
                    let _ = player.show_text(&text, 5000).await;
                }
            }
        }
    }

    fn toast(&mut self, text: String) {
        self.ui.toast(text);
        self.toast_until = Some(Instant::now() + TOAST_TIME);
    }

    async fn seek_to_fraction(&mut self, fraction: f32) {
        let Some(session) = &self.session else {
            return;
        };
        let item_duration = session
            .playlist()
            .current_item()
            .and_then(|item| item.duration);
        let local_duration = self.loaded.as_ref().and_then(|loaded| loaded.duration);
        let Some(duration) = item_duration.or(local_duration) else {
            return;
        };
        let position = f64::from(fraction.clamp(0.0, 1.0)) * duration;
        self.send(ClientMessage::Playback(PlaybackCommand::Seek { position }))
            .await;
    }

    async fn fix_player(&mut self) {
        let Some(current) = self
            .session
            .as_ref()
            .and_then(|session| session.playlist().current_item().cloned())
        else {
            return;
        };
        let known_file = match &current.source {
            Source::Url { .. } => true,
            Source::File { name, .. } => self.chosen.get(name).is_some_and(|path| path.is_file()),
        };
        if self.player_closed && known_file {
            self.reopen(current).await;
        } else {
            self.ask_for_file(FilePurpose::Missing);
        }
    }

    async fn reopen(&mut self, item: sync_mpv_core::protocol::Item) {
        if let Some(event) = self.perform(PlayerAction::Open(item)).await {
            self.feed(event).await;
        }
    }

    fn ask_for_file(&mut self, purpose: FilePurpose) {
        let sender = self.sender.clone();
        let title = match purpose {
            FilePurpose::Add => "Add a video",
            FilePurpose::Missing => "Choose your copy of the video",
        };
        let folder = self.settings.folders.first().cloned();
        tokio::spawn(async move {
            let mut dialog = rfd::AsyncFileDialog::new().set_title(title).add_filter(
                "Videos and audio",
                &[
                    "mkv", "mp4", "m4v", "webm", "avi", "mov", "wmv", "flv", "ts", "m2ts", "mpg",
                    "mpeg", "ogv", "mp3", "flac", "ogg", "opus", "m4a", "wav",
                ],
            );
            if let Some(folder) = folder {
                dialog = dialog.set_directory(folder);
            }
            if let Some(file) = dialog.pick_file().await {
                let _ = sender.send(Command::FileChosen {
                    purpose,
                    path: file.path().to_owned(),
                });
            }
        });
    }

    async fn file_chosen(&mut self, purpose: FilePurpose, path: PathBuf) {
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            return;
        };
        match purpose {
            FilePurpose::Add => {
                let size = std::fs::metadata(&path).ok().map(|metadata| metadata.len());
                self.chosen.insert(name.clone(), path);
                let title = title_from_file_name(&name);
                let Some(session) = &self.session else {
                    return;
                };
                if let Some(message) = session.add(Source::File { name, size }, title, None) {
                    self.send(message).await;
                }
            }
            FilePurpose::Missing => {
                let Some(current) = self
                    .session
                    .as_ref()
                    .and_then(|session| session.playlist().current_item().cloned())
                else {
                    return;
                };
                if let Source::File { name: expected, .. } = &current.source {
                    self.chosen.insert(expected.clone(), path);
                }
                self.player_closed = false;
                self.reopen(current).await;
            }
        }
    }

    async fn add_link(&mut self, url: &str) {
        let Some(session) = &self.session else {
            return;
        };
        let url = url.trim();
        match session.add(
            Source::Url {
                url: url.to_owned(),
            },
            String::new(),
            None,
        ) {
            Some(message) => {
                self.send(message).await;
                self.ui.close_link();
            }
            None => self.toast("Only http and https links can be added.".to_owned()),
        }
    }
}

/// Makes a title from a file name: without the extension, and with dots and
/// underscores as spaces when the name has no spaces.
fn title_from_file_name(name: &str) -> String {
    let stem = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && extension.len() <= 5 => stem,
        _ => name,
    };
    if stem.contains(' ') {
        return stem.to_owned();
    }
    stem.replace(['.', '_'], " ")
}

fn describe_connect_error(error: &tokio_tungstenite::tungstenite::Error) -> String {
    use tokio_tungstenite::tungstenite::Error;
    match error {
        Error::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => {
            "The server refused the connection. Check the address and that the server runs."
                .to_owned()
        }
        Error::Io(io) => format!("Could not reach the server: {io}"),
        Error::Tls(tls) => format!(
            "The secure connection failed: {tls}. If the server has no certificate, start the address with http://."
        ),
        Error::Http(response) => format!(
            "The server answered with {}. Check the address.",
            response.status()
        ),
        Error::Url(_) => "The server address is not valid.".to_owned(),
        other => format!("Could not connect: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_lose_the_extension_and_dots() {
        assert_eq!(title_from_file_name("The.Movie.2024.mkv"), "The Movie 2024");
        assert_eq!(title_from_file_name("My Show - 01.mp4"), "My Show - 01");
        assert_eq!(title_from_file_name("README"), "README");
    }
}
