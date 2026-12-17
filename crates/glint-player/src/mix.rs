//! What each audio track contributes, pure: volume, mute and solo, and the
//! gain ramps that carry every change. A gain never jumps: it moves to its new
//! value over [`RAMP_SAMPLES`], so muting, soloing or turning a track down
//! mid-sound never clicks.

/// Samples a gain change is spread over: 10 ms at 48 kHz, short enough to feel
/// instant and long enough that no step is heard.
pub const RAMP_SAMPLES: u32 = 480;

/// One track's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackMix {
    /// 0 to 1.
    pub volume: f32,
    /// Silenced.
    pub muted: bool,
    /// A mix of other tracks the clip holds: never heard, as they are.
    pub derived: bool,
}

impl Default for TrackMix {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            derived: false,
        }
    }
}

/// Every track's settings, and the one soloed, if any.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mix {
    /// In file order.
    pub tracks: Vec<TrackMix>,
    /// The track heard alone.
    pub solo: Option<usize>,
}

impl Mix {
    /// `n` tracks, all heard at full volume.
    pub fn new(n: usize) -> Self {
        Self {
            tracks: vec![TrackMix::default(); n],
            solo: None,
        }
    }

    /// Track `i`'s gain: its volume, unless muted, another is soloed, or it only
    /// repeats other tracks.
    pub fn gain(&self, i: usize) -> f32 {
        let Some(track) = self.tracks.get(i).filter(|t| !t.derived) else {
            return 0.0;
        };
        match self.solo {
            Some(solo) if solo == i => track.volume,
            Some(_) => 0.0,
            None if track.muted => 0.0,
            None => track.volume,
        }
    }

    /// Whether track `i` is heard.
    pub fn audible(&self, i: usize) -> bool {
        self.gain(i) > 0.0
    }

    /// Mutes or unmutes track `i`.
    pub fn toggle_mute(&mut self, i: usize) {
        if let Some(track) = self.tracks.get_mut(i) {
            track.muted = !track.muted;
        }
    }

    /// Solos track `i`, or ends its solo.
    pub fn toggle_solo(&mut self, i: usize) {
        if i < self.tracks.len() {
            self.solo = if self.solo == Some(i) { None } else { Some(i) };
        }
    }

    /// Sets track `i`'s volume, 0 to 1.
    pub fn set_volume(&mut self, i: usize, volume: f32) {
        if let Some(track) = self.tracks.get_mut(i) {
            track.volume = if volume.is_finite() {
                volume.clamp(0.0, 1.0)
            } else {
                track.volume
            };
        }
    }
}

/// A gain on its way to a target, one sample at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp {
    current: f32,
    target: f32,
    step: f32,
}

impl Ramp {
    /// Already at `gain`.
    pub fn new(gain: f32) -> Self {
        Self {
            current: gain,
            target: gain,
            step: 0.0,
        }
    }

    /// Heads for `target` over [`RAMP_SAMPLES`].
    pub fn set(&mut self, target: f32) {
        if target != self.target {
            self.target = target;
            self.step = (target - self.current) / RAMP_SAMPLES as f32;
        }
    }

    /// The gain now.
    pub fn current(&self) -> f32 {
        self.current
    }

    fn advance(&mut self) -> f32 {
        let gain = self.current;
        if self.current != self.target {
            let next = self.current + self.step;
            let passed = (self.step > 0.0 && next >= self.target)
                || (self.step < 0.0 && next <= self.target)
                || self.step == 0.0;
            self.current = if passed { self.target } else { next };
        }
        gain
    }
}

/// Adds `track` (interleaved, `channels` per frame) into `out` at the ramp's gain.
pub fn mix_into(out: &mut [f32], track: &[f32], channels: usize, ramp: &mut Ramp) {
    let channels = channels.max(1);
    for (o, t) in out.chunks_mut(channels).zip(track.chunks(channels)) {
        let gain = ramp.advance();
        for (o, t) in o.iter_mut().zip(t) {
            *o += t * gain;
        }
    }
}

