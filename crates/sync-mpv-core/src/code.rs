//! Room codes.
//!
//! A room code has eight characters from an alphabet without the look-alikes `0`,
//! `O`, `1` and `I`. That gives 40 bits, so a code is hard to guess when the server
//! limits how often a client may try. Codes are shown in two groups of four, as in
//! `KX4M-9TQP`.

use std::fmt;

const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const LENGTH: usize = 8;

/// A valid room code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RoomCode([u8; LENGTH]);

impl RoomCode {
    /// Makes a code from random bytes.
    ///
    /// The caller provides the randomness, so that this crate stays free of system
    /// calls. Use a source meant for secrets, such as the `getrandom` crate.
    pub fn from_random(bytes: [u8; LENGTH]) -> RoomCode {
        let mut code = [0; LENGTH];
        for (slot, byte) in code.iter_mut().zip(bytes) {
            *slot = ALPHABET[usize::from(byte % 32)];
        }
        RoomCode(code)
    }

    /// Reads a code that a person typed or pasted.
    ///
    /// Case, spaces and dashes do not matter. Returns `None` if the rest is not
    /// eight characters of the alphabet.
    pub fn parse(text: &str) -> Option<RoomCode> {
        let mut code = [0; LENGTH];
        let mut count = 0;
        for character in text.chars() {
            if character == '-' || character.is_whitespace() {
                continue;
            }
            let upper = character.to_ascii_uppercase();
            if !upper.is_ascii() || !ALPHABET.contains(&(upper as u8)) {
                return None;
            }
            if count == LENGTH {
                return None;
            }
            code[count] = upper as u8;
            count += 1;
        }
        if count == LENGTH {
            Some(RoomCode(code))
        } else {
            None
        }
    }
}

impl fmt::Display for RoomCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (first, second) = self.0.split_at(LENGTH / 2);
        let first = std::str::from_utf8(first).map_err(|_| fmt::Error)?;
        let second = std::str::from_utf8(second).map_err(|_| fmt::Error)?;
        write!(formatter, "{first}-{second}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_accepts_what_display_writes() {
        let code = RoomCode::from_random([0, 31, 7, 200, 64, 3, 99, 255]);

        let text = code.to_string();

        assert_eq!(text.len(), 9);
        assert_eq!(RoomCode::parse(&text), Some(code));
    }

    #[test]
    fn parse_ignores_case_spaces_and_dashes() {
        assert_eq!(RoomCode::parse(" kx4m 9tqp "), RoomCode::parse("KX4M-9TQP"));
        assert!(RoomCode::parse("kx4m9tqp").is_some());
    }

    #[test]
    fn parse_refuses_look_alikes_and_wrong_lengths() {
        assert_eq!(RoomCode::parse("KX4M-9TQ0"), None);
        assert_eq!(RoomCode::parse("KX4M-9TQ"), None);
        assert_eq!(RoomCode::parse("KX4M-9TQPP"), None);
        assert_eq!(RoomCode::parse("KX4M-9TQÉ"), None);
    }
}
