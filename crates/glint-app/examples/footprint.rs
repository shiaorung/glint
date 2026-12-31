//! Dev measurement (GPU, no window): what the app holds as it opens and draws each
//! tab offscreen over a library of 54 clips, as `Gpu::new` and the renderer make
//! it. Prints the time to open the device and build the renderer, wgpu's allocator
//! report after each step, the CPU's time per frame to build each tab's scene and to
//! record its draw, and the GPU's time per frame; then waits, so the process
//! can be measured from outside (private memory, the GPU's dedicated and shared
//! memory). With `out`, each tab's last frame is written there
//! as raw BGRA, to compare two builds pixel by pixel. Not shipped.
//!
//! `cargo run --release -p glint-app --example footprint -- [stop] [width] [height] [out]`
//! where `stop` is `device`, `renderer`, `library`, a tab's name, `live` (Studio
//! drawing a new game frame each draw), or `-` for all.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_app::app::{App, Tab};
use glint_app::view::{Layout, view};
use glint_core::clock::Timestamp;
use glint_core::library::{Entry, Index};
use glint_core::profiles::Profiles;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::gpu::{FrameInput, Gpu, Renderer, Viewport};
use glint_ui::scene::Picture;
use glint_ui::text::Fonts;

const MB: f64 = 1024.0 * 1024.0;

/// After `step`: what wgpu's allocator holds; and when `step` is where to stop, a
/// pause to be measured, then the end.
fn report(step: &str, stop: &str, gpu: &Gpu) {
    let wgpu = gpu
        .device
        .generate_allocator_report()
        .map_or_else(String::new, |r| {
            format!(
                ", wgpu allocated {:.1} MB of {:.1} MB reserved",
                r.total_allocated_bytes as f64 / MB,
                r.total_reserved_bytes as f64 / MB
            )
        });
    println!("{step}{wgpu}");
    if step == stop {
        println!("pid {}: measure now", std::process::id());
        std::thread::sleep(Duration::from_secs(12));
        std::process::exit(0);
    }
}

