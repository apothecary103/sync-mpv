use super::*;
use crate::protocol::Source;

const ME: MemberId = MemberId(1);
const ADA: MemberId = MemberId(2);

fn item(id: u64, name: &str) -> Item {
    Item {
        id: ItemId(id),
        source: Source::File {
            name: name.to_owned(),
            size: None,
        },
        title: name.to_owned(),
        duration: Some(1200.0),
    }
}

fn member(id: MemberId, name: &str) -> Member {
    Member {
        id,
        name: name.to_owned(),
        status: MemberStatus::Ready,
        media: None,
    }
}

fn playback(
    state: PlaybackState,
    position: f64,
    at: u64,
    revision: u64,
    cause: Option<Cause>,
) -> Playback {
    Playback {
        state,
        position,
        at: Millis(at),
        revision,
        cause,
    }
}

/// A session whose server clock equals the local clock, with one item loaded
/// and paused at the start.
fn loaded_session() -> Session {
    let room = RoomSnapshot {
        code: "KX4M-9TQP".to_owned(),
        members: vec![member(ME, "Me"), member(ADA, "Ada")],
        playlist: Playlist {
            items: vec![item(1, "movie.mkv"), item(2, "next.mkv")],
            current: Some(ItemId(1)),
        },
        playback: playback(PlaybackState::Paused, 0.0, 0, 1, None),
        chat: Vec::new(),
    };
    let (mut session, effects) = Session::new(ME, room, Millis(0), Millis(0));
    assert_eq!(
        effects.player,
        vec![PlayerAction::Open(item(1, "movie.mkv"))]
    );
    session.on_server(
        ServerMessage::Pong {
            sent: Millis(0),
            server_time: Millis(0),
        },
        Millis(0),
    );
    session.on_player(
        PlayerEvent::Loaded {
            name: "movie.mkv".to_owned(),
            duration: Some(1200.0),
        },
        Millis(0),
    );
    session
}

fn play_from(session: &mut Session, by: MemberId, position: f64, now: u64) -> Effects {
    let revision = session.playback().revision + 1;
    let message = ServerMessage::Playback(playback(
        PlaybackState::Playing,
        position,
        now,
        revision,
        Some(Cause::Played { by }),
    ));
    session.on_server(message, Millis(now))
}

#[test]
fn loading_reports_loading_then_ready_with_the_media() {
    let room = RoomSnapshot {
        code: "KX4M-9TQP".to_owned(),
        members: vec![member(ME, "Me")],
        playlist: Playlist {
            items: vec![item(1, "movie.mkv")],
            current: Some(ItemId(1)),
        },
        playback: playback(PlaybackState::Paused, 0.0, 0, 1, None),
        chat: Vec::new(),
    };

    let (mut session, opened) = Session::new(ME, room, Millis(0), Millis(0));
    let loaded = session.on_player(
        PlayerEvent::Loaded {
            name: "movie.mkv".to_owned(),
            duration: Some(1200.0),
        },
        Millis(500),
    );

    assert_eq!(
        opened.server,
        vec![ClientMessage::Status {
            status: MemberStatus::Loading,
            media: None
        }]
    );
    assert_eq!(
        loaded.server,
        vec![ClientMessage::Status {
            status: MemberStatus::Ready,
            media: Some(LocalMedia {
                name: "movie.mkv".to_owned(),
                duration: Some(1200.0)
            })
        }]
    );
}

#[test]
fn a_late_joiner_seeks_to_the_shared_position_and_plays() {
    let room = RoomSnapshot {
        code: "KX4M-9TQP".to_owned(),
        members: vec![member(ADA, "Ada"), member(ME, "Me")],
        playlist: Playlist {
            items: vec![item(1, "movie.mkv")],
            current: Some(ItemId(1)),
        },
        playback: playback(PlaybackState::Playing, 100.0, 10_000, 4, None),
        chat: Vec::new(),
    };
    let (mut session, _) = Session::new(ME, room, Millis(70_000), Millis(70_000));

    let effects = session.on_player(
        PlayerEvent::Loaded {
            name: "movie.mkv".to_owned(),
            duration: Some(1200.0),
        },
        Millis(72_000),
    );

    assert_eq!(
        effects.player,
        vec![PlayerAction::Seek(162.0), PlayerAction::Pause(false)]
    );
}

