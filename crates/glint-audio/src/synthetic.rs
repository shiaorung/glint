//! A synthetic audio device for tests and `glint doctor --self-test`: a click at
//! every `period` of the service clock after `start`, delivered in blocks stamped as
//! a real device would, from a device clock that may run fast or slow. Because the
//! clicks fall on known service-clock times, a saved clip shows whether its audio
//! lines up with its video, and stays lined up, sample by sample.

use std::sync::Arc;
use std::time::Duration;

use glint_core::audio::{CHANNELS, RATE};
use glint_core::clock::{Clock, Timestamp};

use crate::{AudioError, AudioSource, Block};

/// The click's level: loud enough to find, below full scale.
pub const CLICK: f32 = 0.5;

/// Behind by more than this, the PC was asleep and nothing was captured: the device
/// goes on from now. A test's fast clock never leaves a thread this far behind.
const ASLEEP: Duration = Duration::from_secs(3600);

/// The synthetic device.
pub struct SyntheticAudio {
    clock: Arc<dyn Clock>,
    start: Timestamp,
    period: Duration,
    /// Device frames per service-clock second.
    device_rate: f64,
    block: usize,
    next: u64,
    name: String,
}

impl SyntheticAudio {
    /// A device whose frame 0 is captured at `start`, clicking every `period` from
    /// `start` on, with its clock `ppm` parts per million fast (negative: slow), in
    /// 10 ms blocks.
    pub fn new(
        name: &str,
        clock: Arc<dyn Clock>,
        start: Timestamp,
        period: Duration,
        ppm: f64,
    ) -> Self {
        Self {
            clock,
            start,
            period,
            device_rate: f64::from(RATE) * (1.0 + ppm * 1e-6),
            block: RATE as usize / 100,
            next: 0,
            name: name.to_owned(),
        }
    }

    /// When device frame `frame` was captured, on the service clock.
    fn time_of(&self, frame: u64) -> Timestamp {
        let nanos = (frame as f64 * 1e9 / self.device_rate).round() as u64;
        self.start + Duration::from_nanos(nanos)
    }
}

impl AudioSource for SyntheticAudio {
    fn describe(&self) -> String {
        self.name.clone()
    }

    fn read(&mut self, wait: Duration) -> Result<Vec<Block>, AudioError> {
        let now = self.clock.now();
        let mut out = Vec::new();
        let period = self.period.as_nanos().max(1);
        if now.saturating_since(self.time_of(self.next)) > ASLEEP {
            let awake = now.saturating_since(self.start).as_secs_f64() * self.device_rate;
            self.next = awake as u64 / self.block as u64 * self.block as u64;
        }
        loop {
            let end = self.next + self.block as u64;
            // A block is ready once its last frame has been captured.
            if self.time_of(end) > now {
                break;
            }
            let time = self.time_of(self.next);
            let mut samples = vec![0.0f32; self.block * CHANNELS];
            for (i, frame) in samples.chunks_mut(CHANNELS).enumerate() {
                let f = self.next + i as u64;
                // A click on the first frame at or after each period boundary.
                let at = |f: u64| self.time_of(f).saturating_since(self.start).as_nanos() / period;
                let crossed = f == 0 || at(f) != at(f - 1);
                if crossed {
                    frame.fill(CLICK);
                }
            }
            out.push(Block { time, samples });
            self.next = end;
        }
        if out.is_empty() && !wait.is_zero() {
            // A real device blocks for its next period; a synthetic one need not.
            std::thread::yield_now();
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{CLICK, SyntheticAudio};
    use crate::AudioSource;
    use glint_core::audio::{CHANNELS, RATE};
    use glint_core::clock::{FakeClock, Timestamp};
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn delivers_what_the_clock_allows_with_clicks_on_the_period() {
        let clock = FakeClock::new();
        let start = Timestamp::from_nanos(5_000_000_000);
        clock.set(start);
        let mut source = SyntheticAudio::new(
            "test",
            Arc::new(clock.clone()),
            start,
            Duration::from_secs(1),
            0.0,
        );
        assert!(source.read(Duration::ZERO).unwrap().is_empty());
        clock.advance(Duration::from_millis(2005));
        let blocks = source.read(Duration::ZERO).unwrap();
        assert_eq!(blocks.len(), 200, "two seconds of 10 ms blocks");
        assert_eq!(blocks[100].time, start + Duration::from_secs(1));
        let samples: Vec<f32> = blocks.iter().flat_map(|b| b.samples.clone()).collect();
        let clicks: Vec<usize> = samples
            .chunks(CHANNELS)
            .enumerate()
            .filter(|(_, f)| f[0] == CLICK)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(clicks, [0, RATE as usize]);
    }

    #[test]
    fn delivers_nothing_from_a_night_asleep() {
        let clock = FakeClock::new();
        let start = Timestamp::from_nanos(5_000_000_000);
        clock.set(start);
        let mut source = SyntheticAudio::new(
            "test",
            Arc::new(clock.clone()),
            start,
            Duration::from_secs(1),
            0.0,
        );
        let night = Duration::from_secs(8 * 3600);
        clock.advance(night);
        assert!(source.read(Duration::ZERO).unwrap().is_empty());
        clock.advance(Duration::from_millis(15));
        let blocks = source.read(Duration::ZERO).unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].time, start + night);
        assert_eq!(blocks[0].samples[0], CLICK, "still on whole seconds");
    }
}
