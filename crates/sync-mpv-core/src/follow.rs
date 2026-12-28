//! Keeps a player close to the shared position.
//!
//! Small differences are corrected by playing a little faster or slower. mpv
//! keeps the pitch at other speeds, so a change of a few percent is hard to
//! hear. Large differences are corrected by a seek, which is visible but fast.
//!
//! Correction starts when the player is [`START`] seconds off and continues until
//! it is within [`STOP`] seconds. The gap between the two keeps the speed from
//! changing back and forth.

/// The difference in seconds at which the follower seeks.
pub const SEEK: f64 = 1.0;

/// The difference in seconds at which a speed correction starts.
pub const START: f64 = 0.08;

/// The difference in seconds at which a speed correction ends.
pub const STOP: f64 = 0.02;

/// The largest change of speed, as a fraction of normal speed.
pub const MAX_SPEED_CHANGE: f64 = 0.05;

/// What the player should do to catch up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Correction {
    /// Nothing changes.
    None,
    /// Jump to this position. Call [`Follower::reset`] when you do.
    Seek(f64),
    /// Play at this speed, where `1.0` is normal.
    Speed(f64),
}

/// Remembers the speed it set, so that it changes the speed only when needed.
#[derive(Clone, Debug)]
pub struct Follower {
    speed: f64,
}

impl Default for Follower {
    fn default() -> Follower {
        Follower { speed: 1.0 }
    }
}

impl Follower {
    /// Creates a follower that assumes normal speed.
    pub fn new() -> Follower {
        Follower::default()
    }

    /// Returns the speed that the follower set last.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Forgets any correction, for example after a pause or a seek.
    ///
    /// Returns [`Correction::Speed`] with `1.0` if the speed was changed before.
    pub fn reset(&mut self) -> Correction {
        if self.speed == 1.0 {
            return Correction::None;
        }
        self.speed = 1.0;
        Correction::Speed(1.0)
    }

    /// Compares the player with the shared position and returns a correction.
    ///
    /// Both positions are in seconds and must be for the same moment.
    pub fn correct(&mut self, expected: f64, actual: f64) -> Correction {
        let ahead = actual - expected;
        let distance = ahead.abs();

        if distance >= SEEK {
            // The speed stays as it is. The caller calls `reset` when it seeks, so
            // that it also tells the player to return to normal speed.
            return Correction::Seek(expected);
        }

        let correcting = self.speed != 1.0;
        let wanted = if distance >= START || (correcting && distance > STOP) {
            // About a fifth of the difference per second, at least one percent.
            let change = (distance * 0.2).clamp(0.01, MAX_SPEED_CHANGE);
            if ahead > 0.0 {
                1.0 - change
            } else {
                1.0 + change
            }
        } else {
            1.0
        };
        let wanted = (wanted * 1000.0).round() / 1000.0;

        if wanted == self.speed {
            return Correction::None;
        }
        self.speed = wanted;
        Correction::Speed(wanted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_close_player_is_left_alone() {
        let mut follower = Follower::new();

        assert_eq!(follower.correct(10.0, 10.05), Correction::None);
    }

    #[test]
    fn a_player_behind_plays_faster_and_one_ahead_slower() {
        let mut behind = Follower::new();
        let mut ahead = Follower::new();

        assert_eq!(behind.correct(10.0, 9.8), Correction::Speed(1.04));
        assert_eq!(ahead.correct(10.0, 10.5), Correction::Speed(0.95));
    }

    #[test]
    fn a_far_player_seeks() {
        let mut follower = Follower::new();
        follower.correct(10.0, 10.5);

        assert_eq!(follower.correct(10.0, 12.0), Correction::Seek(10.0));
        assert_eq!(follower.reset(), Correction::Speed(1.0));
    }

    #[test]
    fn correction_continues_until_the_stop_distance() {
        let mut follower = Follower::new();

        assert_eq!(follower.correct(10.0, 10.1), Correction::Speed(0.98));
        assert_eq!(follower.correct(20.0, 20.05), Correction::Speed(0.99));
        assert_eq!(follower.correct(25.0, 25.03), Correction::None);
        assert_eq!(follower.correct(30.0, 30.01), Correction::Speed(1.0));
    }

    #[test]
    fn reset_restores_normal_speed_once() {
        let mut follower = Follower::new();
        follower.correct(10.0, 10.3);

        assert_eq!(follower.reset(), Correction::Speed(1.0));
        assert_eq!(follower.reset(), Correction::None);
    }
}
