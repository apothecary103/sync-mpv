//! The web pages of the server: a start page and the invite page.
//!
//! Invite links look like `https://example.com/join/KX4M-9TQP`. The invite page
//! opens the app with a `sync-mpv://` link, and explains how to get the app if it
//! is not installed.

use axum::http::HeaderMap;
use sync_mpv_core::code::RoomCode;

const STYLE: &str = include_str!("page.css");

/// Where the pages send people who need the app.
#[derive(Clone, Copy, Debug)]
pub struct Links<'a> {
    /// The host that the client used to reach the server.
    pub host: &'a str,
    /// A page to download the app from, if the operator set one.
    pub download: Option<&'a str>,
}

/// Returns the start page.
pub fn home(links: Links<'_>) -> String {
    let host = links.host;
    let body = format!(
        "<p class=\"overline\">sync-mpv server</p>\
         <h1>Watch together, each in your own mpv</h1>\
         <p>This server keeps rooms for sync-mpv. Open the app, enter this address as the server, and create a room.</p>\
         <div class=\"field\"><span>Server</span><code>{host}</code></div>\
         {download}",
        host = escape(host),
        download = download_button(links.download),
    );
    page("sync-mpv", &body)
}

/// Returns the invite page for a room code, or `None` if the code is not valid.
pub fn invite(links: Links<'_>, code: &str) -> Option<String> {
    let code = RoomCode::parse(code)?;
    let host = links.host;
    let app_link = format!("sync-mpv://join/{}/{code}", percent_encode(host));
    let body = format!(
        "<p class=\"overline\">You are invited</p>\
         <h1>Join room {code}</h1>\
         <p>Open the invite in sync-mpv. The app asks for your name and connects you to the room.</p>\
         <a class=\"button filled\" href=\"{app_link}\">Open in sync-mpv</a>\
         <h2>No app yet?</h2>\
         <p>Install sync-mpv and mpv, then open this page again. You can also join by hand with these details:</p>\
         <div class=\"field\"><span>Server</span><code>{host}</code></div>\
         <div class=\"field\"><span>Room code</span><code>{code}</code></div>\
         {download}",
        app_link = escape(&app_link),
        host = escape(host),
        download = download_button(links.download),
    );
    Some(page(&format!("Join room {code}"), &body))
}

fn download_button(download: Option<&str>) -> String {
    match download {
        Some(url) => format!(
            "<a class=\"button tonal\" href=\"{}\">Get the app</a>",
            escape(url)
        ),
        None => String::new(),
    }
}

fn page(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\
         <html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"color-scheme\" content=\"light dark\">\
         <title>{title}</title><style>{STYLE}</style></head>\
         <body><main class=\"card\">{body}</main></body></html>",
        title = escape(title),
    )
}

/// Returns the host that the client used to reach the server.
///
/// The headers come from the client, so only characters that can appear in a host
/// name and port are kept. `X-Forwarded-Host` is read only behind a trusted proxy.
pub fn host(headers: &HeaderMap, trust_proxy: bool) -> String {
    let forwarded = if trust_proxy {
        headers.get("x-forwarded-host")
    } else {
        None
    };
    let header = forwarded.or_else(|| headers.get("host"));
    let text = header.and_then(|value| value.to_str().ok()).unwrap_or("");
    let is_host_character = |character: char| {
        character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | ':' | '[' | ']')
    };
    let cleaned: String = text
        .chars()
        .take_while(|character| is_host_character(*character))
        .take(255)
        .collect();
    if cleaned.is_empty() {
        "localhost".to_owned()
    } else {
        cleaned
    }
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn invite_links_to_the_app_with_the_host_and_code() {
        let mut headers = HeaderMap::new();
        headers.insert("host", HeaderValue::from_static("watch.example.com:8443"));

        let host = host(&headers, false);
        let links = Links {
            host: &host,
            download: None,
        };

        let page = invite(links, "kx4m9tqp").expect("the code is valid");

        assert!(page.contains("sync-mpv://join/watch.example.com%3A8443/KX4M-9TQP"));
        assert!(page.contains("Join room KX4M-9TQP"));
    }

    #[test]
    fn invite_refuses_an_invalid_code() {
        let links = Links {
            host: "localhost",
            download: None,
        };

        assert_eq!(invite(links, "nope"), None);
    }

    #[test]
    fn forwarded_host_is_read_only_behind_a_trusted_proxy() {
        let mut headers = HeaderMap::new();
        headers.insert("host", HeaderValue::from_static("127.0.0.1:8999"));
        headers.insert(
            "x-forwarded-host",
            HeaderValue::from_static("watch.example.com"),
        );

        assert_eq!(host(&headers, false), "127.0.0.1:8999");
        assert_eq!(host(&headers, true), "watch.example.com");
    }

    #[test]
    fn host_drops_everything_after_an_unexpected_character() {
        let mut headers = HeaderMap::new();
        headers.insert("host", HeaderValue::from_static("evil.example\"><script>"));

        assert_eq!(host(&headers, false), "evil.example");
    }
}
