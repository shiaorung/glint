//! The editor's time ruler: where its ticks go across the
//! timeline in view and what its labels say. A label every so many seconds, the
//! step the smallest round one whose labels keep apart; finer ticks between them
//! where those keep apart too. Pure: the window, its width and the gaps come in;
//! ticks and words go out.

/// A tick on the ruler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    /// Timeline time, µs.
    pub us: u64,
    /// It carries a label.
    pub major: bool,
}

/// The steps a label may be apart, µs, each with how many parts its finer ticks
/// cut it into: round counts of what each counts (tenths, seconds, minutes).
const STEPS: [(u64, u64); 14] = [
    (100_000, 5),
    (200_000, 4),
    (500_000, 5),
    (1_000_000, 4),
    (2_000_000, 4),
    (5_000_000, 5),
    (10_000_000, 5),
    (15_000_000, 3),
    (30_000_000, 3),
    (60_000_000, 4),
    (120_000_000, 4),
    (300_000_000, 5),
    (600_000_000, 5),
    (1_800_000_000, 3),
];

/// The ruler over `from..=from + span` µs drawn `width` px across: the step
/// between labels (the smallest whose labels stand at least `label_gap` px apart,
/// else the largest there is) and every tick in the window, the finer ones only
/// where they stand at least `tick_gap` px apart.
pub fn ticks(from: u64, span: u64, width: f64, label_gap: f64, tick_gap: f64) -> (u64, Vec<Tick>) {
    let px_per_us = width.max(0.0) / span.max(1) as f64;
    let (step, parts) = STEPS
        .iter()
        .copied()
        .find(|(s, _)| *s as f64 * px_per_us >= label_gap)
        .unwrap_or(STEPS[STEPS.len() - 1]);
    let minor = step / parts;
    let unit = if minor as f64 * px_per_us >= tick_gap {
        minor
    } else {
        step
    };
    let end = from.saturating_add(span);
    let mut out = Vec::new();
    let mut t = from.div_ceil(unit) * unit;
    while t <= end {
        out.push(Tick {
            us: t,
            major: t % step == 0,
        });
        t += unit;
    }
    (step, out)
}

