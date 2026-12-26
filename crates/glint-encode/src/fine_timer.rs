//! Fine timing for encoders that sleep between looks at their own hardware.
//!
//! A maker's Media Foundation encoder may wait in 1 ms sleeps. Windows rounds
//! those up to its 15.6 ms tick unless the process asks for a finer one, and
//! Windows 11 ignores the asking from a process that shows no window, as the
//! service does, unless the process also says it means it. Rounded up, AMD's makes
//! 32 frames a second of H.264 at 1080p instead of 200.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetProcessInformation,
};

const STATE_SIZE: u32 = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;

/// Says this process is never throttled in `ways` (`free`), or leaves them to
/// Windows. The other ways stay as they were said.
pub fn unthrottled(ways: u32, free: bool) -> windows::core::Result<()> {
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: 0,
    };
    // SAFETY: the pseudo handle of this process is always valid; the state is a
    // plain struct of the size given, written during the call. Unread, it says
    // nothing yet, as a new process.
    let _ = unsafe {
        GetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw mut state).cast(),
            STATE_SIZE,
        )
    };
    state.Version = PROCESS_POWER_THROTTLING_CURRENT_VERSION;
    state.StateMask &= !ways;
    if free {
        state.ControlMask |= ways;
    } else {
        state.ControlMask &= !ways;
    }
    // SAFETY: as above; the state is read during the call.
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            STATE_SIZE,
        )
    }
}

/// While one is held, this process's 1 ms sleeps take about 1 ms.
pub struct FineTimer(());

impl FineTimer {
    /// Asks for it. A step Windows refuses is logged: the encoder still works,
    /// slower. (Windows 10 knows no exemption, and needs none.)
    pub fn hold() -> Self {
        if let Err(error) = unthrottled(PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, true) {
            tracing::debug!(%error, "timer exemption not taken");
        }
        // SAFETY: no preconditions; ended once, when this is dropped.
        let asked = unsafe { timeBeginPeriod(1) };
        if asked != 0 {
            tracing::warn!(asked, "fine timer refused");
        }
        Self(())
    }
}

impl Drop for FineTimer {
    fn drop(&mut self) {
        // SAFETY: ends the period begun in `hold`, once.
        let _ = unsafe { timeEndPeriod(1) };
    }
}

#[cfg(test)]
mod tests {
    use super::{FineTimer, unthrottled};
    use std::time::{Duration, Instant};
    use windows::Win32::System::Threading::{PROCESS_POWER_THROTTLING_EXECUTION_SPEED, Sleep};

    /// The middle of several 1 ms sleeps, as an encoder's own thread takes them
    /// (the standard library's sleep has a fine timer of its own).
    fn sleep_of_one() -> Duration {
        let mut took: Vec<Duration> = (0..31)
            .map(|_| {
                let start = Instant::now();
                // SAFETY: no preconditions.
                unsafe { Sleep(1) };
                start.elapsed()
            })
            .collect();
        took.sort_unstable();
        took[took.len() / 2]
    }

    #[test]
    fn a_held_timer_makes_short_sleeps_short_whatever_else_is_said_after() {
        let _fine = FineTimer::hold();
        let took = sleep_of_one();
        assert!(took < Duration::from_millis(8), "{took:?}");
        // The priority setting says its own way after: the timer's stays said.
        unthrottled(PROCESS_POWER_THROTTLING_EXECUTION_SPEED, true).expect("said");
        unthrottled(PROCESS_POWER_THROTTLING_EXECUTION_SPEED, false).expect("left");
        let took = sleep_of_one();
        assert!(took < Duration::from_millis(8), "{took:?}");
    }
}
