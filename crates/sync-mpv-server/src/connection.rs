//! One WebSocket connection from start to end.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{Message, WebSocket};
use sync_mpv_core::protocol::{ClientMessage, Millis, Refusal, ServerMessage};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tracing::debug;

use crate::hub::{self, Hello, Hub, Seat};

/// How long a client has to send its hello.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a client may stay silent. Clients ping every 15 seconds.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// How many messages a client may send in a burst.
const BURST: f64 = 40.0;

/// How many messages per second a client may send over time.
const RATE: f64 = 10.0;

/// Returns the current time on the server clock.
pub fn now() -> Millis {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO);
    Millis(u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX))
}

/// Serves one client until it leaves.
pub async fn serve(mut socket: WebSocket, hub: Arc<Hub>, address: IpAddr) {
    let (sender, mut receiver) = mpsc::channel(hub::QUEUE_LENGTH);
    let Some(seat) = greet(&mut socket, &hub, address, sender).await else {
        return;
    };
    debug!(room = %seat.code, member = seat.member.0, "a member entered");

    let mut tokens = BURST;
    let mut last_refill = Instant::now();
    let mut deadline = Instant::now() + IDLE_TIMEOUT;
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                let Some(Ok(frame)) = incoming else { break };
                deadline = Instant::now() + IDLE_TIMEOUT;
                let text = match frame {
                    Message::Text(text) => text,
                    Message::Close(_) => break,
                    Message::Binary(_) | Message::Ping(_) | Message::Pong(_) => continue,
                };

                let elapsed = last_refill.elapsed().as_secs_f64();
                last_refill = Instant::now();
                tokens = (tokens + elapsed * RATE).min(BURST);
                if tokens < 1.0 {
                    debug!(room = %seat.code, member = seat.member.0, "a member sent too fast");
                    break;
                }
                tokens -= 1.0;

                let message: ClientMessage = match serde_json::from_str(&text) {
                    Ok(message) => message,
                    Err(_) => {
                        let error = ServerMessage::Error { message: "The server did not understand a message. Update the app.".to_owned() };
                        if send(&mut socket, &error).await.is_err() {
                            break;
                        }
                        continue;
                    }
                };
                if let ClientMessage::Ping { sent } = message {
                    let pong = ServerMessage::Pong { sent, server_time: now() };
                    if send(&mut socket, &pong).await.is_err() {
                        break;
                    }
                    continue;
                }
                hub.handle(seat, message, now());
            }
            outgoing = receiver.recv() => {
                // `None` means the hub dropped the queue because this client was too slow.
                let Some(text) = outgoing else { break };
                if socket.send(Message::Text(text)).await.is_err() {
                    break;
                }
            }
            () = sleep_until(deadline) => break,
        }
    }

    debug!(room = %seat.code, member = seat.member.0, "a member left");
    leave(&hub, seat);
}

/// Waits for the hello, and enters the client into a room or refuses it.
async fn greet(
    socket: &mut WebSocket,
    hub: &Hub,
    address: IpAddr,
    sender: hub::Sender,
) -> Option<Seat> {
    let first = timeout(HELLO_TIMEOUT, socket.recv()).await.ok()??.ok()?;
    let Message::Text(text) = first else {
        return None;
    };
    let Ok(ClientMessage::Hello {
        protocol,
        name,
        room,
        password,
    }) = serde_json::from_str(&text)
    else {
        let error = ServerMessage::Error {
            message: "The first message must be a hello.".to_owned(),
        };
        let _ = send(socket, &error).await;
        return None;
    };

    let hello = Hello {
        protocol,
        name: &name,
        room: &room,
        password: password.as_deref(),
    };
    match hub.enter(hello, address, sender, now()) {
        Ok(seat) => Some(seat),
        Err(reason) => {
            refuse(socket, reason).await;
            None
        }
    }
}

async fn refuse(socket: &mut WebSocket, reason: Refusal) {
    debug!(?reason, "refused a client");
    let _ = send(socket, &ServerMessage::Refused { reason }).await;
    let _ = socket.send(Message::Close(None)).await;
}

async fn send(socket: &mut WebSocket, message: &ServerMessage) -> Result<(), axum::Error> {
    match hub::encode(message) {
        Some(text) => socket.send(Message::Text(text)).await,
        None => Ok(()),
    }
}

fn leave(hub: &Arc<Hub>, seat: Seat) {
    let Some(emptied) = hub.leave(seat, now()) else {
        return;
    };
    let grace = Duration::from_secs(hub.config().keep_empty_rooms);
    let hub = Arc::clone(hub);
    tokio::spawn(async move {
        sleep(grace).await;
        hub.remove_if_still_empty(seat.code, emptied);
    });
}
