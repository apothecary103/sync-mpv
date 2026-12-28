//! Reads server addresses, room codes and invite links that people type or paste.
//!
//! A server address can be a host name such as `watch.example.com`, a host and
//! port such as `192.168.1.20:8999`, or a URL with `http`, `https`, `ws` or `wss`.
//! Without a scheme, local names and IP addresses use plain WebSockets, and other
//! names use TLS, because public servers sit behind a proxy with a certificate.

use sync_mpv_core::code::RoomCode;

/// A server that the app can connect to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    secure: bool,
    /// The host and optional port, such as `watch.example.com` or `[::1]:8999`.
    host: String,
}

impl Server {
    /// Reads a server address.
    ///
    /// Returns `None` if no host name is left after removing the scheme and path.
    pub fn parse(text: &str) -> Option<Server> {
        let text = text.trim();
        let (secure, rest) = match text.split_once("://") {
            Some((scheme, rest)) => match scheme.to_ascii_lowercase().as_str() {
                "https" | "wss" => (Some(true), rest),
                "http" | "ws" => (Some(false), rest),
                _ => return None,
            },
            None => (None, text),
        };
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let is_host_character = |character: char| {
            character.is_ascii_alphanumeric()
                || matches!(character, '.' | '-' | ':' | '[' | ']' | '_')
        };
        if host.is_empty() || !host.chars().all(is_host_character) {
            return None;
        }
        let secure = secure.unwrap_or_else(|| !is_local(host));
        Some(Server {
            secure,
            host: host.to_ascii_lowercase(),
        })
    }

    /// Returns the WebSocket URL of the server.
    pub fn websocket_url(&self) -> String {
        let scheme = if self.secure { "wss" } else { "ws" };
        format!("{scheme}://{}/ws", self.host)
    }

    /// Returns the link that others open to join a room.
    pub fn invite_link(&self, code: &str) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        format!("{scheme}://{}/join/{code}", self.host)
    }

    /// Returns the address in the short form to show and to save.
    ///
    /// The scheme is kept only when the short form would choose another one.
    pub fn display(&self) -> String {
        if self.secure == !is_local(&self.host) {
            self.host.clone()
        } else if self.secure {
            format!("https://{}", self.host)
        } else {
            format!("http://{}", self.host)
        }
    }
}

fn is_local(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => host.rsplit_once(':').map_or(host, |(name, _port)| name),
    };
    if name == "localhost" || name.ends_with(".local") || name.ends_with(".lan") {
        return true;
    }
    name.parse::<std::net::IpAddr>().is_ok()
}

/// What a person entered in the join field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    /// The server from the link, or `None` for a bare code.
    pub server: Option<Server>,
    /// The room code.
    pub code: RoomCode,
}

impl Invite {
    /// Reads a room code, an invite link such as `https://host/join/CODE`, or an
    /// app link such as `sync-mpv://join/host/CODE`.
    pub fn parse(text: &str) -> Option<Invite> {
        let text = text.trim();
        if let Some(code) = RoomCode::parse(text) {
            return Some(Invite { server: None, code });
        }
        if let Some(rest) = text.strip_prefix("sync-mpv://join/") {
            let (host, code) = rest.trim_end_matches('/').rsplit_once('/')?;
            let host = percent_decode(host)?;
            return Some(Invite {
                server: Some(Server::parse(&host)?),
                code: RoomCode::parse(code)?,
            });
        }
        let (before, code) = text.trim_end_matches('/').rsplit_once("/join/")?;
        Some(Invite {
            server: Some(Server::parse(before)?),
            code: RoomCode::parse(code)?,
        })
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut input = text.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = char::from(input.next()?).to_digit(16)?;
            let low = char::from(input.next()?).to_digit(16)?;
            bytes.push(u8::try_from(high * 16 + low).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_public_name_uses_tls() {
        let server = Server::parse("Watch.Example.com").expect("a host name is valid");

        assert_eq!(server.websocket_url(), "wss://watch.example.com/ws");
        assert_eq!(
            server.invite_link("KX4M-9TQP"),
            "https://watch.example.com/join/KX4M-9TQP"
        );
        assert_eq!(server.display(), "watch.example.com");
    }

    #[test]
    fn local_names_and_addresses_use_plain_websockets() {
        for text in [
            "localhost:8999",
            "192.168.1.20:8999",
            "nas.local",
            "[::1]:8999",
            "10.0.0.2",
        ] {
            let server = Server::parse(text).expect("the address is valid");
            assert!(server.websocket_url().starts_with("ws://"), "{text}");
        }
    }

    #[test]
    fn an_explicit_scheme_wins() {
        let plain = Server::parse("http://watch.example.com:8999/").expect("valid");
        let secure = Server::parse("https://192.168.1.20").expect("valid");

        assert_eq!(plain.websocket_url(), "ws://watch.example.com:8999/ws");
        assert_eq!(plain.display(), "http://watch.example.com:8999");
        assert_eq!(secure.websocket_url(), "wss://192.168.1.20/ws");
    }

    #[test]
    fn invalid_servers_are_refused() {
        for text in ["", "   ", "ftp://example.com", "exa mple.com", "https://"] {
            assert_eq!(Server::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn invites_are_read_from_codes_and_links() {
        let code = RoomCode::parse("KX4M-9TQP").expect("valid code");

        let bare = Invite::parse(" kx4m9tqp ").expect("a bare code is an invite");
        let link =
            Invite::parse("https://watch.example.com/join/KX4M-9TQP").expect("an invite link");
        let app = Invite::parse("sync-mpv://join/watch.example.com%3A8443/KX4M-9TQP")
            .expect("an app link");

        assert_eq!(bare, Invite { server: None, code });
        assert_eq!(
            link.server.map(|server| server.display()),
            Some("watch.example.com".to_owned())
        );
        assert_eq!(
            app.server.map(|server| server.websocket_url()),
            Some("wss://watch.example.com:8443/ws".to_owned())
        );
        assert_eq!(app.code, code);
    }

    #[test]
    fn broken_invites_are_refused() {
        for text in [
            "hello",
            "https://example.com/join/",
            "https://example.com/join/NOPE",
            "sync-mpv://join/KX4M-9TQP",
        ] {
            assert_eq!(Invite::parse(text), None, "{text:?}");
        }
    }
}
