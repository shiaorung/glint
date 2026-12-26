//! Cue synthesis from token parameters. Pure and deterministic: the same tokens give
//! the same samples, bit for bit, on every machine.

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::Arc;

use glint_core::tokens::{Cue, Noise, Tokens, Tone};

/// Amplitude ratio of a 60 dB fall, as a natural-log time constant count: e^-6.9078 = 10^-3.
const LN_1000: f64 = 6.907_755_278_982_137;

/// The highest a sound may be, as a share of the rate it plays at. Nothing at half the
/// rate or above can play: a tone up there folds back as a wrong note, and a filter
/// tuned up there grows without end.
const TOP: f64 = 0.45;

/// A rendered mono cue.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    /// Samples per second.
    pub sample_rate: u32,
    /// Samples in -1..=1.
    pub samples: Vec<f32>,
}

impl Rendered {
    /// Length in milliseconds.
    pub fn duration_ms(&self) -> f64 {
        self.samples.len() as f64 * 1000.0 / f64::from(self.sample_rate)
    }
}

/// Every cue in `tokens`, by name, rendered at `rate` Hz (the output device's).
pub fn render_all(tokens: &Tokens, rate: u32) -> HashMap<String, Arc<[f32]>> {
    let mut tokens = tokens.clone();
    tokens.sfx.sample_rate = rate;
    tokens
        .sfx
        .cue
        .iter()
        .map(|(name, cue)| (name.clone(), Arc::from(render(&tokens, cue).samples)))
        .collect()
}

/// Renders `cue` with the tempo, key and limits in `tokens`.
pub fn render(tokens: &Tokens, cue: &Cue) -> Rendered {
    let sample_rate = tokens.sfx.sample_rate;
    let sr = f64::from(sample_rate);
    let length = tokens.cue_length(cue).as_secs_f64();
    let n = (length * sr).ceil() as usize;
    let spb = tokens.rhythm.seconds_per_beat();

    let mut mix = vec![0.0f64; n];
    for tone in &cue.tones {
        add_tone(&mut mix, sr, spb, tokens, tone);
    }
    for (index, noise) in cue.noises.iter().enumerate() {
        add_noise(&mut mix, sr, spb, noise, index as u64);
    }

    let gain = db_to_gain(cue.gain_db);
    for sample in &mut mix {
        *sample *= gain;
    }
    dc_block(&mut mix, sr);
    fade_edges(&mut mix, sr, tokens.sfx.fade_ms / 1000.0);

    Rendered {
        sample_rate,
        samples: mix.into_iter().map(|s| s as f32).collect(),
    }
}

fn add_tone(mix: &mut [f64], sr: f64, spb: f64, tokens: &Tokens, tone: &Tone) {
    let start = (tone.onset_beats * spb * sr).round() as usize;
    let t60 = tone.decay_beats * spb;
    let tau = t60 / LN_1000;
    let attack = tone.attack_ms / 1000.0;
    let f0 = tokens
        .rhythm
        .key
        .frequency(tone.octave, f64::from(tone.semitones));

    let highest = f0 * 2f64.powf(tone.glide_cents.max(0.0) / 1200.0);
    let fits = |p: &&[f64; 2]| highest * p[0] <= TOP * sr;
    for &[ratio, partial_gain] in tone.partials.iter().filter(fits) {
        // Glass: higher partials ring shorter than the fundamental.
        let partial_tau = tau / ratio.max(1.0).sqrt();
        let mut phase = 0.0f64;
        for (i, out) in mix.iter_mut().enumerate().skip(start) {
            let t = (i - start) as f64 / sr;
            let glide = 2f64.powf(tone.glide_cents / 1200.0 * (t / t60).min(1.0));
            phase += TAU * f0 * ratio * glide / sr;
            let envelope = rise(t, attack) * (-t / partial_tau).exp();
            *out += partial_gain * envelope * phase.sin();
        }
    }
}