pub use glint_core::retime::Resampler;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_rate_passes_through_and_another_keeps_the_pitch() {
        let mut same = Resampler::new(48_000, 48_000);
        let mut input: std::collections::VecDeque<f32> = (0..10).map(|i| i as f32).collect();
        assert_eq!(same.take(&mut input, 3), [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(
            same.take(&mut input, 4)[6..],
            [0.0, 0.0],
            "past the input: silence"
        );
        // A 440 Hz tone at 44.1 kHz, out at 48 kHz: still 440 Hz.
        let tone: std::collections::VecDeque<f32> = (0..44_100)
            .flat_map(|i| {
                let v = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin();
                [v, v]
            })
            .collect();
        let mut up = Resampler::new(44_100, 48_000);
        let mut input = tone;
        assert!(up.input_for(48_000) <= 44_103);
        let out = up.take(&mut input, 47_000);
        let crossings = out
            .chunks(2)
            .map(|f| f[0])
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        let hz = crossings as f64 / 2.0 / (47_000.0 / 48_000.0);
        assert!((hz - 440.0).abs() < 2.0, "{hz}");
    }

    #[test]
    fn solo_wins_over_mute_and_volume_is_kept_in_range() {
        let mut mix = Mix::new(3);
        mix.toggle_mute(1);
        assert_eq!((mix.gain(0), mix.gain(1)), (1.0, 0.0));
        mix.toggle_solo(1);
        assert_eq!((mix.gain(0), mix.gain(1), mix.gain(2)), (0.0, 1.0, 0.0));
        mix.toggle_solo(1);
        assert_eq!(mix.solo, None);
        mix.set_volume(2, 7.0);
        mix.set_volume(0, f32::NAN);
        assert_eq!((mix.gain(0), mix.gain(2)), (1.0, 1.0));
        mix.set_volume(2, 0.25);
        assert_eq!(mix.gain(2), 0.25);
        assert_eq!(mix.gain(9), 0.0);
    }

    /// No audible glitch: switching which track is heard
    /// mid-tone moves no sample further from the last than the tones themselves do.
    #[test]
    fn switching_tracks_mid_tone_never_steps() {
        let rate = 48_000.0_f32;
        let tone = |hz: f32, n: usize| -> Vec<f32> {
            (0..n)
                .map(|i| 0.8 * (2.0 * std::f32::consts::PI * hz * i as f32 / rate).sin())
                .collect()
        };
        let n = 4_800;
        let (game, mic) = (tone(440.0, n), tone(660.0, n));
        let mut mix = Mix::new(2);
        let mut ramps = [Ramp::new(mix.gain(0)), Ramp::new(mix.gain(1))];
        let mut out = vec![0.0f32; n];
        // Solo the mic, then the game alone, then both again: off the tones' zero
        // crossings, where even an instant switch would not step.
        let edges = [1_237, 2_411, 3_593, n];
        let mut from = 0;
        for (k, &to) in edges.iter().enumerate() {
            for (ramp, track) in ramps.iter_mut().zip([&game, &mic]) {
                mix_into(&mut out[from..to], &track[from..to], 1, ramp);
            }
            match k {
                0 => mix.toggle_solo(1),
                1 => mix.toggle_solo(0),
                _ => mix.solo = None,
            }
            for (i, ramp) in ramps.iter_mut().enumerate() {
                ramp.set(mix.gain(i));
            }
            from = to;
        }
        let biggest_step = out
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // The fastest either tone moves alone, plus both at full: 2πfA/rate each.
        let tones_own = 2.0 * std::f32::consts::PI * (440.0 + 660.0) * 0.8 / rate;
        assert!(
            biggest_step <= tones_own * 1.05,
            "a switch stepped {biggest_step} against the tones' own {tones_own}"
        );
        // An instant switch would have: the same mix without ramps steps far more.
        let mut hard = vec![0.0f32; n];
        for (i, h) in hard.iter_mut().enumerate() {
            let (g, m) = if i < edges[0] {
                (1.0, 1.0)
            } else if i < edges[1] {
                (0.0, 1.0)
            } else if i < edges[2] {
                (1.0, 0.0)
            } else {
                (1.0, 1.0)
            };
            *h = game[i] * g + mic[i] * m;
        }
        let hard_step = hard
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(
            hard_step > biggest_step * 2.0,
            "{hard_step} vs {biggest_step}"
        );
    }

    #[test]
    fn a_ramp_lands_exactly_on_its_target() {
        let mut ramp = Ramp::new(1.0);
        ramp.set(0.0);
        let mut out = vec![0.0f32; RAMP_SAMPLES as usize + 10];
        let ones = vec![1.0f32; out.len()];
        mix_into(&mut out, &ones, 1, &mut ramp);
        assert_eq!(ramp.current(), 0.0);
        assert_eq!(*out.last().expect("samples"), 0.0);
        assert!(out[0] > 0.99);
    }
}