#[test]
fn remote_play_unpauses_and_the_echo_is_not_sent_back() {
    let mut session = loaded_session();

    let effects = play_from(&mut session, ADA, 0.0, 1_000);
    let echo = session.on_player(
        PlayerEvent::Pause {
            paused: false,
            position: 0.0,
        },
        Millis(1_010),
    );

    assert_eq!(effects.player, vec![PlayerAction::Pause(false)]);
    assert_eq!(
        effects.notices,
        vec![Notice::Event("Ada pressed play".to_owned())]
    );
    assert!(echo.server.is_empty());
}

#[test]
fn a_pause_by_the_user_is_sent_to_the_server() {
    let mut session = loaded_session();
    play_from(&mut session, ADA, 0.0, 0);
    session.on_player(
        PlayerEvent::Pause {
            paused: false,
            position: 0.0,
        },
        Millis(10),
    );

    let effects = session.on_player(
        PlayerEvent::Pause {
            paused: true,
            position: 42.0,
        },
        Millis(42_000),
    );

    assert_eq!(
        effects.server,
        vec![ClientMessage::Playback(PlaybackCommand::Pause {
            position: 42.0
        })]
    );
}

#[test]
fn a_remote_seek_is_applied_and_its_echo_is_not_sent_back() {
    let mut session = loaded_session();
    play_from(&mut session, ADA, 0.0, 0);
    let message = ServerMessage::Playback(playback(
        PlaybackState::Playing,
        600.0,
        5_000,
        session.playback().revision + 1,
        Some(Cause::Seeked { by: ADA, from: 5.0 }),
    ));

    let effects = session.on_server(message, Millis(5_000));
    let echo = session.on_player(PlayerEvent::Seeked { position: 600.02 }, Millis(5_200));

    assert!(effects.player.contains(&PlayerAction::Seek(600.0)));
    assert_eq!(
        effects.notices,
        vec![Notice::Event("Ada jumped to 10:00".to_owned())]
    );
    assert!(echo.server.is_empty());
}

#[test]
fn a_seek_by_the_user_is_sent_to_the_server() {
    let mut session = loaded_session();

    let effects = session.on_player(PlayerEvent::Seeked { position: 300.0 }, Millis(1_000));

    assert_eq!(
        effects.server,
        vec![ClientMessage::Playback(PlaybackCommand::Seek {
            position: 300.0
        })]
    );
}

#[test]
fn an_old_seek_that_never_echoed_does_not_hide_a_user_seek() {
    let mut session = loaded_session();
    let message = ServerMessage::Playback(playback(
        PlaybackState::Paused,
        300.0,
        0,
        session.playback().revision + 1,
        Some(Cause::Seeked { by: ADA, from: 0.0 }),
    ));
    session.on_server(message, Millis(0));

    let effects = session.on_player(PlayerEvent::Seeked { position: 300.1 }, Millis(10_000));

    assert_eq!(
        effects.server,
        vec![ClientMessage::Playback(PlaybackCommand::Seek {
            position: 300.1
        })]
    );
}

#[test]
fn an_older_revision_is_ignored() {
    let mut session = loaded_session();
    play_from(&mut session, ADA, 0.0, 0);
    let old = ServerMessage::Playback(playback(PlaybackState::Paused, 0.0, 0, 1, None));

    let effects = session.on_server(old, Millis(1_000));

    assert_eq!(effects, Effects::default());
    assert_eq!(session.playback().state, PlaybackState::Playing);
}