/// 54 clips, each with a thumbnail the size the service makes them.
fn library(app: &mut App) {
    let mut index = Index::new("C:/Videos/Glint");
    for i in 0..54u32 {
        let day = 1 + i % 28;
        let id = format!("Clips/Game/2026-12-{day:02}_{:02}-00-00.mp4", i % 24);
        index.entries.push(Entry {
            id: id.clone(),
            game: "Game".into(),
            started_unix_ms: 1_796_000_000_000 - i64::from(i) * 3_600_000,
            started_local: format!("2026-12-{day:02}T{:02}:00:00", i % 24),
            duration_ms: 30_000,
            thumbnail: Some(format!("{id}.thumb.png")),
            ..Entry::default()
        });
    }
    index.sort();
    for (k, e) in index.entries.iter().enumerate() {
        let bgra: Vec<u8> = (0..480 * 270u32)
            .flat_map(|i| [(i % 251) as u8, (i % 113) as u8, k as u8, 255])
            .collect();
        if let Some(path) = e.thumbnail.clone() {
            let picture = Picture {
                key: 1000 + k as u64,
                width: 480,
                height: 270,
                bgra: Arc::from(bgra),
            };
            app.clips.thumbs.insert(path, Some(picture));
        }
    }
    app.clips.index = index;
    app.clips.fresh = true;
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let stop = args.get(1).cloned().unwrap_or_default();
    let w: u32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(1344);
    let h: u32 = args.get(3).and_then(|a| a.parse().ok()).unwrap_or(840);
    let started = Instant::now();
    let Ok(gpu) = Gpu::new(Gpu::instance(), None) else {
        println!("no GPU");
        return;
    };
    let device_ms = started.elapsed().as_secs_f64() * 1000.0;
    report("device", &stop, &gpu);
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let built = Instant::now();
    let mut renderer = Renderer::new(&gpu, format);
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let renderer_ms = built.elapsed().as_secs_f64() * 1000.0;
    println!("device {device_ms:.0} ms, renderer {renderer_ms:.0} ms");
    report("renderer", &stop, &gpu);
    let texture = target(&gpu, (w, h), format);
    let target = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let out = args.get(4);
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::with_system("");
    let mut app = App::new(None, Some(Profiles::default()), false, Timestamp::ZERO);
    library(&mut app);
    report("library", &stop, &gpu);
    let size = (f64::from(w), f64::from(h));
    let mut frame = 0u64;
    let mut draw = |app: &App, renderer: &mut Renderer, fonts: &mut Fonts| {
        let now = Timestamp::from_nanos((10_000 + frame * 16) * 1_000_000);
        let started = Instant::now();
        let layout = Layout::new(app, size, &tokens);
        let scene = view(app, &layout, now, &tokens, Theme::Dark, 1.0, fonts);
        let built = started.elapsed().as_secs_f64() * 1000.0;
        let viewport = Viewport {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
        };
        let input = FrameInput {
            sky: scene.sky,
            scenes: &[(scene, viewport)],
            overlay: &[],
            scale: 1.0,
            now,
            stand_ins: false,
        };
        let started = Instant::now();
        renderer.render(
            &gpu,
            &target,
            (w, h),
            &tokens,
            Theme::Dark,
            &input,
            Some(fonts),
        );
        let recorded = started.elapsed().as_secs_f64() * 1000.0;
        // As a window's present does: the GPU catches up before the next.
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        frame += 1;
        (built, recorded)
    };
    // Clips twice: the second time, back from System, shows what a return costs.
    for tab in [Tab::Studio, Tab::Clips, Tab::System, Tab::Clips] {
        app.tab = tab;
        let (mut built, mut recorded) = (Vec::new(), Vec::new());
        for _ in 0..30 {
            let (b, r) = draw(&app, &mut renderer, &mut fonts);
            built.push(b);
            recorded.push(r);
        }
        // The first frame of a tab reads glyphs and pictures in; the rest are its
        // steady cost.
        println!(
            "{tab:?} CPU per frame: scene {:.3} ms, draw {:.3} ms (median of 29 after the \
             first, whose draw took {:.3} ms)",
            median(&mut built[1..]),
            median(&mut recorded[1..]),
            recorded[0]
        );
        if let Some(out) = out {
            let path = format!("{out}-{tab:?}.bgra");
            match std::fs::write(&path, read_back(&gpu, &texture, (w, h))) {
                Ok(()) => println!("{path}"),
                Err(e) => println!("{path}: {e}"),
            }
        }
        report(&format!("{tab:?}"), &stop, &gpu);
    }
    live(&mut app, &mut renderer, &mut fonts, &mut draw);
    report("live", &stop, &gpu);
    if let Some(timer) = renderer.timer.as_mut() {
        timer.after_submit(&gpu.device);
        let mut ms: Vec<f64> = timer.take().map(|t| t.ms).collect();
        ms.sort_by(f64::total_cmp);
        if let Some(median) = ms.get(ms.len() / 2) {
            println!(
                "GPU per frame: median {median:.3} ms over {} frames",
                ms.len()
            );
        }
    }
    report("all", "all", &gpu);
}

/// The offscreen texture drawn into, as a window's would be, and read back.
fn target(gpu: &Gpu, (w, h): (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Studio with the game live: a new 960 by 540 frame each draw, under a new key,
/// as the lightest preview sends them.
fn live(
    app: &mut App,
    renderer: &mut Renderer,
    fonts: &mut Fonts,
    draw: &mut impl FnMut(&App, &mut Renderer, &mut Fonts) -> (f64, f64),
) {
    app.tab = Tab::Studio;
    let live: Arc<[u8]> = (0..960 * 540u32)
        .flat_map(|i| [(i % 241) as u8, (i % 97) as u8, 80, 255])
        .collect();
    let mut recorded = Vec::new();
    for n in 0..150u64 {
        app.game_frame = Some(Picture {
            key: 0x6A_0000_0000 + n,
            width: 960,
            height: 540,
            bgra: Arc::clone(&live),
        });
        recorded.push(draw(app, renderer, fonts).1);
    }
    println!(
        "live CPU per frame: draw {:.3} ms (median of 149 after the first)",
        median(&mut recorded[1..])
    );
}

/// The middle of `v`, sorted in place.
fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or_default()
}

/// The frame in `texture`, row after row, without the copy's padding.
fn read_back(gpu: &Gpu, texture: &wgpu::Texture, (w, h): (u32, u32)) -> Vec<u8> {
    let row = 4 * w;
    let padded =
        row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read back"),
        size: u64::from(padded * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let Ok(mapped) = buffer.slice(..).get_mapped_range() else {
        return Vec::new();
    };
    mapped
        .chunks(padded as usize)
        .flat_map(|r| &r[..row as usize])
        .copied()
        .collect()
}
