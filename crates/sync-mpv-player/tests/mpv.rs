//! Runs a real mpv without a window or sound.
//!
//! These tests need mpv in `PATH` and a video file. Run them with
//! `SYNC_MPV_TEST_VIDEO=/path/to/video.mkv cargo test -p sync-mpv-player -- --ignored`.
//! A 30 second video works. You can make one with mpv itself:
//! `mpv --no-config av://lavfi:testsrc=duration=30 --o=test.mkv --ovc=mpeg4`.

use std::time::Duration;

use sync_mpv_player::{Event, Launch, Player};
use tokio::sync::mpsc;
use tokio::time::timeout;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn headless() -> Launch {
    Launch {
        arguments: vec![
            "--no-config".into(),
            "--vo=null".into(),
            "--ao=null".into(),
            "--force-window=no".into(),
        ],
        ..Launch::default()
    }
}

fn video() -> Result<String, Box<dyn std::error::Error>> {
    Ok(std::env::var("SYNC_MPV_TEST_VIDEO")
        .map_err(|_| "set SYNC_MPV_TEST_VIDEO to a video file")?)
}

async fn next_event(
    events: &mut mpsc::Receiver<Event>,
    wanted: impl Fn(&Event) -> bool,
) -> Result<Event, Box<dyn std::error::Error>> {
    loop {
        let event = timeout(Duration::from_secs(10), events.recv())
            .await?
            .ok_or("mpv sent no more events")?;
        if wanted(&event) {
            return Ok(event);
        }
    }
}

#[tokio::test]
#[ignore = "needs mpv and SYNC_MPV_TEST_VIDEO"]
async fn opens_seeks_and_tells_own_seeks_from_loading() -> TestResult {
    let (player, mut events) = Player::launch(&headless()).await?;

    player.open(&video()?).await?;
    next_event(&mut events, |event| *event == Event::Loaded).await?;
    let (title, duration) = player.media().await?;
    assert!(title.ends_with(".mkv"), "{title}");
    assert!(duration.is_some_and(|duration| duration > 20.0));

    player.seek(12.5).await?;
    next_event(&mut events, |event| *event == Event::Seeked).await?;
    let position = player.position().await?.ok_or("a file is loaded")?;
    assert!((position - 12.5).abs() < 0.05, "{position}");

    player.set_pause(false).await?;
    next_event(&mut events, |event| *event == Event::Pause(false)).await?;
    player.set_speed(1.05).await?;
    player
        .show_text("Ada: ${path} stays $literal", 1000)
        .await?;

    player.seek(29.5).await?;
    next_event(&mut events, |event| *event == Event::Ended).await?;

    player.quit().await?;
    next_event(&mut events, |event| *event == Event::Closed).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "needs mpv"]
async fn a_missing_file_fails_to_load() -> TestResult {
    let (player, mut events) = Player::launch(&headless()).await?;

    player.open("/nonexistent/sync-mpv-test.mkv").await?;

    let failed = next_event(&mut events, |event| {
        matches!(event, Event::LoadFailed { .. })
    })
    .await?;
    assert!(matches!(failed, Event::LoadFailed { .. }));
    player.quit().await?;
    Ok(())
}