#[test]
fn a_drifting_player_is_sped_up_and_a_far_one_seeks() {
    let mut session = loaded_session();
    play_from(&mut session, ADA, 0.0, 0);
    session.on_player(
        PlayerEvent::Pause {
            paused: false,
            position: 0.0,
        },
        Millis(0),
    );

    let behind = session.on_player(PlayerEvent::Position { position: 9.8 }, Millis(10_000));
    let far = session.on_player(PlayerEvent::Position { position: 15.0 }, Millis(20_000));

    assert_eq!(behind.player, vec![PlayerAction::Speed(1.04)]);
    assert_eq!(
        far.player,
        vec![PlayerAction::Speed(1.0), PlayerAction::Seek(20.0)]
    );
}

#[test]
fn positions_are_wanted_only_while_playing() {
    let mut session = loaded_session();
    assert!(!session.wants_positions());

    play_from(&mut session, ADA, 0.0, 0);

    assert!(session.wants_positions());
}

#[test]
fn the_pause_at_the_end_of_a_file_is_not_sent_as_a_user_pause() {
    let mut session = loaded_session();
    play_from(&mut session, ADA, 1190.0, 0);
    session.on_player(
        PlayerEvent::Pause {
            paused: false,
            position: 1190.0,
        },
        Millis(0),
    );

    let ended = session.on_player(PlayerEvent::Ended, Millis(10_000));
    let paused = session.on_player(
        PlayerEvent::Pause {
            paused: true,
            position: 1200.0,
        },
        Millis(10_010),
    );

    assert_eq!(ended.server, vec![ClientMessage::Ended { item: ItemId(1) }]);
    assert!(paused.server.is_empty());
}

#[test]
fn a_new_current_item_is_opened() {
    let mut session = loaded_session();
    let playlist = Playlist {
        items: vec![item(1, "movie.mkv"), item(2, "next.mkv")],
        current: Some(ItemId(2)),
    };

    let effects = session.on_server(ServerMessage::Playlist(playlist), Millis(0));

    assert_eq!(
        effects.player,
        vec![PlayerAction::Open(item(2, "next.mkv"))]
    );
    assert!(!session.wants_positions());
}

#[test]
fn a_missing_file_asks_the_user_and_reports_idle() {
    let room = RoomSnapshot {
        code: "KX4M-9TQP".to_owned(),
        members: vec![member(ME, "Me")],
        playlist: Playlist {
            items: vec![item(1, "movie.mkv")],
            current: Some(ItemId(1)),
        },
        playback: playback(PlaybackState::Paused, 0.0, 0, 1, None),
        chat: Vec::new(),
    };
    let (mut session, _) = Session::new(ME, room, Millis(0), Millis(0));

    let effects = session.on_player(PlayerEvent::Missing, Millis(0));

    assert_eq!(session.missing_item().map(|item| item.id), Some(ItemId(1)));
    assert_eq!(
        effects.server,
        vec![ClientMessage::Status {
            status: MemberStatus::Idle,
            media: None
        }]
    );
}

#[test]
fn an_unsafe_item_from_the_server_is_never_opened() {
    let mut session = loaded_session();
    let unsafe_item = Item {
        id: ItemId(9),
        source: Source::Url {
            url: "lavfi://sine".to_owned(),
        },
        title: "Nice video".to_owned(),
        duration: None,
    };
    let playlist = Playlist {
        items: vec![unsafe_item],
        current: Some(ItemId(9)),
    };

    let effects = session.on_server(ServerMessage::Playlist(playlist), Millis(0));

    assert!(
        !effects
            .player
            .iter()
            .any(|action| matches!(action, PlayerAction::Open(_)))
    );
}

#[test]
fn format_position_uses_hours_only_when_needed() {
    assert_eq!(format_position(5.9), "0:05");
    assert_eq!(format_position(600.0), "10:00");
    assert_eq!(format_position(3725.0), "1:02:05");
    assert_eq!(format_position(f64::NAN), "0:00");
}
