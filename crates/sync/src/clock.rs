//! A hybrid logical clock: wall time where devices agree, a counter where
//! they do not, and the device as the last word.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A device may run this far ahead of the one that judges it. A stamp from
/// further in the future is refused: accepted, it would win against every
/// honest edit until real time caught up.
pub const MAX_DRIFT_MILLIS: u64 = 5 * 60 * 1000;

/// When an edit was made. Stamps are totally ordered, and no two edits
/// share one: the device that made the edit is part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stamp {
    /// Milliseconds since 1970, as far as the device knew.
    pub millis: u64,
    /// Tells edits of the same millisecond apart, and keeps the order when
    /// a device's wall clock steps back.
    pub counter: u32,
    /// The device that made the edit.
    pub device: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("this is not a stamp")]
pub struct StampError;

/// Written so that the order of the texts is the order of the stamps.
impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:012x}-{:08x}-{:016x}",
            self.millis, self.counter, self.device
        )
    }
}

impl FromStr for Stamp {
    type Err = StampError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split('-');
        let mut part = |digits: usize| {
            let part = parts
                .next()
                .filter(|p| p.len() == digits && p.bytes().all(|b| b.is_ascii_hexdigit()));
            part.and_then(|p| u64::from_str_radix(p, 16).ok())
                .ok_or(StampError)
        };
        let stamp = Stamp {
            millis: part(12)?,
            counter: part(8)? as u32,
            device: part(16)?,
        };
        if parts.next().is_some() {
            return Err(StampError);
        }
        Ok(stamp)
    }
}

impl Serialize for Stamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Stamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClockError {
    #[error("the stamp is from too far in the future")]
    TooFarAhead,
}

/// A device's clock. Its stamps only ever grow, also past every stamp the
/// device has seen from others.
#[derive(Debug, Clone)]
pub struct Clock {
    last: Stamp,
}

impl Clock {
    pub fn new(device: u64) -> Self {
        Self {
            last: Stamp {
                millis: 0,
                counter: 0,
                device,
            },
        }
    }

    /// Continues where the device left off, with the last stamp it made or
    /// saw.
    pub fn resume(device: u64, last: Stamp) -> Self {
        Self {
            last: Stamp { device, ..last },
        }
    }

    pub fn device(&self) -> u64 {
        self.last.device
    }

    /// The stamp for an edit made now.
    pub fn tick(&mut self, now_millis: u64) -> Stamp {
        if now_millis > self.last.millis {
            self.last.millis = now_millis;
            self.last.counter = 0;
        } else if self.last.counter == u32::MAX {
            // Four thousand million edits in one millisecond: borrow the next.
            self.last.millis += 1;
            self.last.counter = 0;
        } else {
            self.last.counter += 1;
        }
        self.last
    }

    /// Takes note of a stamp from another device, so that what this device
    /// does next is later than what it has seen.
    pub fn observe(&mut self, seen: Stamp, now_millis: u64) -> Result<(), ClockError> {
        if seen.millis > now_millis.saturating_add(MAX_DRIFT_MILLIS) {
            return Err(ClockError::TooFarAhead);
        }
        if (seen.millis, seen.counter) > (self.last.millis, self.last.counter) {
            self.last.millis = seen.millis;
            self.last.counter = seen.counter;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_grow_even_when_the_wall_clock_does_not() {
        let mut clock = Clock::new(7);
        let a = clock.tick(1_000);
        let b = clock.tick(1_000);
        let c = clock.tick(900);
        let d = clock.tick(1_001);
        assert!(a < b && b < c && c < d);
        assert_eq!(
            d,
            Stamp {
                millis: 1_001,
                counter: 0,
                device: 7
            }
        );
    }

    #[test]
    fn what_was_seen_is_in_the_past() {
        let mut clock = Clock::new(1);
        let seen = Stamp {
            millis: 5_000,
            counter: 3,
            device: 2,
        };
        clock.observe(seen, 4_000).unwrap();
        assert!(clock.tick(4_000) > seen);
    }

    #[test]
    fn a_stamp_from_the_far_future_is_refused() {
        let mut clock = Clock::new(1);
        let seen = Stamp {
            millis: 1_000 + MAX_DRIFT_MILLIS + 1,
            counter: 0,
            device: 2,
        };
        assert_eq!(clock.observe(seen, 1_000), Err(ClockError::TooFarAhead));
        assert_eq!(clock.tick(1_000).millis, 1_000);
    }

    #[test]
    fn the_text_of_a_stamp_sorts_like_the_stamp() {
        let small = Stamp {
            millis: 255,
            counter: 9,
            device: u64::MAX,
        };
        let large = Stamp {
            millis: 256,
            counter: 0,
            device: 0,
        };
        assert!(small.to_string() < large.to_string());
        assert_eq!(small.to_string().parse::<Stamp>().unwrap(), small);
        for wrong in [
            "",
            "1-2-3",
            "zzzzzzzzzzzz-00000000-0000000000000000",
            "0000000000ff-00000009-ffffffffffffffff-00",
        ] {
            assert_eq!(wrong.parse::<Stamp>(), Err(StampError), "{wrong}");
        }
    }
}
