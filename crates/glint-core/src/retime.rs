//! Sound played at another speed, pure, for the export and the player
//! alike. Interleaved stereo throughout.
//!
//! - **Tape** ([`Resampler`]): read faster or slower, so the pitch moves with the
//!   speed. Linear interpolation, which is also how a clip's rate meets a device's.
//! - **Kept pitch** ([`Stretch`]): waveform-similarity overlap-add (WSOLA). Windows
//!   of [`FRAME`] frames are laid down every [`HOP`] frames of output, each taken
//!   from where the speed says the input is, moved by up to [`TOLERANCE`] frames to
//!   the place most like the sound it continues, so the waves join in step. Hann
//!   windows at half overlap sum to one: a steady sound keeps its level.

use std::collections::VecDeque;

/// One analysis window, frames: 32 ms at 48 kHz, long enough for a voice's lowest
/// pitch and short enough not to smear a drum.
pub const FRAME: usize = 1536;

/// Output frames between windows: half a window.
pub const HOP: usize = FRAME / 2;

/// How far a window may move to join in step, frames either way: 8 ms.
pub const TOLERANCE: usize = 384;

/// Every this many frames are compared when searching: plenty to find the wave's
/// phase, at a quarter of the work.
const SEARCH_STRIDE: usize = 4;

/// Interleaved stereo from one sample rate to another, by linear interpolation:
/// clips are 48 kHz and most output devices are too, where it passes samples
/// straight through. Missing input reads as silence. As tape, it plays sound
/// faster or slower ([`Resampler::by`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resampler {
    /// Input frames per output frame.
    step: f64,
    /// Where the next output frame falls past `prev`, in input frames.
    pos: f64,
    /// The input frame before the next one.
    prev: [f32; 2],
}

impl Resampler {
    /// From `from` Hz to `to` Hz.
    pub fn new(from: u32, to: u32) -> Self {
        Self::by(f64::from(from.max(1)) / f64::from(to.max(1)))
    }

    /// Reading `step` input frames per output frame: 2 plays twice as fast, an
    /// octave up.
    pub fn by(step: f64) -> Self {
        let step = if step.is_finite() && step > 0.0 {
            step
        } else {
            1.0
        };
        Self {
            step,
            pos: 1.0,
            prev: [0.0; 2],
        }
    }

    fn straight(&self) -> bool {
        self.step == 1.0
    }

    /// Input frames that `out` output frames may need.
    pub fn input_for(&self, out: usize) -> usize {
        if self.straight() {
            out
        } else {
            (out as f64 * self.step).ceil() as usize + 2
        }
    }

    /// `out` frames of output, taking what they use from `input`.
    pub fn take(&mut self, input: &mut VecDeque<f32>, out: usize) -> Vec<f32> {
        if self.straight() {
            let n = input.len().min(out * 2);
            let mut v: Vec<f32> = input.drain(..n).collect();
            v.resize(out * 2, 0.0);
            return v;
        }
        let mut v = Vec::with_capacity(out * 2);
        for _ in 0..out {
            while self.pos >= 1.0 {
                self.prev = [
                    input.pop_front().unwrap_or(0.0),
                    input.pop_front().unwrap_or(0.0),
                ];
                self.pos -= 1.0;
            }
            let next = [
                input.front().copied().unwrap_or(0.0),
                input.get(1).copied().unwrap_or(0.0),
            ];
            let t = self.pos as f32;
            v.push(self.prev[0] + (next[0] - self.prev[0]) * t);
            v.push(self.prev[1] + (next[1] - self.prev[1]) * t);
            self.pos += self.step;
        }
        v
    }
}

/// Sound played `speed` times as fast with its pitch kept, as it streams in:
/// [`Stretch::push`] what was decoded, [`Stretch::ready`] holds what can be played.
#[derive(Clone, Debug)]
pub struct Stretch {
    /// Input frames per output frame.
    speed: f64,
    /// The Hann window, [`FRAME`] long.
    window: Vec<f32>,
    /// Input not yet past, interleaved; `input[0]` is input frame `base`.
    input: Vec<f32>,
    base: usize,
    /// Where the next window should come from, input frames.
    ideal: f64,
    /// Where the last window came from, if one has.
    last: Option<usize>,
    /// Windows laid down, not yet whole: [`FRAME`] frames, interleaved.
    sum: Vec<f32>,
    /// Played-ready output, interleaved.
    ready: VecDeque<f32>,
    /// No more input comes.
    ended: bool,
}

