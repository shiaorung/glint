//! `glint-lab shot <motion> <t-ms> <out.png> [WxH]`: one GPU frame, offscreen, to PNG.
//! Shows the real glass without opening a window.

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use glint_core::fsx::atomic_write;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::gpu::{FrameInput, Gpu, Renderer, Viewport};
use glint_ui::motions;

pub(crate) fn run(
    tokens: &Tokens,
    name: &str,
    t_ms: &str,
    out: &Path,
    size: Option<&str>,
) -> ExitCode {
    let Some(motion) = motions::find(name) else {
        eprintln!("no motion named {name:?}");
        return ExitCode::from(2);
    };
    let Ok(t_ms) = t_ms.parse::<f64>() else {
        eprintln!("t-ms must be a number");
        return ExitCode::from(2);
    };
    let (w, h) = size
        .and_then(|s| s.split_once('x'))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .unwrap_or((1280u32, 800u32));
    let gpu = match Gpu::new(Gpu::instance(), None) {
        Ok(gpu) => gpu,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(1);
        }
    };
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb);
    let scene = motion.scene(tokens, Duration::from_secs_f64(t_ms / 1000.0));
    let viewport = Viewport::fit(motion.stage(), 0.0, 0.0, w as f32, h as f32);
    // The scene's own sky, with no stand-ins: the frame the app would draw, so it can
    // be laid beside the CPU raster's.
    let sky = scene.sky;
    let scenes = [(scene, viewport)];
    let input = FrameInput {
        scenes: &scenes,
        stand_ins: false,
        overlay: &[],
        sky,
        scale: viewport.scale,
        now: glint_core::clock::Timestamp::ZERO,
    };
    let Some(rgba) = renderer.render_to_rgba(&gpu, (w, h), tokens, Theme::Dark, &input, None)
    else {
        eprintln!("GPU readback failed");
        return ExitCode::from(1);
    };
    let Some(size) = tiny_skia::IntSize::from_wh(w, h) else {
        return ExitCode::from(1);
    };
    let png = tiny_skia::Pixmap::from_vec(rgba, size).and_then(|p| p.encode_png().ok());
    let Some(Ok(())) = png.map(|bytes| atomic_write(out, &bytes)) else {
        eprintln!("cannot write {}", out.display());
        return ExitCode::from(1);
    };
    println!(
        "{} at {t_ms} ms -> {} ({})",
        motion.name(),
        out.display(),
        gpu.describe()
    );
    ExitCode::SUCCESS
}
