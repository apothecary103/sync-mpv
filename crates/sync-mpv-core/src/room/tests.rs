use super::*;
use crate::protocol::Start;

const ADA: MemberId = MemberId(1);
const BEN: MemberId = MemberId(2);

fn room_with_two_members() -> Room {
    let mut room = Room::new(RoomCode::from_random([1; 8]), Millis(0));
    room.join(ADA, "Ada", Millis(0))
        .expect("an empty room has space");
    room.join(BEN, "Ben", Millis(0))
        .expect("a room with one member has space");
    room
}

fn add_file(room: &mut Room, name: &str) -> Vec<Outgoing> {
    let command = PlaylistCommand::Add {
        source: Source::File {
            name: name.to_owned(),
            size: None,
        },
        title: String::new(),
        duration: Some(1200.0),
    };
    room.handle(ADA, ClientMessage::Playlist(command), Millis(0))
}

fn set_status(
    room: &mut Room,
    member: MemberId,
    status: MemberStatus,
    now: Millis,
) -> Vec<Outgoing> {
    room.handle(
        member,
        ClientMessage::Status {
            status,
            media: None,
        },
        now,
    )
}

fn play(room: &mut Room, member: MemberId, position: f64, now: Millis) -> Vec<Outgoing> {
    let command = PlaybackCommand::Play {
        position,
        start: Start::WhenReady,
    };
    room.handle(member, ClientMessage::Playback(command), now)
}

fn last_playback(outgoing: &[Outgoing]) -> Option<&Playback> {
    outgoing
        .iter()
        .rev()
        .find_map(|message| match &message.message {
            ServerMessage::Playback(playback) => Some(playback),
            _ => None,
        })
}

#[test]
fn join_welcomes_the_member_and_tells_the_others() {
    let mut room = Room::new(RoomCode::from_random([1; 8]), Millis(0));
    room.join(ADA, "Ada", Millis(0))
        .expect("an empty room has space");

    let outgoing = room
        .join(BEN, "Ben", Millis(5))
        .expect("the room has space");

    assert_eq!(outgoing[0].to, Recipients::Only(BEN));
    let ServerMessage::Welcome { room: snapshot, .. } = &outgoing[0].message else {
        panic!("the first message must be the welcome");
    };
    assert_eq!(snapshot.members.len(), 2);
    assert_eq!(outgoing[1].to, Recipients::AllExcept(BEN));
}

#[test]
fn join_gives_a_second_member_with_the_same_name_a_number() {
    let mut room = room_with_two_members();

    let outgoing = room
        .join(MemberId(3), "Ada", Millis(0))
        .expect("the room has space");

    let ServerMessage::Joined(member) = &outgoing[1].message else {
        panic!("the others must hear about the new member");
    };
    assert_eq!(member.name, "Ada 2");
}

#[test]
fn join_refuses_when_the_room_is_full() {
    let mut room = Room::new(RoomCode::from_random([1; 8]), Millis(0));
    for id in 0..limits::ROOM_MEMBERS as u64 {
        room.join(MemberId(id), "Member", Millis(0))
            .expect("the room is not full yet");
    }

    let result = room.join(MemberId(999), "Late", Millis(0));

    assert_eq!(result, Err(Refusal::Full));
}

#[test]
fn play_needs_an_item() {
    let mut room = room_with_two_members();

    let outgoing = play(&mut room, ADA, 0.0, Millis(0));

    assert!(matches!(outgoing[0].message, ServerMessage::Error { .. }));
    assert_eq!(outgoing[0].to, Recipients::Only(ADA));
}

#[test]
fn first_added_item_becomes_current_and_paused() {
    let mut room = room_with_two_members();

    let outgoing = add_file(&mut room, "movie.mkv");

    let ServerMessage::Playlist(playlist) = &outgoing[0].message else {
        panic!("the playlist must come first");
    };
    assert_eq!(playlist.current, Some(playlist.items[0].id));
    assert_eq!(playlist.items[0].title, "movie.mkv");
    let playback = last_playback(&outgoing).expect("the playback must be sent");
    assert_eq!(playback.state, PlaybackState::Paused);
}

#[test]
fn play_starts_at_once_when_nobody_is_loading() {
    let mut room = room_with_two_members();
    add_file(&mut room, "movie.mkv");
    set_status(&mut room, ADA, MemberStatus::Ready, Millis(0));
    set_status(&mut room, BEN, MemberStatus::Ready, Millis(0));

    let outgoing = play(&mut room, ADA, 30.0, Millis(1_000));

    let playback = last_playback(&outgoing).expect("the playback must be sent");
    assert_eq!(playback.state, PlaybackState::Playing);
    assert_eq!(playback.position, 30.0);
    assert_eq!(playback.at, Millis(1_000));
    assert_eq!(playback.cause, Some(Cause::Played { by: ADA }));
}

