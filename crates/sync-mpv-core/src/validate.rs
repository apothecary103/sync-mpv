//! Checks for untrusted input.
//!
//! Each function returns the cleaned value, or `None` if the input is not
//! acceptable.

use crate::limits;
use crate::protocol::{LocalMedia, Source};

/// The longest position or duration that is accepted: about four months.
const LONGEST_SECONDS: f64 = 1.0e7;

pub(crate) fn name(text: &str) -> Option<&str> {
    let text = text.trim();
    let length = text.chars().count();
    if length == 0 || length > limits::NAME_LENGTH || text.chars().any(char::is_control) {
        return None;
    }
    Some(text)
}

pub(crate) fn chat(text: &str) -> Option<&str> {
    let text = text.trim();
    let length = text.chars().count();
    if length == 0 || length > limits::CHAT_LENGTH {
        return None;
    }
    let has_bad_control = text
        .chars()
        .any(|character| character.is_control() && character != '\n');
    if has_bad_control {
        return None;
    }
    Some(text)
}

pub(crate) fn position(position: f64, duration: Option<f64>) -> Option<f64> {
    if !position.is_finite() || position < 0.0 || position > LONGEST_SECONDS {
        return None;
    }
    match duration {
        Some(duration) => Some(position.min(duration)),
        None => Some(position),
    }
}

pub(crate) fn duration(duration: f64) -> Option<f64> {
    if duration.is_finite() && duration > 0.0 && duration <= LONGEST_SECONDS {
        Some(duration)
    } else {
        None
    }
}

/// Accepts `http` and `https` URLs and bare file names.
///
/// mpv understands many other schemes, such as `file://`, `lavfi://` and `av://`,
/// and paths with folders. A member could use those to make the player of another
/// member read local files or run filters, so they are refused.
pub(crate) fn source(source: Source) -> Option<Source> {
    match source {
        Source::Url { url } => {
            let url = url.trim();
            let lower = url.to_ascii_lowercase();
            let has_scheme = lower.starts_with("https://") || lower.starts_with("http://");
            let is_plain = url
                .chars()
                .all(|character| !character.is_control() && !character.is_whitespace());
            if !has_scheme || !is_plain || url.len() > limits::TEXT_LENGTH {
                return None;
            }
            Some(Source::Url {
                url: url.to_owned(),
            })
        }
        Source::File { name, size } => {
            let is_bare = !name.contains(['/', '\\']) && name != "." && name != "..";
            let is_plain = !name.chars().any(char::is_control);
            if name.is_empty() || !is_bare || !is_plain || name.len() > limits::TEXT_LENGTH {
                return None;
            }
            Some(Source::File { name, size })
        }
    }
}

/// Returns a clean title, or a title made from the source if the given one is empty.
pub(crate) fn title(title: &str, source: &Source) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .take(limits::TEXT_LENGTH)
        .collect();
    if !cleaned.is_empty() {
        return cleaned;
    }
    match source {
        Source::Url { url } => url.clone(),
        Source::File { name, .. } => name.clone(),
    }
}

pub(crate) fn local_media(media: LocalMedia) -> Option<LocalMedia> {
    let name: String = media
        .name
        .chars()
        .filter(|character| !character.is_control())
        .take(limits::TEXT_LENGTH)
        .collect();
    Some(LocalMedia {
        name,
        duration: media.duration.and_then(duration),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_refuses_schemes_that_reach_local_files() {
        let refused = [
            "file:///etc/passwd",
            "lavfi://sine",
            "av://v4l2:/dev/video0",
            "edl://a;b",
            "javascript:x",
        ];
        for url in refused {
            let source = Source::Url {
                url: url.to_owned(),
            };
            assert_eq!(super::source(source), None, "{url} must be refused");
        }
    }

    #[test]
    fn source_accepts_web_links() {
        let source = Source::Url {
            url: " https://example.com/a.mkv ".to_owned(),
        };

        let accepted = super::source(source);

        assert_eq!(
            accepted,
            Some(Source::Url {
                url: "https://example.com/a.mkv".to_owned()
            })
        );
    }

    #[test]
    fn source_refuses_file_names_with_folders() {
        for name in ["../secret.mkv", "/home/a.mkv", "C:\\a.mkv", "..", ""] {
            let source = Source::File {
                name: name.to_owned(),
                size: None,
            };
            assert_eq!(super::source(source), None, "{name:?} must be refused");
        }
    }

    #[test]
    fn position_is_clamped_to_the_duration() {
        assert_eq!(position(130.0, Some(120.0)), Some(120.0));
        assert_eq!(position(-1.0, None), None);
        assert_eq!(position(f64::NAN, None), None);
    }

    #[test]
    fn name_refuses_empty_long_and_control_text() {
        assert_eq!(name("  Ada "), Some("Ada"));
        assert_eq!(name("   "), None);
        assert_eq!(name(&"x".repeat(33)), None);
        assert_eq!(name("A\u{7}da"), None);
    }
}
