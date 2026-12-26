//! Wall-clock time, for file names and sidecars only. Ordering, durations and motion
//! use the monotonic [`crate::clock::Clock`]; this one can jump when the user changes
//! the time.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A local calendar date and time, to the second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilTime {
    /// Year, like 2026.
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
    /// 0 to 23.
    pub hour: u8,
    /// 0 to 59.
    pub minute: u8,
    /// 0 to 59 (leap seconds fold into 59).
    pub second: u8,
}

impl CivilTime {
    /// The civil time `offset_minutes` east of UTC at `unix_seconds`.
    pub fn from_unix(unix_seconds: i64, offset_minutes: i32) -> Self {
        let local = unix_seconds + i64::from(offset_minutes) * 60;
        let days = local.div_euclid(86_400);
        let secs = local.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: (secs / 3600) as u8,
            minute: (secs / 60 % 60) as u8,
            second: (secs % 60) as u8,
        }
    }

    /// The civil time `seconds` earlier, in the same zone (no zone rules applied, so a
    /// daylight-saving change inside the span shifts it by the change).
    pub fn minus_seconds(&self, seconds: i64) -> Self {
        let days = days_from_civil(self.year, self.month, self.day);
        let secs = days * 86_400
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second);
        Self::from_unix(secs - seconds, 0)
    }

    /// Reads `YYYY-MM-DDTHH:MM:SS`, as [`fmt::Display`] writes it.
    pub fn parse(text: &str) -> Option<Self> {
        let (date, time) = text.split_once('T')?;
        let mut d = date.splitn(3, '-');
        let mut t = time.splitn(3, ':');
        let parsed = Self {
            year: d.next()?.parse().ok()?,
            month: d.next()?.parse().ok()?,
            day: d.next()?.parse().ok()?,
            hour: t.next()?.parse().ok()?,
            minute: t.next()?.parse().ok()?,
            second: t.next()?.parse().ok()?,
        };
        let valid = (1..=12).contains(&parsed.month)
            && (1..=31).contains(&parsed.day)
            && parsed.hour < 24
            && parsed.minute < 60
            && parsed.second < 60;
        valid.then_some(parsed)
    }

    /// The date, `YYYY-MM-DD` (how the library names a day).
    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// `YYYY-MM-DD_HH-MM-SS`, the clip file stem. Sorts by time and
    /// is valid on every file system.
    pub fn file_stem(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

impl fmt::Display for CivilTime {
    /// ISO 8601 without a zone: `2026-11-20T14:03:22`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to (year, month, day).
fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    (year, month, day)
}

/// Howard Hinnant's `days_from_civil`: (year, month, day) to days since 1970-01-01.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A reading of the wall clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WallTime {
    /// Milliseconds since 1970-01-01 UTC.
    pub unix_ms: i64,
    /// The same instant in the user's time zone.
    pub local: CivilTime,
}

/// A day, ms.
pub const DAY_MS: i64 = 86_400_000;

/// The wall clock as seen from one look to the next, to tell when it can say how
/// old something is. A dead battery, a wrong year typed in, or a clock set ahead
/// for a game makes everything look years old. After such a jump the clock has to
/// be seen running for a week before it is believed; until then nothing is judged by
/// age.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockWatch {
    /// The clock at the last look, ms since 1970 UTC.
    pub seen_unix_ms: i64,
    /// How long it was seen running since its last jump, ms; no more than
    /// [`Self::SETTLES`].
    pub ran_ms: i64,
}

impl ClockWatch {
    /// How long the clock is seen running before it is believed.
    const SETTLES: i64 = 7 * DAY_MS;
    /// The furthest it moves between two looks (a long weekend with the PC off) and
    /// still counts as having run.
    const AHEAD: i64 = 3 * DAY_MS;

    /// Whether the clock was believed at the last look.
    fn settled(self) -> bool {
        self.ran_ms >= Self::SETTLES
    }

    /// The clock reads `now_unix_ms`: whether it is believed.
    pub fn look(&mut self, now_unix_ms: i64) -> bool {
        let moved = now_unix_ms.saturating_sub(self.seen_unix_ms);
        self.seen_unix_ms = now_unix_ms;
        if (-DAY_MS..=Self::AHEAD).contains(&moved) {
            let ran = self.ran_ms.saturating_add(moved.max(0));
            self.ran_ms = ran.min(Self::SETTLES);
        } else {
            // What it ran before says nothing of a clock that was moved: the wrong one
            // would need only the rest of the week.
            self.ran_ms = 0;
        }
        self.settled()
    }
}

/// A source of wall-clock time.
pub trait WallClock: Send + Sync {
    /// Now.
    fn now(&self) -> WallTime;
}

/// The system wall clock with the local time given as UTC. Platform code supplies a
/// clock that knows the time zone; this one keeps tests and other systems working.
#[derive(Clone, Copy, Debug, Default)]
pub struct UtcWallClock;

impl WallClock for UtcWallClock {
    fn now(&self) -> WallTime {
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        WallTime {
            unix_ms,
            local: CivilTime::from_unix(unix_ms.div_euclid(1000), 0),
        }
    }
}

/// A wall clock stuck at one reading, for tests.
#[derive(Clone, Copy, Debug)]
pub struct FixedWallClock(pub WallTime);