#[test]
fn play_waits_for_a_member_who_loads_and_starts_when_they_are_ready() {
    let mut room = room_with_two_members();
    add_file(&mut room, "movie.mkv");
    set_status(&mut room, ADA, MemberStatus::Ready, Millis(0));
    set_status(&mut room, BEN, MemberStatus::Loading, Millis(0));

    let waiting = play(&mut room, ADA, 0.0, Millis(1_000));
    let started = set_status(&mut room, BEN, MemberStatus::Ready, Millis(4_000));

    assert_eq!(
        last_playback(&waiting).map(|playback| playback.state),
        Some(PlaybackState::Waiting)
    );
    let playback = last_playback(&started).expect("the room must start");
    assert_eq!(playback.state, PlaybackState::Playing);
    assert_eq!(playback.position, 0.0);
    assert_eq!(playback.at, Millis(4_000));
    assert_eq!(playback.cause, Some(Cause::Ready));
}

#[test]
fn play_now_does_not_wait() {
    let mut room = room_with_two_members();
    add_file(&mut room, "movie.mkv");
    set_status(&mut room, BEN, MemberStatus::Loading, Millis(0));
    let command = PlaybackCommand::Play {
        position: 0.0,
        start: Start::Now,
    };

    let outgoing = room.handle(ADA, ClientMessage::Playback(command), Millis(0));

    assert_eq!(
        last_playback(&outgoing).map(|playback| playback.state),
        Some(PlaybackState::Playing)
    );
}

#[test]
fn a_waiting_room_starts_when_the_member_it_waits_for_leaves() {
    let mut room = room_with_two_members();
    add_file(&mut room, "movie.mkv");
    set_status(&mut room, BEN, MemberStatus::Loading, Millis(0));
    play(&mut room, ADA, 0.0, Millis(0));

    let outgoing = room.leave(BEN, Millis(2_000));

    assert_eq!(
        last_playback(&outgoing).map(|playback| playback.state),
        Some(PlaybackState::Playing)
    );
}

#[test]
fn buffering_after_being_ready_makes_the_room_wait_at_the_current_position() {
    let mut room = room_with_two_members();
    add_file(&mut room, "movie.mkv");
    set_status(&mut room, ADA, MemberStatus::Ready, Millis(0));
    set_status(&mut room, BEN, MemberStatus::Ready, Millis(0));
    play(&mut room, ADA, 10.0, Millis(0));

    let outgoing = set_status(&mut room, BEN, MemberStatus::Buffering, Millis(5_000));

    let playback = last_playback(&outgoing).expect("the room must wait");
    assert_eq!(playback.state, PlaybackState::Waiting);
    assert_eq!(playback.position, 15.0);
    assert_eq!(playback.cause, Some(Cause::Buffering { by: BEN }));
}

#[test]
fn a_late_member_who_buffers_while_catching_up_does_not_stop_the_others() {
    let mut room = room_with_two_members();
    add_file(&mut room, "movie.mkv");
    set_status(&mut room, ADA, MemberStatus::Ready, Millis(0));
    play(&mut room, ADA, 0.0, Millis(0));

    set_status(&mut room, BEN, MemberStatus::Loading, Millis(1_000));
    let outgoing = set_status(&mut room, BEN, MemberStatus::Buffering, Millis(2_000));

    assert_eq!(last_playback(&outgoing), None);
    assert_eq!(room.playback().state, PlaybackState::Playing);
}

#[test]
fn seek_keeps_playing_and_says_where_it_came_from() {
    let mut room = room_with_two_members();
    add_file(&mut room, "movie.mkv");
    play(&mut room, ADA, 0.0, Millis(0));
    let command = PlaybackCommand::Seek { position: 600.0 };

    let outgoing = room.handle(BEN, ClientMessage::Playback(command), Millis(20_000));

    let playback = last_playback(&outgoing).expect("the playback must be sent");
    assert_eq!(playback.state, PlaybackState::Playing);
    assert_eq!(playback.position, 600.0);
    assert_eq!(
        playback.cause,
        Some(Cause::Seeked {
            by: BEN,
            from: 20.0
        })
    );
}

#[test]
fn every_change_increases_the_revision() {
    let mut room = room_with_two_members();
    add_file(&mut room, "movie.mkv");
    let first = room.playback().revision;

    play(&mut room, ADA, 0.0, Millis(0));
    let pause = PlaybackCommand::Pause { position: 3.0 };
    room.handle(ADA, ClientMessage::Playback(pause), Millis(3_000));

    assert_eq!(room.playback().revision, first + 2);
}

