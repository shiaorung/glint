//! Dev tool (Windows): plays one video file or video capture device
//! as a Studio source does for a few seconds on a fresh device, and
//! reports what it delivered: the frames each half second, their size, and the color
//! at their middle, so decode or reading, upload, readback and looping can be checked
//! against a file of known colors. Usage: `video_check <file> [seconds]` or
//! `video_check --device <name> [seconds]`. Not shipped. Uses the GPU: run it when no
//! game is. A device turns its camera's light on.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to the terminal")]

#[cfg(windows)]
fn main() -> Result<(), String> {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use glint_capture::CaptureSource;
    use glint_core::clock::{Clock, SystemClock};
    use glint_service::win::device::Device;
    use glint_service::win::video_file::VideoFile;

    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let device_named = args.first().is_some_and(|a| a == "--device");
    if device_named {
        args.remove(0);
    }
    let path = args
        .first()
        .ok_or("usage: video_check [--device] <file or name> [seconds]")?;
    let run_for = args
        .get(1)
        .and_then(|s| s.parse::<f64>().ok())
        .map_or(Duration::from_secs(5), Duration::from_secs_f64);
    let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let mut video: Box<dyn CaptureSource<Image = _>> = if device_named {
        Box::new(Device::open(&device, path, clock).map_err(|e| e.to_string())?)
    } else {
        Box::new(VideoFile::open(&device, path, clock).map_err(|e| e.to_string())?)
    };
    println!("{}", video.describe());
    let started = Instant::now();
    let (mut frames, mut last_report) = (0u32, Duration::ZERO);
    while started.elapsed() < run_for {
        match video.latest() {
            Ok(Some(frame)) => {
                frames += 1;
                let at = started.elapsed();
                if at >= last_report + Duration::from_millis(500) {
                    last_report = at;
                    let read = video.thumbnail(&frame.image, glint_capture::THUMBNAIL);
                    let middle = read.and_then(glint_capture::waited).map(|t| {
                        let [b, g, r, _] = t.pixel(t.width / 2, t.height / 2);
                        format!("#{r:02X}{g:02X}{b:02X} ({}x{} read)", t.width, t.height)
                    });
                    println!(
                        "{:>5.2} s: {frames:>3} frames, {}x{}, middle {}",
                        at.as_secs_f64(),
                        frame.width,
                        frame.height,
                        middle.unwrap_or_else(|| "not read".into())
                    );
                }
            }
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    println!(
        "{frames} frames in {:.2} s",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
