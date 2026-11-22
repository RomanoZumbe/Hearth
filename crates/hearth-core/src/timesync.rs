//! Client side of HEP time sync (NTP-style exchanges with the server).

use std::collections::VecDeque;

/// Clock offset estimator: keeps recent samples and uses the one with the smallest round trip,
/// since it has the least queuing delay and therefore the least asymmetry error.
#[derive(Default)]
pub struct TimeSync {
    samples: VecDeque<(i64, i64)>, // (rtt, offset)
}

impl TimeSync {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one exchange (t1 sent, t2 server received, t3 server sent, t4 received) and returns
    /// the best (round trip, offset) so far, in ns. Offset = server clock − local clock.
    pub fn add(&mut self, t1: i64, t2: i64, t3: i64, t4: i64) -> Option<(i64, i64)> {
        let rtt = (t4 - t1) - (t3 - t2);
        let offset = ((t2 - t1) + (t3 - t4)) / 2;
        if rtt < 0 {
            return None;
        }
        self.samples.push_back((rtt, offset));
        while self.samples.len() > 30 {
            self.samples.pop_front();
        }
        self.samples.iter().min_by_key(|s| s.0).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_fastest_exchange() {
        let mut ts = TimeSync::new();
        // Server 1 ms ahead; first exchange has 10 ms of one-way queuing, second is clean.
        assert_eq!(ts.add(0, 11_000_000, 11_000_000, 12_000_000), Some((12_000_000, 5_000_000)));
        assert_eq!(ts.add(100_000_000, 101_500_000, 101_500_000, 101_000_000), Some((1_000_000, 1_000_000)));
        assert_eq!(ts.add(0, 0, 10, 5), None, "negative round trip ignored");
    }
}
