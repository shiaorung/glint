//! Wall-clock time, for file names and sidecars only. Ordering, durations and motion
//! use the monotonic [`crate::clock::Clock`]; this one can jump when the user changes
//! the time.

use std::fmt;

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
    use super::CivilTime;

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