impl Stretch {
    /// `speed` times as fast (0.25 to 4 in use; 1 passes sound straight through).
    pub fn new(speed: f64) -> Self {
        let speed = if speed.is_finite() && speed > 0.0 {
            speed
        } else {
            1.0
        };
        let window = (0..FRAME)
            .map(|i| {
                let x = std::f64::consts::TAU * i as f64 / FRAME as f64;
                (0.5 - 0.5 * x.cos()) as f32
            })
            .collect();
        Self {
            speed,
            window,
            input: Vec::new(),
            base: 0,
            ideal: 0.0,
            last: None,
            sum: vec![0.0; FRAME * 2],
            ready: VecDeque::new(),
            ended: false,
        }
    }

    fn straight(&self) -> bool {
        self.speed == 1.0
    }

    /// Takes more input.
    pub fn push(&mut self, input: &[f32]) {
        if self.straight() {
            self.ready.extend(input);
            return;
        }
        self.input.extend_from_slice(input);
        self.run();
    }

    /// No more input: what is held is played out, the input's end as silence.
    pub fn finish(&mut self) {
        if self.straight() || self.ended {
            self.ended = true;
            return;
        }
        self.ended = true;
        self.run();
        // The last windows' tails.
        self.ready.extend(self.sum.drain(..HOP * 2));
    }

    /// Output ready to play, interleaved: take from its front.
    pub fn ready(&mut self) -> &mut VecDeque<f32> {
        &mut self.ready
    }

    /// Input frames held.
    fn held(&self) -> usize {
        self.input.len() / 2
    }

    /// Lays down every window the input reaches.
    fn run(&mut self) {
        loop {
            let ideal = self.ideal.round() as usize;
            let (lo, hi) = match self.last {
                None => (ideal, ideal),
                Some(_) => (ideal.saturating_sub(TOLERANCE), ideal + TOLERANCE),
            };
            let lo = lo.max(self.base);
            let hi = hi.max(lo);
            // Every candidate's window must be in, unless nothing more comes.
            let end = self.base + self.held();
            if hi + FRAME > end && (!self.ended || lo >= end) {
                break;
            }
            let at = self.best(lo, hi.min(end.saturating_sub(1)).max(lo));
            self.lay(at);
            self.last = Some(at);
            self.ideal += HOP as f64 * self.speed;
            self.forget();
        }
    }

    /// The start, from `lo` to `hi`, whose window best continues the last one.
    fn best(&self, lo: usize, hi: usize) -> usize {
        let Some(last) = self.last else {
            return lo;
        };
        // What the last window would have gone on to be.
        let natural = last + HOP;
        let mut best = (f32::MIN, lo);
        let mut at = lo;
        while at <= hi {
            let mut score = 0.0f32;
            let mut k = 0;
            while k < HOP {
                score += self.mono(natural + k) * self.mono(at + k);
                k += SEARCH_STRIDE;
            }
            if score > best.0 {
                best = (score, at);
            }
            at += 1;
        }
        best.1
    }

    /// Input frame `i` as one channel; silence where there is none.
    fn mono(&self, i: usize) -> f32 {
        i.checked_sub(self.base)
            .and_then(|j| self.input.get(j * 2..j * 2 + 2))
            .map_or(0.0, |f| f[0] + f[1])
    }

    /// Adds the window from input frame `at`, then moves a hop of output on.
    fn lay(&mut self, at: usize) {
        for (k, w) in self.window.iter().enumerate() {
            let j = (at + k).checked_sub(self.base).map(|j| j * 2);
            let (l, r) = j
                .and_then(|j| self.input.get(j..j + 2))
                .map_or((0.0, 0.0), |f| (f[0], f[1]));
            self.sum[k * 2] += l * w;
            self.sum[k * 2 + 1] += r * w;
        }
        self.ready.extend(self.sum.drain(..HOP * 2));
        self.sum.resize(FRAME * 2, 0.0);
    }

