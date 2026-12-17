//! `glint-lab bench`: the glass demo's frame times. Runs the glass demo borderless
//! fullscreen at the display's refresh rate and reports frame pacing, CPU and GPU time.

use std::time::Duration;

use glint_core::clock::Timestamp;
use winit::window::Window;

/// Frames before this are warm-up and not counted.
const WARM_UP: Duration = Duration::from_secs(1);

/// Collected numbers.
#[derive(Debug, Default)]
pub(crate) struct BenchReport {
    pub adapter: String,
    pub resolution: (u32, u32),
    pub refresh_hz: f64,
    pub format: String,
    pub blur_levels: usize,
    pub intervals: Vec<f64>,
    pub cpu: Vec<f64>,
    pub gpu: Vec<f64>,
}

pub(crate) struct Bench {
    duration: Duration,
    start: Option<Timestamp>,
    finished: bool,
    report_in_progress: BenchReport,
    pub report: Option<BenchReport>,
}

impl Bench {
    pub(crate) fn new(duration: Duration) -> Self {
        Self {
            duration,
            start: None,
            finished: false,
            report_in_progress: BenchReport::default(),
            report: None,
        }
    }

    pub(crate) fn describe(
        &mut self,
        adapter: String,
        size: (u32, u32),
        format: String,
        blur_levels: usize,
        window: &Window,
    ) {
        let r = &mut self.report_in_progress;
        r.adapter = adapter;
        r.resolution = size;
        r.format = format;
        r.blur_levels = blur_levels;
        r.refresh_hz = 1000.0 / crate::lab::refresh_ms(window);
    }

    fn counting(&mut self, now: Timestamp) -> bool {
        let start = *self.start.get_or_insert(now);
        let elapsed = now.saturating_since(start);
        if elapsed >= WARM_UP + self.duration {
            self.finished = true;
        }
        elapsed >= WARM_UP && !self.finished
    }

    pub(crate) fn interval(&mut self, now: Timestamp, ms: f64) {
        if self.counting(now) {
            self.report_in_progress.intervals.push(ms);
        }
    }

    pub(crate) fn cpu(&mut self, ms: f64) {
        if self.start.is_some() && !self.finished && !self.report_in_progress.intervals.is_empty() {
            self.report_in_progress.cpu.push(ms);
        }
    }

    pub(crate) fn gpu(&mut self, ms: f64) {
        if !self.report_in_progress.intervals.is_empty() && !self.finished {
            self.report_in_progress.gpu.push(ms);
        }
    }

    pub(crate) fn done(&self) -> bool {
        self.finished
    }

    pub(crate) fn finish(&mut self) {
        self.report = Some(std::mem::take(&mut self.report_in_progress));
    }
}

/// Percentile of `values` (0..=100), nearest rank.
pub(crate) fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = ((p / 100.0) * (sorted.len() - 1) as f64).round() as usize;
    sorted[rank.min(sorted.len() - 1)]
}

impl BenchReport {
    /// A plain-text summary of the numbers.
    pub(crate) fn summary(&self) -> String {
        let budget = 1000.0 / self.refresh_hz;
        let missed = self
            .intervals
            .iter()
            .filter(|ms| **ms > budget * 1.5)
            .count();
        let row = |name: &str, v: &[f64]| {
            format!(
                "{name:<16} n={:<6} p50 {:>6.3} ms  p95 {:>6.3}  p99 {:>6.3}  max {:>7.3}",
                v.len(),
                percentile(v, 50.0),
                percentile(v, 95.0),
                percentile(v, 99.0),
                v.iter().copied().fold(f64::NAN, f64::max),
            )
        };
        let seconds: f64 = self.intervals.iter().sum::<f64>() / 1000.0;
        format!(
            "adapter     {}\nsurface     {}x{} {} at {:.1} Hz (budget {:.3} ms), blur levels {}\n\
             frames      {} in {:.2} s = {:.1} fps; missed refreshes (>1.5x budget): {} ({:.2}%)\n{}\n{}\n{}",
            self.adapter,
            self.resolution.0,
            self.resolution.1,
            self.format,
            self.refresh_hz,
            budget,
            self.blur_levels,
            self.intervals.len(),
            seconds,
            self.intervals.len() as f64 / seconds.max(1e-9),
            missed,
            missed as f64 * 100.0 / self.intervals.len().max(1) as f64,
            row("present interval", &self.intervals),
            row("cpu per frame", &self.cpu),
            row("gpu per frame", &self.gpu),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::percentile;

    #[test]
    fn nearest_rank_percentiles() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&v, 50.0), 51.0);
        assert_eq!(percentile(&v, 99.0), 99.0);
        assert!(percentile(&[], 50.0).is_nan());
    }
}
