//! Dev tool (Windows): how long the player takes to seek to a frame (the target
//! is under 100 ms with a 1 s keyframe interval). Not shipped.
//!
//! `seek <clip.mp4> <seconds> <fps> [seeks]` opens the clip with no window, silent,
//! and seeks to pseudo-random frames. For each it times the seek order until the
//! frame covering the target is decoded and handed to wgpu, and checks that frame
//! is the right one: its time at or before the target, less than a frame before.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::time::{Duration, Instant};

    use glint_player::win::Engine;
    use glint_ui::gpu::{Gpu, Renderer};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(path), Some(seconds), Some(fps)) = (
        args.first(),
        args.get(1).and_then(|s| s.parse::<f64>().ok()),
        args.get(2).and_then(|s| s.parse::<u32>().ok()),
    ) else {
        println!("usage: seek <clip.mp4> <seconds> <fps> [seeks]");
        return std::process::ExitCode::from(2);
    };
    let seeks: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(40);
    let gpu = match Gpu::new(Gpu::instance(), None) {
        Ok(gpu) => gpu,
        Err(error) => {
            println!("no GPU: {error}");
            return std::process::ExitCode::from(1);
        }
    };
    println!("{}", gpu.describe());
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Bgra8UnormSrgb);
    let opened = Instant::now();
    let mut engine = match Engine::open(std::path::Path::new(path), &gpu, 1, vec![0.0; 8]) {
        Ok(engine) => engine,
        Err(error) => {
            println!("cannot open: {error}");
            return std::process::ExitCode::from(1);
        }
    };
    while engine.settling() && opened.elapsed() < Duration::from_secs(10) {
        let _ = engine.frame(&gpu, &mut renderer, Duration::ZERO);
        std::thread::sleep(Duration::from_micros(500));
    }
    println!("open {:.1} ms", opened.elapsed().as_secs_f64() * 1000.0);
    let frame = Duration::from_nanos(1_000_000_000 / u64::from(fps.max(1)));
    let frames = (seconds * f64::from(fps)) as u64;
    // A fixed pseudo-random sequence (an LCG), so runs compare.
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    let mut times = Vec::new();
    let mut lost = 0;
    for _ in 0..seeks {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let n = (x >> 33) % frames.saturating_sub(1).max(1);
        // Halfway into frame n: the frame covering it is n.
        let target = frame * u32::try_from(n).unwrap_or(0) + frame / 2;
        let start = Instant::now();
        engine.sync(target, false, 1.0, 1.0);
        loop {
            let _ = engine.frame(&gpu, &mut renderer, target);
            // The picture before it shows until the one asked for is there.
            let covers = |at: Duration| at <= target && target < at + frame;
            if engine.handed().is_some_and(covers) {
                times.push(start.elapsed().as_secs_f64() * 1000.0);
                break;
            }
            if start.elapsed() > Duration::from_secs(3) {
                lost += 1;
                println!("frame {n}: {:?} shows for {target:?}", engine.handed());
                break;
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }
    times.sort_by(f64::total_cmp);
    let pick = |p: f64| {
        times
            .get(((times.len().max(1) - 1) as f64 * p) as usize)
            .copied()
            .unwrap_or(0.0)
    };
    println!(
        "{} seeks: p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms; not there in 3 s: {lost}",
        times.len(),
        pick(0.5),
        pick(0.95),
        pick(1.0)
    );
    std::process::ExitCode::SUCCESS
}

#[cfg(not(windows))]
fn main() {}
