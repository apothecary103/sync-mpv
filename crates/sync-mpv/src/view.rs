//! Turns the state of a session into the rows that the user interface shows.

use slint::SharedString;
use sync_mpv_core::protocol::{MemberStatus, Millis, PlaybackState, Source};
use sync_mpv_core::session::{Session, format_position};

use crate::{ChatRow, ItemRow, MemberRow, NowPlaying};

/// How far, in seconds, the length of a member's file may differ before the app
/// warns. Containers round lengths differently, so a small gap is normal.
const LENGTH_TOLERANCE: f64 = 2.5;

/// What the controller knows about the local player beyond the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerProblem {
    /// Nothing is wrong.
    None,
    /// The user has to choose the file.
    FileMissing,
    /// mpv was closed and can be opened again.
    Closed,
}

/// Returns the members, with the local member first.
pub fn members(session: &Session) -> Vec<MemberRow> {
    let duration = session
        .playlist()
        .current_item()
        .and_then(|item| item.duration);
    let mut rows = Vec::new();
    for member in session.members() {
        let you = member.id == session.you();
        let (status, kind) = match member.status {
            MemberStatus::Idle => ("No video", 0),
            MemberStatus::Loading => ("Loading", 1),
            MemberStatus::Ready => ("Ready", 2),
            MemberStatus::Buffering => ("Buffering", 3),
        };
        let theirs = member.media.as_ref().and_then(|media| media.duration);
        let note = match (duration, theirs) {
            (Some(expected), Some(theirs)) if (expected - theirs).abs() > LENGTH_TOLERANCE => {
                format!("Different file: {} long", format_position(theirs))
            }
            _ => String::new(),
        };
        let row = MemberRow {
            name: SharedString::from(member.name.as_str()),
            letter: SharedString::from(first_letter(&member.name)),
            status: SharedString::from(status),
            kind,
            you,
            note: SharedString::from(note),
        };
        if you {
            rows.insert(0, row);
        } else {
            rows.push(row);
        }
    }
    rows
}

fn first_letter(name: &str) -> String {
    name.chars()
        .next()
        .map(|letter| letter.to_uppercase().collect())
        .unwrap_or_default()
}

/// Returns the playlist.
pub fn items(session: &Session) -> Vec<ItemRow> {
    let playlist = session.playlist();
    let mut rows = Vec::new();
    for item in &playlist.items {
        let kind = match &item.source {
            Source::Url { url } => host_of(url),
            Source::File { .. } => "File".to_owned(),
        };
        let detail = match item.duration {
            Some(duration) => format!("{kind} · {}", format_position(duration)),
            None => kind,
        };
        rows.push(ItemRow {
            id: i32::try_from(item.id.0).unwrap_or(i32::MAX),
            title: SharedString::from(item.title.as_str()),
            detail: SharedString::from(detail),
            current: playlist.current == Some(item.id),
        });
    }
    rows
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.trim_start_matches("www.").to_owned()
}

/// Returns the chat messages.
pub fn messages(session: &Session) -> Vec<ChatRow> {
    let mut rows = Vec::new();
    for message in session.chat() {
        rows.push(ChatRow {
            name: SharedString::from(message.name.as_str()),
            text: SharedString::from(message.text.as_str()),
            you: message.from == session.you(),
        });
    }
    rows
}

/// Returns the panel at the top of the room.
///
/// `local_duration` is the length that mpv reports. It is used when the item has
/// no length of its own, such as a file that another member added.
pub fn now_playing(
    session: &Session,
    problem: PlayerProblem,
    local_duration: Option<f64>,
    now: Millis,
) -> NowPlaying {
    let Some(item) = session.playlist().current_item() else {
        return NowPlaying::default();
    };
    let playback = session.playback();
    let position = session.position(now);
    let waiting_for = session.waiting_for();
    let state = match playback.state {
        PlaybackState::Playing => "Playing".to_owned(),
        PlaybackState::Paused => "Paused".to_owned(),
        PlaybackState::Waiting if waiting_for.is_empty() => "Starting".to_owned(),
        PlaybackState::Waiting => format!("Waiting for {}", join_names(&waiting_for)),
    };
    let (missing, missing_action) = match problem {
        PlayerProblem::None => (String::new(), ""),
        PlayerProblem::FileMissing => (
            format!("Choose your copy of {} to watch along.", item.title),
            "Choose file",
        ),
        PlayerProblem::Closed => (
            "mpv is closed. The room goes on without you.".to_owned(),
            "Open again",
        ),
    };
    let (duration, progress) = match item.duration.or(local_duration) {
        Some(duration) => (
            format_position(duration),
            (position / duration).clamp(0.0, 1.0) as f32,
        ),
        None => (String::new(), 0.0),
    };
    NowPlaying {
        has_item: true,
        title: SharedString::from(item.title.as_str()),
        state: SharedString::from(state),
        position: SharedString::from(format_position(position)),
        duration: SharedString::from(duration),
        progress,
        playing: playback.state == PlaybackState::Playing,
        waiting: playback.state == PlaybackState::Waiting,
        missing: SharedString::from(missing),
        missing_action: SharedString::from(missing_action),
    }
}