/// A label for time `us` on a ruler whose labels are `step` µs apart: minutes and
/// seconds (`1:05`), with tenths where the step is finer than a second
/// (`1:05.5`).
pub fn label(us: u64, step: u64) -> String {
    if step < 1_000_000 {
        let tenths = (us + 50_000) / 100_000;
        format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
    } else {
        let s = (us + 500_000) / 1_000_000;
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Time `us` to the hundredth (`1:05.25`): where a drag has the playhead, a
/// piece's edge or a carried piece, finer than a frame at 60 fps apart.
pub fn readout(us: u64) -> String {
    let cs = (us + 5_000) / 10_000;
    format!("{}:{:02}.{:02}", cs / 6_000, cs / 100 % 60, cs % 100)
}

/// Where a drag's readout `width` wide stands on a ruler that runs from `ends.0`
/// to `ends.1`, for the time at `x`, whose head (the playhead's) is `head` wide:
/// beside the head and `gap` clear of it, after it where it fits and before it
/// where it does not, so the head and the time both read. A ruler too
/// short for either keeps it over `x`, within its ends. Its left edge.
pub fn beside(x: f64, width: f64, (head, gap): (f64, f64), ends: (f64, f64)) -> f64 {
    let after = x + head / 2.0 + gap;
    let before = x - head / 2.0 - gap - width;
    if after + width <= ends.1 {
        after
    } else if before >= ends.0 {
        before
    } else {
        (x - width / 2.0).clamp(ends.0, (ends.1 - width).max(ends.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LABEL: f64 = 72.0;
    const TICK: f64 = 6.0;

    #[test]
    fn a_readout_stands_beside_the_head_never_over_it() {
        let (head, gap, w) = (12.0, 4.0, 60.0);
        let ends = (100.0, 900.0);
        let clear = |left: f64, x: f64| left >= x + head / 2.0 || left + w <= x - head / 2.0;
        // After the head where it fits, `gap` clear of it.
        let at = beside(400.0, w, (head, gap), ends);
        assert!((at - (400.0 + 6.0 + 4.0)).abs() < 1e-9);
        // Near the ruler's end it stands before the head instead, still on the ruler.
        let at = beside(880.0, w, (head, gap), ends);
        assert!((at + w - (880.0 - 6.0 - 4.0)).abs() < 1e-9);
        assert!(at >= ends.0);
        // Anywhere along the ruler, the head and the time both read.
        for x in (100..=900).step_by(7) {
            let x = f64::from(x);
            let at = beside(x, w, (head, gap), ends);
            assert!(clear(at, x), "{x}: {at}");
            assert!(at >= ends.0 && at + w <= ends.1, "{x}: {at}");
        }
        // A ruler too short for either side keeps it over the time, within its ends.
        let at = beside(130.0, w, (head, gap), (100.0, 170.0));
        assert!((at - 100.0).abs() < 1e-9);
    }

    #[test]
    fn labels_take_the_smallest_round_step_that_keeps_them_apart() {
        // A 30 s clip over 976 px: a second is 32.5 px, so labels every 5 s
        // (two seconds, 65 px, is too close for 72 px).
        let (step, ticks) = ticks(0, 30_000_000, 976.0, LABEL, TICK);
        assert_eq!(step, 5_000_000);
        let majors: Vec<u64> = ticks.iter().filter(|t| t.major).map(|t| t.us).collect();
        assert_eq!(
            majors,
            [0, 5, 10, 15, 20, 25, 30].map(|s| s * 1_000_000).to_vec()
        );
        // Between labels, a tick each second.
        assert_eq!(ticks.len(), 31);
    }

    #[test]
    fn zoomed_in_the_labels_count_tenths_and_every_tick_is_in_the_window() {
        // Zoomed 64 times: under half a second across the lanes.
        let (from, span) = (12_340_000, 468_750);
        let (step, ticks) = ticks(from, span, 976.0, LABEL, TICK);
        assert_eq!(step, 100_000);
        assert!(!ticks.is_empty());
        for t in &ticks {
            assert!(t.us >= from && t.us <= from + span, "{t:?}");
            assert_eq!(t.major, t.us % step == 0);
        }
        // Each tick 20 ms apart: about 42 px, all kept.
        assert!(ticks.windows(2).all(|w| w[1].us - w[0].us == 20_000));
        assert_eq!(label(12_400_000, step), "0:12.4");
    }

    #[test]
    fn finer_ticks_are_left_out_where_they_would_crowd() {
        // Labels every 5 s at 65 px; a second is 13 px, but with 16 px asked for
        // only the labels' ticks are drawn.
        let (step, ticks) = ticks(0, 30_000_000, 400.0, 60.0, 16.0);
        assert_eq!(step, 5_000_000);
        assert!(ticks.iter().all(|t| t.major));
    }

    #[test]
    fn a_window_wider_than_every_step_still_labels_its_largest() {
        let (step, hours) = ticks(0, 10 * 3_600_000_000, 200.0, LABEL, TICK);
        assert_eq!(step, 1_800_000_000);
        assert_eq!(hours.iter().filter(|t| t.major).count(), 21);
        let (_, none) = ticks(0, 1_000_000, 0.0, LABEL, TICK);
        assert!(none.iter().all(|t| t.major));
    }

    #[test]
    fn labels_and_readouts_read_as_minutes_and_seconds() {
        assert_eq!(label(65_000_000, 5_000_000), "1:05");
        assert_eq!(label(64_600_000, 1_000_000), "1:05");
        assert_eq!(label(65_500_000, 500_000), "1:05.5");
        assert_eq!(label(0, 100_000), "0:00.0");
        assert_eq!(readout(65_250_000), "1:05.25");
        assert_eq!(readout(9_996_000), "0:10.00");
        assert_eq!(readout(0), "0:00.00");
    }
}
