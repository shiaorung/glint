//! The local wall clock for file names.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use glint_core::calendar::{CivilTime, WallClock, WallTime};
use windows::Win32::System::SystemInformation::GetLocalTime;

/// Wall time with the local zone from Windows.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalWallClock;

impl WallClock for LocalWallClock {
    fn now(&self) -> WallTime {
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        // SAFETY: fills a plain struct with the local time.
        let t = unsafe { GetLocalTime() };
        WallTime {
            unix_ms,
            local: CivilTime {
                year: i32::from(t.wYear),
                month: t.wMonth as u8,
                day: t.wDay as u8,
                hour: t.wHour as u8,
                minute: t.wMinute as u8,
                second: t.wSecond as u8,
            },
        }
    }
}
