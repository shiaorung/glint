//! Dev tool (Windows): plays a clip through the player engine
//! with no window, and solos each track in turn on a timer, so its sound can be
//! recorded (`sources loopback <pid> <s> <raw>`) and checked for clicks.
//! Nothing is typed anywhere. Not shipped.
//!
//! `play <clip.mp4> <tracks>`: plays from the start; at 2 s solos the second
//! track, at 3.5 s both again, at 5 s the first alone, at 6.5 s both, stops at 8 s.
//! Video frames are decoded and handed to wgpu all the while.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::time::{Duration, Instant};

    use glint_player::Mix;
    use glint_player::win::Engine;
    use glint_ui::gpu::{Gpu, Renderer};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(path), Some(tracks)) = (
        args.first(),
        args.get(1).and_then(|s| s.parse::<usize>().ok()),
    ) else {
        println!("usage: play <clip.mp4> <tracks>");
        return std::process::ExitCode::from(2);
    };
    let gpu = match Gpu::new(Gpu::instance(), None) {
        Ok(gpu) => gpu,
        Err(error) => {
            println!("no GPU: {error}");
            return std::process::ExitCode::from(1);
        }
    };
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Bgra8UnormSrgb);
    let mut mix = Mix::new(tracks);
    let gains = |mix: &Mix| (0..tracks).map(|i| mix.gain(i)).collect::<Vec<f32>>();
    let mut engine = match Engine::open(std::path::Path::new(path), &gpu, 1, gains(&mix)) {
        Ok(engine) => engine,
        Err(error) => {
            println!("cannot open: {error}");
            return std::process::ExitCode::from(1);
        }
    };
    let start = Instant::now();
    engine.sync(Duration::ZERO, true, 1.0, 1.0);
    let mut steps: Vec<(f64, &str)> = vec![
        (2.0, "solo 2"),
        (3.5, "both"),
        (5.0, "solo 1"),
        (6.5, "both"),
        (8.0, "stop"),
    ];
    steps.reverse();
    let mut frames = 0u32;
    let mut last = None;
    while let Some(&(at, what)) = steps.last() {
        let now = start.elapsed();
        if now.as_secs_f64() >= at {
            steps.pop();
            match what {
                "solo 2" => mix.toggle_solo(1),
                "solo 1" => mix.toggle_solo(0),
                "both" => mix.solo = None,
                _ => {
                    engine.sync(now, false, 1.0, 1.0);
                    break;
                }
            }
            engine.gains(gains(&mix));
            println!("{:.3} s {what}", now.as_secs_f64());
        }
        if let Some(handed) = {
            let _ = engine.frame(&gpu, &mut renderer, now);
            engine.handed()
        } && last != Some(handed)
        {
            last = Some(handed);
            frames += 1;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    println!(
        "{frames} frames handed to wgpu in {:.1} s",
        start.elapsed().as_secs_f64()
    );
    std::process::ExitCode::SUCCESS
}

#[cfg(not(windows))]
fn main() {}