impl WallClock for FixedWallClock {
    fn now(&self) -> WallTime {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::{CivilTime, ClockWatch, DAY_MS};

    /// Looks at the clock each day of `days`: the days it is believed on.
    fn believed(watch: &mut ClockWatch, days: impl Iterator<Item = i64>) -> Vec<i64> {
        days.filter(|d| watch.look(1_800_000_000_000 + d * DAY_MS))
            .collect()
    }

    #[test]
    fn a_clock_is_believed_a_week_after_it_jumps() {
        let mut w = ClockWatch::default();
        assert_eq!(believed(&mut w, 0..10), [7, 8, 9], "never seen before");
        // A long weekend is no jump; a wrong year is, and so is putting it right.
        assert_eq!(believed(&mut w, 12..14), [12, 13]);
        assert!(believed(&mut w, 4000..4007).is_empty());
        assert_eq!(believed(&mut w, 14..23), [21, 22]);
        // Set back: a jump too. An hour back (a time zone, a small correction) is not.
        assert!(believed(&mut w, -4000..-3995).is_empty());
        let mut w = ClockWatch::default();
        let _ = believed(&mut w, 0..10);
        assert!(w.look(1_800_000_000_000 + 9 * DAY_MS - DAY_MS / 24));
    }

    /// A month typed wrong in the first week is not the week itself.
    #[test]
    fn a_jump_while_the_clock_settles_is_no_week_seen() {
        for ahead in [8, 20, 30, 31, 4000] {
            let mut w = ClockWatch::default();
            let _ = believed(&mut w, 0..1);
            assert!(believed(&mut w, ahead..ahead + 7).is_empty(), "{ahead}");
            assert_eq!(believed(&mut w, ahead + 7..ahead + 8), [ahead + 7]);
        }
        // Nor does what was seen before one count, whatever kept the clock away.
        let after = |then: std::ops::Range<i64>| {
            let mut w = ClockWatch::default();
            let _ = believed(&mut w, 0..6);
            believed(&mut w, then)
        };
        assert_eq!(after(19..27), [26]);
        assert_eq!(after(100..108), [107]);
        assert_eq!(after(-10..-2), [-3]);
    }

    /// The date set ahead for a game when the week is nearly over: the wrong clock
    /// needs a week of its own, not the hour that was left.
    #[test]
    fn a_jump_as_the_week_ends_starts_it_over() {
        let hour = |h: i64| 1_800_000_000_000 + h * DAY_MS / 24;
        for ahead in [4, 14, 30] {
            let mut w = ClockWatch::default();
            assert!((0..7 * 24 - 2).all(|h| !w.look(hour(h))));
            let wrong = |h: i64| hour(ahead * 24 + 7 * 24 + h);
            let hours = (0..7 * 24).find(|h| w.look(wrong(*h)));
            assert_eq!(hours, None, "{ahead} days ahead");
            assert!(w.look(wrong(7 * 24)));
        }
    }

    /// A PC used less often than every three days never settles its clock.
    #[test]
    fn a_seldom_used_pc_s_clock_never_settles() {
        let settles = |days: &mut dyn Iterator<Item = i64>| {
            let mut w = ClockWatch::default();
            !believed(&mut w, days).is_empty()
        };
        assert!(settles(&mut (0..10).map(|i| i * 3)));
        assert!(!settles(&mut (0..100).map(|i| i * 4)));
        assert!(!settles(&mut (0..100).flat_map(|i| [
            i * 7,
            i * 7 + 1,
            i * 7 + 2
        ])));
        let mut w = ClockWatch::default();
        // The ends of the range overflow nothing.
        for now in [i64::MIN, i64::MAX, 0, i64::MIN] {
            let _ = w.look(now);
        }
    }

    #[test]
    fn parses_what_it_prints() {
        let t = CivilTime::from_unix(1_795_183_402, 60);
        assert_eq!(CivilTime::parse(&t.to_string()), Some(t));
        assert_eq!(CivilTime::parse("2026-13-01T00:00:00"), None);
        assert_eq!(CivilTime::parse("2026-12-01 00:00:00"), None);
        assert_eq!(CivilTime::parse("2026-12-01T00:00"), None);
    }

    #[test]
    fn converts_known_instants() {
        assert_eq!(
            CivilTime::from_unix(0, 0).to_string(),
            "1970-01-01T00:00:00"
        );
        // 2026-11-20 14:03:22 UTC.
        let t = CivilTime::from_unix(1_795_183_402, 0);
        assert_eq!(t.to_string(), "2026-11-20T14:03:22");
        assert_eq!(t.file_stem(), "2026-11-20_14-03-22");
        // Leap day, and an offset that crosses midnight backwards.
        assert_eq!(
            CivilTime::from_unix(951_782_400, 0).to_string(),
            "2000-02-29T00:00:00"
        );
        assert_eq!(
            CivilTime::from_unix(951_782_400, -60).to_string(),
            "2000-02-28T23:00:00"
        );
        assert_eq!(t.minus_seconds(50_603).to_string(), "2026-11-19T23:59:59");
        assert_eq!(
            CivilTime::from_unix(951_782_400, 0)
                .minus_seconds(1)
                .to_string(),
            "2000-02-28T23:59:59"
        );
    }
}
