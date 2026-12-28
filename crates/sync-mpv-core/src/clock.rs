//! Estimates the offset between the client clock and the server clock.
//!
//! The client sends [`Ping`](crate::protocol::ClientMessage::Ping) with its own
//! time, and the server answers with its time. If the trip was symmetric, the
//! server read its clock halfway through, so
//! `offset = server_time - (sent + round_trip / 2)`.
//!
//! A trip is rarely symmetric. The error is at most half the round trip, so the
//! sample with the shortest round trip among the recent ones is the most
//! trustworthy. This is the filter that NTP uses in its simplest form.

use crate::protocol::Millis;

const SAMPLES: usize = 8;

#[derive(Clone, Copy, Debug)]
struct Sample {
    offset: f64,
    round_trip: f64,
}

/// Recent clock samples, and the best estimate from them.
#[derive(Clone, Debug, Default)]
pub struct Clock {
    samples: [Option<Sample>; SAMPLES],
    next: usize,
    rough_offset: Option<f64>,
}

impl Clock {
    /// Creates a clock without samples.
    pub fn new() -> Clock {
        Clock::default()
    }

    /// Uses a server time that came without a ping, such as the one in the welcome.
    ///
    /// The offset from it is used until the first real sample arrives.
    pub fn set_rough(&mut self, server_time: Millis, received: Millis) {
        self.rough_offset = Some(server_time.0 as f64 - received.0 as f64);
    }

    /// Adds the answer to a ping.
    ///
    /// `sent` and `received` are on the client clock, `server_time` on the server
    /// clock. A sample whose answer seems to arrive before it was sent is ignored.
    pub fn add(&mut self, sent: Millis, server_time: Millis, received: Millis) {
        if received < sent {
            return;
        }
        let round_trip = (received.0 - sent.0) as f64;
        let offset = server_time.0 as f64 - (sent.0 as f64 + round_trip / 2.0);
        self.samples[self.next] = Some(Sample { offset, round_trip });
        self.next = (self.next + 1) % SAMPLES;
    }

    fn best(&self) -> Option<Sample> {
        let mut best: Option<Sample> = None;
        for sample in self.samples.iter().flatten() {
            let is_better = match best {
                Some(current) => sample.round_trip < current.round_trip,
                None => true,
            };
            if is_better {
                best = Some(*sample);
            }
        }
        best
    }

    /// Returns how many milliseconds the server clock is ahead.
    pub fn offset(&self) -> f64 {
        match self.best() {
            Some(sample) => sample.offset,
            None => self.rough_offset.unwrap_or(0.0),
        }
    }

    /// Returns the shortest recent round trip in milliseconds, if there is a sample.
    pub fn round_trip(&self) -> Option<f64> {
        self.best().map(|sample| sample.round_trip)
    }

    /// Converts a time on the client clock to the server clock.
    pub fn to_server(&self, local: Millis) -> Millis {
        let server = local.0 as f64 + self.offset();
        Millis(server.max(0.0).round() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetric_trip_gives_the_exact_offset() {
        let mut clock = Clock::new();

        clock.add(Millis(1_000), Millis(5_050), Millis(1_100));

        assert_eq!(clock.offset(), 4_000.0);
        assert_eq!(clock.to_server(Millis(2_000)), Millis(6_000));
    }

    #[test]
    fn the_shortest_trip_wins() {
        let mut clock = Clock::new();
        clock.add(Millis(0), Millis(4_400), Millis(600));
        clock.add(Millis(1_000), Millis(5_010), Millis(1_020));
        clock.add(Millis(2_000), Millis(6_300), Millis(2_500));

        assert_eq!(clock.offset(), 4_000.0);
        assert_eq!(clock.round_trip(), Some(20.0));
    }

    #[test]
    fn old_samples_are_forgotten() {
        let mut clock = Clock::new();
        clock.add(Millis(0), Millis(1_005), Millis(10));
        for step in 1..=SAMPLES as u64 {
            let sent = step * 1_000;
            clock.add(Millis(sent), Millis(sent + 2_050), Millis(sent + 100));
        }

        assert_eq!(clock.offset(), 2_000.0);
    }

    #[test]
    fn rough_offset_is_used_until_a_sample_arrives() {
        let mut clock = Clock::new();
        clock.set_rough(Millis(10_000), Millis(9_000));

        assert_eq!(clock.offset(), 1_000.0);

        clock.add(Millis(0), Millis(510), Millis(20));
        assert_eq!(clock.offset(), 500.0);
    }

    #[test]
    fn an_answer_from_the_past_is_ignored() {
        let mut clock = Clock::new();

        clock.add(Millis(1_000), Millis(1_000), Millis(900));

        assert_eq!(clock.round_trip(), None);
    }
}
