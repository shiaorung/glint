//! Generated frames: a moving bar and a frame counter over a gradient. Every call to
//! `latest` returns a new frame, as a game rendering faster than Glint samples would.

use std::sync::Arc;
use std::time::Duration;

use glint_core::clock::{Clock, Timestamp};
use glint_core::media::Bgra;

use crate::{CaptureError, CaptureSource, Frame, Reading, read};

/// Distinct frames generated up front and cycled, so producing a frame costs nothing.
const CYCLE: u32 = 60;

/// The synthetic source.
pub struct Synthetic {
    clock: Arc<dyn Clock>,
    frames: Vec<Bgra>,
    next: usize,
}

impl Synthetic {
    /// A `width` by `height` source stamped by `clock`.
    pub fn new(width: u32, height: u32, clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            frames: (0..CYCLE).map(|i| pattern(width, height, i)).collect(),
            next: 0,
        }
    }
}

/// A synthetic window whose size changes, as a game's window that flaps between
/// 2560 by 1440 and 2560 by 1439 does: from its call `n`, it draws at
/// `sizes[k % sizes.len()]`, where `k` is how many of `changes` are at or before `n`.
pub struct Resizing {
    sizes: Vec<Synthetic>,
    changes: Vec<u64>,
    calls: u64,
}

impl Resizing {
    /// A source drawing at `sizes` in turn, moving to the next at each call number
    /// in `changes` (ascending), stamped by `clock`.
    pub fn new(sizes: &[(u32, u32)], changes: Vec<u64>, clock: &Arc<dyn Clock>) -> Self {
        Self {
            sizes: sizes
                .iter()
                .map(|&(w, h)| Synthetic::new(w, h, Arc::clone(clock)))
                .collect(),
            changes,
            calls: 0,
        }
    }

    /// Which of its sizes the next call draws at.
    fn current(&self) -> usize {
        let changed = self.changes.iter().filter(|&&at| at <= self.calls).count();
        changed % self.sizes.len().max(1)
    }
}

impl CaptureSource for Resizing {
    type Image = Bgra;

    fn describe(&self) -> String {
        self.sizes
            .get(self.current())
            .map_or_else(String::new, Synthetic::describe)
    }

    fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
        let current = self.current();
        self.calls += 1;
        match self.sizes.get_mut(current) {
            Some(source) => source.latest(),
            None => Ok(None),
        }
    }

    fn thumbnail(&mut self, image: &Bgra, least: (u32, u32)) -> Option<Reading> {
        Some(read(image.fit(least.0, least.1)))
    }
}

/// `count` call numbers below `within`, ascending, spread at random by `seed`: when
/// a [`Resizing`] window changes size. The same seed always gives the same moments.
pub fn moments(seed: u64, count: usize, within: u64) -> Vec<u64> {
    // xorshift64*: enough to scatter a few moments, with no dependency.
    let mut state = seed | 1;
    let mut out: Vec<u64> = (0..count)
        .map(|_| {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state.wrapping_mul(0x2545_f491_4f6c_dd1d) % within.max(1)
        })
        .collect();
    out.sort_unstable();
    out
}

/// A synthetic camera: a new frame every `1 / fps` of the clock from `start`,
/// stamped with when it was captured, like a real camera's own timestamps.
pub struct SyntheticCamera {
    clock: Arc<dyn Clock>,
    frames: Vec<Bgra>,
    start: Timestamp,
    fps: u32,
    next: u64,
}

impl SyntheticCamera {
    /// A `width` by `height` camera at `fps`, its frame 0 captured at `start`.
    pub fn new(width: u32, height: u32, fps: u32, start: Timestamp, clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            frames: (0..CYCLE).map(|i| pattern(width, height, i)).collect(),
            start,
            fps: fps.max(1),
            next: 0,
        }
    }

    fn time_of(&self, n: u64) -> Timestamp {
        self.start + Duration::from_nanos(n * 1_000_000_000 / u64::from(self.fps))
    }
}

impl CaptureSource for SyntheticCamera {
    type Image = Bgra;

    fn describe(&self) -> String {
        "synthetic camera".into()
    }

    fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
        let elapsed = self.clock.now().saturating_since(self.start).as_nanos();
        let due = u64::try_from(elapsed * u128::from(self.fps) / 1_000_000_000).unwrap_or(0);
        if due < self.next || self.clock.now() < self.start {
            return Ok(None);
        }
        // Every frame in order, as a camera's queue delivers them.
        let n = self.next;
        self.next += 1;
        let image = self.frames[(n % u64::from(CYCLE)) as usize].clone();
        Ok(Some(Frame {
            width: image.width,
            height: image.height,
            image,
            time: self.time_of(n),
        }))
    }
}

/// Frame `i` of the pattern: a diagonal gradient, a bright bar sweeping across once
/// per cycle, and a block code of `i` in the corner so frames are tellable apart.
pub fn pattern(width: u32, height: u32, i: u32) -> Bgra {
    let mut data = vec![0u8; (width * height * 4) as usize];
    let bar_x = i * width / CYCLE;
    for y in 0..height {
        for x in 0..width {
            let at = ((y * width + x) * 4) as usize;
            let g = ((x + y) * 255 / (width + height).max(1)) as u8;
            let mut px = [g, 64, 255 - g, 255];
            if x >= bar_x && x < bar_x + (width / 16).max(2) {
                px = [240, 240, 240, 255];
            }
            let (bx, by) = (x / 8, y / 8);
            if by == 0 && bx < 8 && (i >> bx) & 1 == 1 {
                px = [20, 230, 200, 255];
            }
            data[at..at + 4].copy_from_slice(&px);
        }
    }
    Bgra {
        width,
        height,
        data: Arc::from(data),
    }
}

impl CaptureSource for Synthetic {
    type Image = Bgra;

    fn describe(&self) -> String {
        let size = self.frames.first().map_or((0, 0), |f| (f.width, f.height));
        format!("synthetic {}x{}", size.0, size.1)
    }

    fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
        let image = self.frames[self.next].clone();
        self.next = (self.next + 1) % self.frames.len();
        Ok(Some(Frame {
            width: image.width,
            height: image.height,
            image,
            time: self.clock.now(),
        }))
    }

    fn thumbnail(&mut self, image: &Bgra, least: (u32, u32)) -> Option<Reading> {
        Some(read(image.fit(least.0, least.1)))
    }
}

#[cfg(test)]
mod tests {
    use super::{CYCLE, Resizing, Synthetic, moments};
    use crate::CaptureSource;
    use glint_core::clock::{Clock, FakeClock};
    use std::sync::Arc;

    #[test]
    fn a_resizing_window_changes_size_at_its_moments() {
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new());
        let mut source = Resizing::new(&[(64, 48), (64, 47)], vec![2, 3, 5, 5], &clock);
        let heights: Vec<u32> = (0..7)
            .map(|_| source.latest().unwrap().unwrap().height)
            .collect();
        // Two changes at call 5 bring it back to where it was.
        assert_eq!(heights, [48, 48, 47, 48, 48, 48, 48]);
    }

    #[test]
    fn moments_are_spread_sorted_and_repeatable() {
        let a = moments(7, 12, 900);
        assert_eq!(a, moments(7, 12, 900));
        assert_ne!(a, moments(8, 12, 900));
        assert_eq!(a.len(), 12);
        assert!(a.windows(2).all(|w| w[0] <= w[1]));
        assert!(a.iter().all(|&m| m < 900));
        assert!(a.last().copied().unwrap_or(0) > 450, "spread over the run");
    }

    #[test]
    fn frames_differ_and_cycle() {
        let mut source = Synthetic::new(64, 32, Arc::new(FakeClock::new()));
        let a = source.latest().unwrap().unwrap();
        let b = source.latest().unwrap().unwrap();
        assert_ne!(a.image.data, b.image.data);
        for _ in 2..CYCLE {
            source.latest().unwrap();
        }
        let again = source.latest().unwrap().unwrap();
        assert_eq!(again.image.data, a.image.data);
        assert_eq!((a.width, a.height), (64, 32));
    }
}
