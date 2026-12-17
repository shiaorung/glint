//! Deterministic checks on every cue. They measure; they do
//! not judge taste. Final approval is by ear.

use glint_core::tokens::Tokens;

use super::synth::{Biquad, Rendered, gain_to_db, render};

/// Measurements of one cue.
#[derive(Clone, Debug, PartialEq)]
pub struct CueReport {
    /// Event name.
    pub name: String,
    /// Length, ms.
    pub duration_ms: f64,
    /// Highest absolute sample, dBFS.
    pub peak_dbfs: f64,
    /// First sample, dBFS.
    pub start_dbfs: f64,
    /// Last sample, dBFS.
    pub end_dbfs: f64,
    /// Mean sample value.
    pub dc: f64,
    /// Loudness: K-weighted mean square over the loudest 100 ms window, LUFS-like.
    pub loudness: f64,
    /// Two renders gave identical samples.
    pub repeatable: bool,
}

/// All cue measurements and every broken limit.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// One entry per cue, by name.
    pub cues: Vec<CueReport>,
    /// Loudest minus quietest cue, dB.
    pub loudness_spread: f64,
    /// Broken limits, as sentences. Empty means every check passed.
    pub problems: Vec<String>,
}

/// Renders and measures every cue in `tokens`.
pub fn check_all(tokens: &Tokens) -> Report {
    let limits = &tokens.sfx;
    let mut cues = Vec::new();
    let mut problems = Vec::new();

    for (name, cue) in &limits.cue {
        let first = render(tokens, cue);
        let second = render(tokens, cue);
        let report = measure(name, &first, first == second);

        let mut fail = |ok: bool, what: String| {
            if !ok {
                problems.push(format!("{name}: {what}"));
            }
        };
        fail(
            report.duration_ms < limits.max_ms,
            format!(
                "lasts {:.1} ms, limit {} ms",
                report.duration_ms, limits.max_ms
            ),
        );
        fail(
            report.peak_dbfs <= limits.peak_dbfs,
            format!(
                "peaks at {:.2} dBFS, limit {} dBFS",
                report.peak_dbfs, limits.peak_dbfs
            ),
        );
        fail(
            report.start_dbfs <= limits.edge_dbfs && report.end_dbfs <= limits.edge_dbfs,
            format!(
                "edges at {:.1} / {:.1} dBFS would click, limit {} dBFS",
                report.start_dbfs, report.end_dbfs, limits.edge_dbfs
            ),
        );
        fail(
            report.dc.abs() <= limits.dc_max,
            format!("DC offset {:.5}, limit {}", report.dc, limits.dc_max),
        );
        fail(report.repeatable, "two renders differ".to_owned());
        cues.push(report);
    }

    let loudest = cues
        .iter()
        .map(|c| c.loudness)
        .fold(f64::NEG_INFINITY, f64::max);
    let quietest = cues
        .iter()
        .map(|c| c.loudness)
        .fold(f64::INFINITY, f64::min);
    let loudness_spread = if cues.is_empty() {
        0.0
    } else {
        loudest - quietest
    };
    if loudness_spread > limits.loudness_spread_db {
        problems.push(format!(
            "loudness spread {loudness_spread:.2} dB, limit {} dB",
            limits.loudness_spread_db
        ));
    }

    Report {
        cues,
        loudness_spread,
        problems,
    }
}

fn measure(name: &str, rendered: &Rendered, repeatable: bool) -> CueReport {
    let samples = &rendered.samples;
    let level = |s: f32| gain_to_db(f64::from(s.abs()));
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let sum: f64 = samples.iter().map(|s| f64::from(*s)).sum();
    CueReport {
        name: name.to_owned(),
        duration_ms: rendered.duration_ms(),
        peak_dbfs: level(peak),
        start_dbfs: samples.first().map_or(f64::NEG_INFINITY, |s| level(*s)),
        end_dbfs: samples.last().map_or(f64::NEG_INFINITY, |s| level(*s)),
        dc: if samples.is_empty() {
            0.0
        } else {
            sum / samples.len() as f64
        },
        loudness: loudness(rendered),
        repeatable,
    }
}