/// Joins names as "Ada", "Ada and Ben" or "Ada, Ben and 2 others".
fn join_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [first, second, rest @ ..] => {
            let others = if rest.len() == 1 {
                "1 other".to_owned()
            } else {
                format!("{} others", rest.len())
            };
            format!("{first}, {second} and {others}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sync_mpv_core::protocol::{
        Item, ItemId, LocalMedia, Member, MemberId, Playback, Playlist, RoomSnapshot,
    };

    fn session(state: PlaybackState, members: Vec<Member>) -> Session {
        let room = RoomSnapshot {
            code: "KX4M-9TQP".to_owned(),
            members,
            playlist: Playlist {
                items: vec![
                    Item {
                        id: ItemId(1),
                        source: Source::Url {
                            url: "https://www.youtube.com/watch?v=x".to_owned(),
                        },
                        title: "Trailer".to_owned(),
                        duration: Some(600.0),
                    },
                    Item {
                        id: ItemId(2),
                        source: Source::File {
                            name: "b.mkv".to_owned(),
                            size: None,
                        },
                        title: "b.mkv".to_owned(),
                        duration: None,
                    },
                ],
                current: Some(ItemId(1)),
            },
            playback: Playback {
                state,
                position: 150.0,
                at: Millis(0),
                revision: 1,
                cause: None,
            },
            chat: Vec::new(),
        };
        Session::new(MemberId(2), room, Millis(0), Millis(0)).0
    }

    fn member(id: u64, name: &str, status: MemberStatus, duration: Option<f64>) -> Member {
        Member {
            id: MemberId(id),
            name: name.to_owned(),
            status,
            media: duration.map(|duration| LocalMedia {
                name: "x".to_owned(),
                duration: Some(duration),
            }),
        }
    }

    #[test]
    fn you_come_first_and_a_different_length_is_noted() {
        let members = vec![
            member(1, "ada", MemberStatus::Ready, Some(540.0)),
            member(2, "Ben", MemberStatus::Ready, Some(601.0)),
        ];

        let rows = members_rows(&session(PlaybackState::Paused, members));

        assert_eq!(rows[0].name, "Ben");
        assert!(rows[0].you);
        assert_eq!(rows[0].note, "");
        assert_eq!(rows[1].letter, "A");
        assert_eq!(rows[1].note, "Different file: 9:00 long");
    }

    fn members_rows(session: &Session) -> Vec<MemberRow> {
        members(session)
    }

    #[test]
    fn items_show_where_they_come_from() {
        let rows = items(&session(PlaybackState::Paused, Vec::new()));

        assert_eq!(rows[0].detail, "youtube.com · 10:00");
        assert!(rows[0].current);
        assert_eq!(rows[1].detail, "File");
    }

    #[test]
    fn waiting_names_who_the_room_waits_for() {
        let members = vec![
            member(1, "Ada", MemberStatus::Loading, None),
            member(3, "Cy", MemberStatus::Buffering, None),
            member(2, "Ben", MemberStatus::Ready, None),
        ];

        let now = now_playing(
            &session(PlaybackState::Waiting, members),
            PlayerProblem::None,
            None,
            Millis(0),
        );

        assert_eq!(now.state, "Waiting for Ada and Cy");
        assert!(now.waiting);
        assert_eq!(now.position, "2:30");
        assert_eq!(now.progress, 0.25);
    }

    #[test]
    fn join_names_counts_the_rest() {
        assert_eq!(join_names(&["A", "B", "C", "D"]), "A, B and 2 others");
        assert_eq!(join_names(&["A", "B", "C"]), "A, B and 1 other");
    }
}