#[test]
fn the_end_of_an_item_moves_to_the_next_and_waits_for_everyone() {
    let mut room = room_with_two_members();
    add_file(&mut room, "one.mkv");
    add_file(&mut room, "two.mkv");
    set_status(&mut room, ADA, MemberStatus::Ready, Millis(0));
    set_status(&mut room, BEN, MemberStatus::Ready, Millis(0));
    play(&mut room, ADA, 0.0, Millis(0));
    let first = room.playlist.items[0].id;
    let second = room.playlist.items[1].id;

    let outgoing = room.handle(BEN, ClientMessage::Ended { item: first }, Millis(1_200_000));
    let again = room.handle(ADA, ClientMessage::Ended { item: first }, Millis(1_200_100));

    assert_eq!(room.playlist.current, Some(second));
    let playback = last_playback(&outgoing).expect("the playback must be sent");
    assert_eq!(playback.state, PlaybackState::Waiting);
    assert_eq!(playback.position, 0.0);
    assert!(
        again.is_empty(),
        "a second report of the same end must do nothing"
    );

    set_status(&mut room, ADA, MemberStatus::Ready, Millis(1_201_000));
    let started = set_status(&mut room, BEN, MemberStatus::Ready, Millis(1_202_000));
    assert_eq!(
        last_playback(&started).map(|playback| playback.state),
        Some(PlaybackState::Playing)
    );
}

#[test]
fn the_end_of_the_last_item_pauses_at_its_end() {
    let mut room = room_with_two_members();
    add_file(&mut room, "one.mkv");
    play(&mut room, ADA, 0.0, Millis(0));
    let item = room.playlist.items[0].id;

    let outgoing = room.handle(ADA, ClientMessage::Ended { item }, Millis(1_199_900));

    let playback = last_playback(&outgoing).expect("the playback must be sent");
    assert_eq!(playback.state, PlaybackState::Paused);
    assert_eq!(playback.position, 1200.0);
}

#[test]
fn removing_the_current_item_selects_the_next() {
    let mut room = room_with_two_members();
    add_file(&mut room, "one.mkv");
    add_file(&mut room, "two.mkv");
    let first = room.playlist.items[0].id;
    let second = room.playlist.items[1].id;

    room.handle(
        ADA,
        ClientMessage::Playlist(PlaylistCommand::Remove { item: first }),
        Millis(0),
    );

    assert_eq!(room.playlist.current, Some(second));
    assert_eq!(room.playlist.items.len(), 1);
}

#[test]
fn move_puts_an_item_at_the_new_index() {
    let mut room = room_with_two_members();
    add_file(&mut room, "one.mkv");
    add_file(&mut room, "two.mkv");
    add_file(&mut room, "three.mkv");
    let third = room.playlist.items[2].id;

    room.handle(
        ADA,
        ClientMessage::Playlist(PlaylistCommand::Move {
            item: third,
            index: 0,
        }),
        Millis(0),
    );

    let titles: Vec<&str> = room
        .playlist
        .items
        .iter()
        .map(|item| item.title.as_str())
        .collect();
    assert_eq!(titles, ["three.mkv", "one.mkv", "two.mkv"]);
}

#[test]
fn adding_an_unsafe_url_is_refused() {
    let mut room = room_with_two_members();
    let command = PlaylistCommand::Add {
        source: Source::Url {
            url: "file:///etc/passwd".to_owned(),
        },
        title: String::new(),
        duration: None,
    };

    let outgoing = room.handle(ADA, ClientMessage::Playlist(command), Millis(0));

    assert!(matches!(outgoing[0].message, ServerMessage::Error { .. }));
    assert!(room.playlist.items.is_empty());
}

#[test]
fn chat_keeps_only_the_recent_history() {
    let mut room = room_with_two_members();
    for number in 0..limits::CHAT_HISTORY + 5 {
        let text = format!("message {number}");
        room.handle(ADA, ClientMessage::Chat { text }, Millis(0));
    }

    assert_eq!(room.chat.len(), limits::CHAT_HISTORY);
    assert_eq!(
        room.chat.front().map(|message| message.text.as_str()),
        Some("message 5")
    );
}

#[test]
fn messages_from_strangers_are_ignored() {
    let mut room = room_with_two_members();

    let outgoing = room.handle(
        MemberId(77),
        ClientMessage::Chat {
            text: "hi".to_owned(),
        },
        Millis(0),
    );

    assert!(outgoing.is_empty());
}