    /// Lets go of input no window will reach again.
    fn forget(&mut self) {
        let next = (self.ideal.round() as usize).saturating_sub(TOLERANCE);
        let keep_from = next.min(self.last.map_or(next, |l| l + HOP));
        let drop = keep_from.saturating_sub(self.base).min(self.held());
        if drop > 0 {
            self.input.drain(..drop * 2);
            self.base += drop;
        }
    }
}

/// `pcm` played at `speed` times as fast, `frames` frames long: with its pitch
/// kept, or moved as tape's would be.
pub fn retime(pcm: &[f32], speed: f64, keep_pitch: bool, frames: usize) -> Vec<f32> {
    let mut out: Vec<f32> = if speed == 1.0 {
        pcm.to_vec()
    } else if keep_pitch {
        let mut stretch = Stretch::new(speed);
        stretch.push(pcm);
        stretch.finish();
        stretch.ready().drain(..).collect()
    } else {
        let mut input: VecDeque<f32> = pcm.iter().copied().collect();
        Resampler::by(speed).take(&mut input, frames)
    };
    out.resize(frames * 2, 0.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn tone(hz: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let v = (0.5 * (std::f64::consts::TAU * hz * i as f64 / RATE).sin()) as f32;
                [v, v]
            })
            .collect()
    }

    /// The pitch of the left channel's middle half, from its zero crossings.
    fn pitch(pcm: &[f32]) -> f64 {
        let left: Vec<f32> = pcm.chunks(2).map(|f| f[0]).collect();
        let mid = &left[left.len() / 4..left.len() * 3 / 4];
        let crossings = mid
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        crossings as f64 / 2.0 / (mid.len() as f64 / RATE)
    }

    /// The RMS level of the left channel's middle half.
    fn level(pcm: &[f32]) -> f64 {
        let left: Vec<f64> = pcm.chunks(2).map(|f| f64::from(f[0])).collect();
        let mid = &left[left.len() / 4..left.len() * 3 / 4];
        (mid.iter().map(|v| v * v).sum::<f64>() / mid.len() as f64).sqrt()
    }

    #[test]
    fn at_recorded_speed_sound_passes_straight_through() {
        let sound = tone(440.0, 4_800);
        assert_eq!(retime(&sound, 1.0, true, 4_800), sound);
        let mut stretch = Stretch::new(1.0);
        stretch.push(&sound);
        assert_eq!(stretch.ready().len(), sound.len());
    }

    #[test]
    fn kept_pitch_changes_the_length_and_not_the_note_or_its_level() {
        let sound = tone(440.0, 96_000);
        for speed in [0.25, 0.5, 1.5, 2.0, 4.0] {
            let frames = (96_000.0 / speed) as usize;
            let out = retime(&sound, speed, true, frames);
            assert_eq!(out.len(), frames * 2);
            let hz = pitch(&out);
            assert!((hz - 440.0).abs() < 440.0 * 0.02, "{speed}x: {hz} Hz");
            let ratio = level(&out) / level(&sound);
            assert!((0.89..1.12).contains(&ratio), "{speed}x: level {ratio}");
        }
    }

    #[test]
    fn tape_moves_the_pitch_with_the_speed() {
        let sound = tone(440.0, 96_000);
        let out = retime(&sound, 2.0, false, 48_000);
        let hz = pitch(&out);
        assert!((hz - 880.0).abs() < 880.0 * 0.01, "{hz} Hz");
        let out = retime(&sound, 0.5, false, 192_000);
        let hz = pitch(&out);
        assert!((hz - 220.0).abs() < 220.0 * 0.01, "{hz} Hz");
    }

    #[test]
    fn streamed_in_pieces_it_makes_what_it_makes_whole() {
        let sound = tone(330.0, 48_000);
        let mut whole = Stretch::new(1.5);
        whole.push(&sound);
        whole.finish();
        let mut pieces = Stretch::new(1.5);
        for chunk in sound.chunks(1_111 * 2) {
            pieces.push(chunk);
        }
        pieces.finish();
        let a: Vec<f32> = whole.ready().drain(..).collect();
        let b: Vec<f32> = pieces.ready().drain(..).collect();
        assert_eq!(a.len(), b.len());
        let worst = a
            .iter()
            .zip(&b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-6, "{worst}");
    }
}
