//! Runs the server on a local port and talks to it like the app does.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use sync_mpv_core::protocol::{
    Cause, ClientMessage, MemberStatus, Millis, PROTOCOL_VERSION, PlaybackCommand, PlaybackState,
    PlaylistCommand, Refusal, RoomRequest, ServerMessage, Source, Start,
};
use sync_mpv_server::Config;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn start(config: Config) -> Result<String, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(sync_mpv_server::serve_on(listener, config));
    Ok(format!("ws://{address}/ws"))
}

async fn send(socket: &mut Socket, message: &ClientMessage) -> TestResult {
    let text = serde_json::to_string(message)?;
    socket.send(Message::text(text)).await?;
    Ok(())
}

async fn receive(socket: &mut Socket) -> Result<ServerMessage, Box<dyn std::error::Error>> {
    loop {
        let frame = timeout(Duration::from_secs(5), socket.next())
            .await?
            .ok_or("the server closed the connection")??;
        if let Message::Text(text) = frame {
            return Ok(serde_json::from_str(&text)?);
        }
    }
}

/// Reads messages until one matches, and returns it.
async fn receive_until(
    socket: &mut Socket,
    wanted: impl Fn(&ServerMessage) -> bool,
) -> Result<ServerMessage, Box<dyn std::error::Error>> {
    loop {
        let message = receive(socket).await?;
        if wanted(&message) {
            return Ok(message);
        }
    }
}

fn hello(name: &str, room: RoomRequest, password: Option<&str>) -> ClientMessage {
    ClientMessage::Hello {
        protocol: PROTOCOL_VERSION,
        name: name.to_owned(),
        room,
        password: password.map(str::to_owned),
    }
}

#[tokio::test]
async fn two_members_share_a_playlist_and_play_together() -> TestResult {
    let url = start(Config::default()).await?;

    let (mut ada, _) = connect_async(&url).await?;
    send(&mut ada, &hello("Ada", RoomRequest::Create, None)).await?;
    let ServerMessage::Welcome { room, .. } = receive(&mut ada).await? else {
        return Err("Ada must be welcomed".into());
    };

    let (mut ben, _) = connect_async(&url).await?;
    let join = RoomRequest::Join {
        code: room.code.to_lowercase(),
    };
    send(&mut ben, &hello("Ben", join, None)).await?;
    let ServerMessage::Welcome { room: seen, .. } = receive(&mut ben).await? else {
        return Err("Ben must be welcomed".into());
    };
    assert_eq!(seen.members.len(), 2);
    assert!(
        matches!(receive(&mut ada).await?, ServerMessage::Joined(member) if member.name == "Ben")
    );

    let add = PlaylistCommand::Add {
        source: Source::File {
            name: "movie.mkv".to_owned(),
            size: None,
        },
        title: "Movie".to_owned(),
        duration: Some(5400.0),
    };
    send(&mut ada, &ClientMessage::Playlist(add)).await?;
    let ServerMessage::Playlist(playlist) = receive_until(&mut ben, |message| {
        matches!(message, ServerMessage::Playlist(_))
    })
    .await?
    else {
        return Err("Ben must see the playlist".into());
    };
    assert_eq!(
        playlist.current_item().map(|item| item.title.as_str()),
        Some("Movie")
    );

    let ready = ClientMessage::Status {
        status: MemberStatus::Loading,
        media: None,
    };
    send(&mut ben, &ready).await?;
    let play = PlaybackCommand::Play {
        position: 0.0,
        start: Start::WhenReady,
    };
    send(&mut ada, &ClientMessage::Playback(play)).await?;
    let waiting = receive_until(&mut ben, |message| {
        matches!(message, ServerMessage::Playback(playback) if matches!(playback.cause, Some(Cause::Played { .. })))
    })
    .await?;
    assert!(
        matches!(waiting, ServerMessage::Playback(playback) if playback.state == PlaybackState::Waiting)
    );

    let ready = ClientMessage::Status {
        status: MemberStatus::Ready,
        media: None,
    };
    send(&mut ben, &ready).await?;
    let playing = receive_until(&mut ada, |message| {
        matches!(message, ServerMessage::Playback(playback) if playback.state == PlaybackState::Playing)
    })
    .await?;
    assert!(matches!(playing, ServerMessage::Playback(_)));
    Ok(())
}

#[tokio::test]
async fn ping_is_answered_with_the_server_time() -> TestResult {
    let url = start(Config::default()).await?;
    let (mut socket, _) = connect_async(&url).await?;
    send(&mut socket, &hello("Ada", RoomRequest::Create, None)).await?;
    receive(&mut socket).await?;

    send(&mut socket, &ClientMessage::Ping { sent: Millis(1234) }).await?;

    let ServerMessage::Pong { sent, server_time } = receive(&mut socket).await? else {
        return Err("the answer must be a pong".into());
    };
    assert_eq!(sent, Millis(1234));
    assert!(server_time.0 > 1_700_000_000_000);
    Ok(())
}

#[tokio::test]
async fn a_wrong_password_and_an_unknown_room_are_refused() -> TestResult {
    let config = Config {
        password: Some("open sesame".to_owned()),
        ..Config::default()
    };
    let url = start(config).await?;

    let (mut wrong, _) = connect_async(&url).await?;
    send(&mut wrong, &hello("Ada", RoomRequest::Create, Some("nope"))).await?;
    let (mut unknown, _) = connect_async(&url).await?;
    let join = RoomRequest::Join {
        code: "2222-2222".to_owned(),
    };
    send(&mut unknown, &hello("Ada", join, Some("open sesame"))).await?;

    assert_eq!(
        receive(&mut wrong).await?,
        ServerMessage::Refused {
            reason: Refusal::Password
        }
    );
    assert_eq!(
        receive(&mut unknown).await?,
        ServerMessage::Refused {
            reason: Refusal::NoRoom
        }
    );
    Ok(())
}

#[tokio::test]
async fn the_health_page_and_invite_page_answer() -> TestResult {
    let url = start(Config::default()).await?;
    let base = url
        .trim_start_matches("ws://")
        .trim_end_matches("/ws")
        .to_owned();

    let health = http_get(&base, "/health").await?;
    let invite = http_get(&base, "/join/kx4m-9tqp").await?;

    assert!(health.contains("200 OK") && health.ends_with("ok\nrooms 0\nmembers 0\n"));
    assert!(invite.contains("Join room KX4M-9TQP"));
    Ok(())
}

async fn http_get(address: &str, path: &str) -> Result<String, Box<dyn std::error::Error>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = TcpStream::connect(address).await?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut response = String::new();
    stream.read_to_string(&mut response).await?;
    Ok(response)
}
