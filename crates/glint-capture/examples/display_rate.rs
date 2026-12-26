//! Dev check, never shipped: how many new frames a second the main display gives.
//!
//! `cargo run -p glint-capture --release --example display_rate -- [fps] [asked]`
//!
//! Captures the main display for five seconds as a clip at `fps` (60) does, asking for
//! the newest frame at each tick, and prints how many were new. Keep something moving
//! all over that display meanwhile, at its full rate: Windows sends a frame only when
//! the picture changes. `asked` is the rate Windows is asked for, `fps` unless given:
//! 31 stands for the 16 ms it keeps to by itself, to compare with. Uses the GPU: run it
//! when no game is.
#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: one query for the main display")]
fn main() -> Result<(), String> {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use glint_capture::CaptureSource;
    use glint_capture::wgc::{Target, Wgc};
    use glint_core::clock::SystemClock;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};

    const RUN: Duration = Duration::from_secs(5);
    let mut rates = std::env::args().skip(1).map(|a| a.parse::<u32>());
    let mut rate = |or: u32| rates.next().unwrap_or(Ok(or)).map_err(|e| e.to_string());
    let fps = rate(60)?.max(1);
    let asked = rate(fps)?;
    let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
    // SAFETY: a plain query; the origin is always on the main display.
    let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    let target = Target::Monitor(monitor.0 as isize);
    let clock = Arc::new(SystemClock::new());
    let mut display =
        Wgc::start(&device, target, false, asked, clock).map_err(|e| e.to_string())?;

    let tick = Duration::from_secs(1) / fps;
    let start = Instant::now();
    let (mut ticks, mut new, mut repeats, mut longest) = (0u32, 0u32, 0u32, 0u32);
    while start.elapsed() < RUN {
        std::thread::sleep((start + tick * ticks).saturating_duration_since(Instant::now()));
        ticks += 1;
        if display.latest().map_err(|e| e.to_string())?.is_some() {
            new += 1;
            repeats = 0;
        } else {
            repeats += 1;
            longest = longest.max(repeats);
        }
    }
    println!(
        "{} at {:?}, asked for {asked}: {:.1} new frames a second; {new} of {ticks} ticks, \
         longest {longest} without one",
        display.describe(),
        display.size(),
        f64::from(new) / start.elapsed().as_secs_f64(),
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    println!("Windows only");
}
