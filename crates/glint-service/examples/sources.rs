//! Dev tool (Windows): runs one capture source alone for a few seconds and reports
//! what it delivered, so a failing source can be found in isolation. Usage:
//! `sources loopback <pid> [seconds] [raw.f32] | all-but <pid> [seconds] | mic |
//! camera | camera-encode | aac`. Not shipped. Loopback also lists when there was sound (offsets from its start), so
//! cues can be matched to what triggered them, and with a file name writes what it
//! heard there (stereo float, 48 kHz) for sample-level checks.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to the terminal")]

#[cfg(windows)]
fn main() -> Result<(), String> {
    use std::sync::Arc;
    use std::time::Duration;

    use glint_core::clock::{Clock, SystemClock};
    use glint_encode::audio::AudioEncoder;
    use glint_encode::mf::MfAac;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let run_for = args
        .get(2)
        .and_then(|s| s.parse::<f64>().ok())
        .map_or(Duration::from_secs(3), Duration::from_secs_f64);
    match args.first().map(String::as_str) {
        Some(kind @ ("loopback" | "all-but" | "mic")) => listen(kind, &args, &clock, run_for)?,
        Some("aac") => {
            let mut aac = MfAac::new(160_000).map_err(|e| e.to_string())?;
            let mut packets = 0;
            for _ in 0..200 {
                packets += aac.encode(&[0.1f32; 960]).map_err(|e| e.to_string())?.len();
            }
            println!("aac: {packets} packets from 96000 frames");
        }
        Some(kind @ ("camera" | "camera-encode")) => {
            camera(kind == "camera-encode", &clock, run_for)?;
        }
        _ => {
            return Err(
                "usage: sources loopback <pid> | all-but <pid> | mic | camera | camera-encode | aac"
                    .into(),
            );
        }
    }
    Ok(())
}

/// Reads the mic, the sound of process `args[1]` and its children (`loopback`), or
/// everything but it (`all-but`), for `run_for`.
#[cfg(windows)]
fn listen(
    kind: &str,
    args: &[String],
    clock: &std::sync::Arc<dyn glint_core::clock::Clock>,
    run_for: std::time::Duration,
) -> Result<(), String> {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use glint_audio::AudioSource;
    use glint_audio::capture::Capture;

    let pid = || args.get(1).and_then(|p| p.parse().ok()).ok_or("pid");
    let mut source = match kind {
        "mic" => Capture::input("", Arc::clone(clock)),
        "loopback" => Capture::process_tree(pid()?, Arc::clone(clock)),
        _ => Capture::all_but(pid()?, Arc::clone(clock)),
    }
    .map_err(|e| e.to_string())?;
    println!("open: {}", source.describe());
    let started = Instant::now();
    let start = clock.now();
    let (mut blocks, mut frames, mut loudest, mut ages) = (0, 0usize, 0.0f32, Vec::new());
    // Spans of sound: (from s, to s, peak).
    let mut spans: Vec<(f64, f64, f32)> = Vec::new();
    let mut raw: Vec<u8> = Vec::new();
    let keep = args.get(3).map(std::path::PathBuf::from);
    while started.elapsed() < run_for {
        for block in source
            .read(Duration::from_millis(20))
            .map_err(|e| e.to_string())?
        {
            blocks += 1;
            frames += block.samples.len() / 2;
            if keep.is_some() {
                raw.extend(block.samples.iter().flat_map(|s| s.to_le_bytes()));
            }
            let peak = block.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            loudest = loudest.max(peak);
            ages.push(clock.now().saturating_since(block.time).as_secs_f64() * 1000.0);
            let at = block.time.saturating_since(start).as_secs_f64();
            let until = at + (block.samples.len() / 2) as f64 / 48_000.0;
            if peak > 0.002 {
                match spans.last_mut() {
                    Some(span) if at - span.1 < 0.15 => {
                        span.1 = until;
                        span.2 = span.2.max(peak);
                    }
                    _ => spans.push((at, until, peak)),
                }
            }
        }
    }
    for (from, to, peak) in &spans {
        println!("sound {from:.2}..{to:.2} s peak {peak:.3}");
    }
    if let Some(path) = keep {
        std::fs::write(&path, &raw).map_err(|e| e.to_string())?;
        println!("raw {} frames to {}", raw.len() / 8, path.display());
    }
    ages.sort_by(f64::total_cmp);
    println!(
        "{blocks} blocks, {frames} frames ({:.2} s), loudest {loudest:.3}, block age ms p50 {:.1} max {:.1}",
        frames as f64 / 48_000.0,
        ages.get(ages.len() / 2).copied().unwrap_or(0.0),
        ages.last().copied().unwrap_or(0.0)
    );
    Ok(())
}

/// Reads the camera for `run_for`, encoding what it delivers when `encode`.
#[cfg(windows)]
fn camera(
    encode: bool,
    clock: &std::sync::Arc<dyn glint_core::clock::Clock>,
    run_for: std::time::Duration,
) -> Result<(), String> {
    use std::sync::Arc;
    use std::time::Instant;

    use glint_capture::CaptureSource;
    use glint_capture::camera::Camera;

    let mut camera =
        Camera::open("", 1280, 720, 30, Arc::clone(clock)).map_err(|e| e.to_string())?;
    println!("open: {} {:?}", camera.describe(), camera.mode());
    let mut encoder = if encode {
        use glint_core::config::Encode;
        use glint_core::media::Codec;
        let (w, h, fps) = camera.mode();
        let encode = Encode {
            codec: Codec::H264,
            ..Encode::default()
        };
        let settings = glint_encode::Settings::from_config(&encode, w & !1, h & !1, fps);
        let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
        let inner =
            glint_encode::gpu::open(&device, glint_core::config::EncoderChoice::Auto, settings)
                .map_err(|e| e.to_string())?;
        Some(glint_encode::upload::Upload::new(&device, inner).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let started = Instant::now();
    let (mut frames, mut ages, mut packets) = (0, Vec::new(), 0);
    while started.elapsed() < run_for {
        if let Some(frame) = camera.latest().map_err(|e| e.to_string())? {
            frames += 1;
            ages.push(clock.now().saturating_since(frame.time).as_secs_f64() * 1000.0);
            if let Some(e) = encoder.as_mut() {
                use glint_encode::Encoder;
                e.encode(&frame.image, frame.time, frames % 30 == 1)
                    .map_err(|e| e.to_string())?;
                while e.receive().map_err(|e| e.to_string())?.is_some() {
                    packets += 1;
                }
            }
        }
    }
    ages.sort_by(f64::total_cmp);
    println!(
        "{frames} frames in 3 s, {packets} packets, frame age ms p50 {:.1} max {:.1}",
        ages.get(ages.len() / 2).copied().unwrap_or(0.0),
        ages.last().copied().unwrap_or(0.0)
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