/// K-weighted (ITU-R BS.1770 pre-filter) mean square over the loudest 100 ms
/// window, as `-0.691 + 10 log10(ms)`. Cues are shorter than the standard 400 ms
/// momentary window, so a shorter window tracks what the ear hears.
pub fn loudness(rendered: &Rendered) -> f64 {
    let sr = f64::from(rendered.sample_rate);
    let mut shelf = high_shelf(sr);
    let mut high_pass = rlb_high_pass(sr);
    let weighted: Vec<f64> = rendered
        .samples
        .iter()
        .map(|s| high_pass.process(shelf.process(f64::from(*s))))
        .collect();

    let window = ((0.1 * sr) as usize).clamp(1, weighted.len().max(1));
    let mut sum: f64 = weighted.iter().take(window).map(|v| v * v).sum();
    let mut best = sum;
    for i in window..weighted.len() {
        sum += weighted[i] * weighted[i] - weighted[i - window] * weighted[i - window];
        best = best.max(sum);
    }
    -0.691 + 10.0 * (best / window as f64).max(1e-12).log10()
}

/// BS.1770 stage 1: high shelf, +4 dB above ~1.5 kHz.
fn high_shelf(sr: f64) -> Biquad {
    let f0 = 1_681.974_450_955_533;
    let gain_db = 3.999_843_853_973_347;
    let q = 0.707_175_236_955_419_6;
    let k = (std::f64::consts::PI * f0 / sr).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    Biquad::new(
        [
            vh + vb * k / q + k * k,
            2.0 * (k * k - vh),
            vh - vb * k / q + k * k,
        ],
        [a0, 2.0 * (k * k - 1.0), 1.0 - k / q + k * k],
    )
}

/// BS.1770 stage 2: the "RLB" high-pass at ~38 Hz.
fn rlb_high_pass(sr: f64) -> Biquad {
    let f0 = 38.135_470_876_024_44;
    let q = 0.500_327_037_323_877_3;
    let k = (std::f64::consts::PI * f0 / sr).tan();
    let a0 = 1.0 + k / q + k * k;
    // BS.1770 leaves this filter's numerator un-normalised: [1, -2, 1] as is.
    Biquad::new(
        [a0, -2.0 * a0, a0],
        [a0, 2.0 * (k * k - 1.0), 1.0 - k / q + k * k],
    )
}

#[cfg(test)]
mod tests {
    use super::{check_all, loudness};
    use crate::sfx::synth::Rendered;
    use glint_core::tokens::Tokens;

    #[test]
    fn builtin_cues_pass_every_check() {
        let report = check_all(&Tokens::builtin());
        assert_eq!(report.cues.len(), 15);
        assert!(report.problems.is_empty(), "{:#?}", report.problems);
    }

    #[test]
    fn a_hot_cue_is_caught() {
        let mut tokens = Tokens::builtin();
        if let Some(cue) = tokens.sfx.cue.get_mut("saved") {
            cue.gain_db = 6.0;
        }
        let problems = check_all(&tokens).problems;
        assert!(
            problems.iter().any(|p| p.starts_with("saved: peaks")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains("loudness spread")),
            "{problems:?}"
        );
    }

    #[test]
    fn full_scale_1k_sine_reads_about_minus_3_lufs() {
        // BS.1770 calibration: a 0 dBFS 997 Hz sine on one channel reads -3.01 LKFS.
        let sr = 48_000u32;
        let samples = (0..sr / 2)
            .map(|i| (std::f64::consts::TAU * 997.0 * f64::from(i) / f64::from(sr)).sin() as f32)
            .collect();
        let value = loudness(&Rendered {
            sample_rate: sr,
            samples,
        });
        assert!((value + 3.01).abs() < 0.1, "{value}");
    }
}