fn add_noise(mix: &mut [f64], sr: f64, spb: f64, noise: &Noise, seed: u64) {
    let start = (noise.onset_beats * spb * sr).round() as usize;
    let tau = noise.decay_beats * spb / LN_1000;
    let attack = noise.attack_ms / 1000.0;
    let mut rng = XorShift::new(0x9E37_79B9_7F4A_7C15 ^ seed.wrapping_mul(0xA24B_AED4_963E_E407));
    let mut filter = Biquad::band_pass(noise.center_hz.min(TOP * sr), noise.q, sr);

    for (i, out) in mix.iter_mut().enumerate().skip(start) {
        let t = (i - start) as f64 / sr;
        let white = rng.next_f64() * 2.0 - 1.0;
        let envelope = rise(t, attack) * (-t / tau).exp();
        *out += noise.gain * envelope * filter.process(white);
    }
}

/// Raised-cosine rise from 0 to 1 over `attack` seconds.
fn rise(t: f64, attack: f64) -> f64 {
    if attack <= 0.0 || t >= attack {
        1.0
    } else {
        0.5 - 0.5 * (std::f64::consts::PI * t / attack).cos()
    }
}

/// Removes DC with a one-pole high-pass at 20 Hz, below anything audible in a cue.
fn dc_block(samples: &mut [f64], sr: f64) {
    let r = (-TAU * 20.0 / sr).exp();
    let (mut x1, mut y1) = (0.0, 0.0);
    for sample in samples {
        let y = *sample - x1 + r * y1;
        x1 = *sample;
        y1 = y;
        *sample = y;
    }
}

/// Raised-cosine fades at both ends, so the first and last samples are exactly zero.
fn fade_edges(samples: &mut [f64], sr: f64, seconds: f64) {
    let len = samples.len();
    let fade = ((seconds * sr) as usize).min(len / 2).max(1);
    for i in 0..fade {
        let g = 0.5 - 0.5 * (std::f64::consts::PI * i as f64 / fade as f64).cos();
        samples[i] *= g;
        samples[len - 1 - i] *= g;
    }
}

/// Decibels to linear gain.
pub fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Linear gain to decibels; silence is -inf.
pub fn gain_to_db(gain: f64) -> f64 {
    20.0 * gain.log10()
}

/// xorshift64*: small, fast, and identical everywhere.
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_f64(&mut self) -> f64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// RBJ biquad, direct form I.
pub(crate) struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    /// Band-pass with 0 dB peak gain.
    pub(crate) fn band_pass(center: f64, q: f64, sr: f64) -> Self {
        let w = TAU * center / sr;
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self::new([alpha, 0.0, -alpha], [a0, -2.0 * w.cos(), 1.0 - alpha])
    }

    /// From raw coefficients `b` and `a` (a0 first), normalised by a0.
    pub(crate) fn new(b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    pub(crate) fn process(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

#[cfg(test)]
mod tests {
    use super::render_all;
    use glint_core::tokens::Tokens;

    #[test]
    fn every_cue_renders_at_the_device_s_rate() {
        let tokens = Tokens::builtin();
        let (low, high) = (render_all(&tokens, 48_000), render_all(&tokens, 96_000));
        assert_eq!(low.len(), tokens.sfx.cue.len());
        for (name, samples) in &low {
            let twice = high[name].len();
            assert!(
                twice.abs_diff(2 * samples.len()) <= 2,
                "{name}: {} at 48 kHz, {twice} at 96 kHz",
                samples.len()
            );
        }
    }

    /// A headset in a call plays at 8 or 16 kHz: a cue's higher parts do not fit
    /// there, and are left out or lowered, never turned into noise.
    #[test]
    fn every_cue_stays_under_the_ceiling_at_a_headset_s_rate() {
        let tokens = Tokens::builtin();
        let ceiling = super::db_to_gain(tokens.sfx.peak_dbfs) as f32;
        for rate in [8_000, 11_025, 16_000] {
            for (name, samples) in render_all(&tokens, rate) {
                let peak = samples.iter().fold(0.0f32, |m, s| {
                    assert!(s.is_finite(), "{name} at {rate} Hz");
                    m.max(s.abs())
                });
                assert!(peak <= ceiling, "{name} at {rate} Hz: {peak}");
                assert!(peak > 0.01, "{name} at {rate} Hz: {peak}, not heard");
            }
        }
    }
}
