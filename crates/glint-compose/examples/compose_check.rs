//! Dev check (Windows): composites one scene with the D3D11 compositor and the CPU
//! reference, compares them pixel by pixel, and times the GPU path at 1440p. The
//! scene has masks, a border, a crop, and turned, mirrored and boxed sources.
//! Then, for each downscale filter, the game alone drawn smaller:
//! the two compared, and the GPU timed drawing 1440p into 1080p.
//! Not shipped. Uses the GPU: run it when no game is. Usage: `compose_check`.

#![allow(clippy::print_stdout, reason = "a dev tool reporting to the terminal")]
#![cfg_attr(
    windows,
    expect(unsafe_code, reason = "Direct3D 11 is called through COM")
)]

#[cfg(windows)]
#[expect(
    clippy::too_many_lines,
    reason = "a dev check read top to bottom: the pixels, then the times"
)]
fn main() -> Result<(), String> {
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::sync::Arc;

    use glint_compose::cpu::CpuCompositor;
    use glint_compose::d3d11::D3d11Compositor;
    use glint_compose::{Compositor, Inputs, Live, Stamped};
    use glint_core::clock::Timestamp;
    use glint_core::config::ScaleFilter;
    use glint_core::media::Bgra;
    use glint_core::scene::{self, Anchor, Border, Kind, Placement, Shape, Source};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC,
        D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT, D3D11_SUBRESOURCE_DATA,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Device, ID3D11Query,
        ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    let pattern = |w: u32, h: u32, seed: u32| -> Bgra {
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let b = ((x * 255) / w.max(1)) as u8;
                let g = ((y * 255) / h.max(1)) as u8;
                let r = (((x / 8 + y / 8 + seed) % 2) * 200) as u8;
                data.extend_from_slice(&[b, g, r, 255]);
            }
        }
        Bgra {
            width: w,
            height: h,
            data: Arc::from(data),
        }
    };
    let desc = |w: u32, h: u32, usage, bind: u32, cpu: u32| D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    };
    let upload = |device: &ID3D11Device, image: &Bgra| -> Result<ID3D11Texture2D, String> {
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: image.data.as_ptr().cast(),
            SysMemPitch: image.width * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: the initial data holds `height` rows of `width * 4` bytes.
        unsafe {
            device.CreateTexture2D(
                &desc(
                    image.width,
                    image.height,
                    D3D11_USAGE_DEFAULT,
                    D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    0,
                ),
                Some(&init),
                Some(&mut texture),
            )
        }
        .map_err(|e| e.to_string())?;
        texture.ok_or_else(|| "no texture".into())
    };
    let read = |device: &ID3D11Device,
                texture: &ID3D11Texture2D,
                w: u32,
                h: u32|
     -> Result<Vec<u8>, String> {
        let mut staging = None;
        // SAFETY: a staging copy of a texture of the same size, mapped and read within
        // its rows, then unmapped.
        unsafe {
            device
                .CreateTexture2D(
                    &desc(w, h, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32),
                    None,
                    Some(&mut staging),
                )
                .map_err(|e| e.to_string())?;
            let staging = staging.ok_or("no staging")?;
            let context = device.GetImmediateContext().map_err(|e| e.to_string())?;
            context.CopyResource(&staging, texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                out.extend_from_slice(std::slice::from_raw_parts(row, w as usize * 4));
            }
            context.Unmap(&staging, 0);
            Ok(out)
        }
    };

    let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
    let mut gpu = D3d11Compositor::new(&device).map_err(|e| e.to_string())?;
    let mut cpu = CpuCompositor::default();

    let mut cam = Source::webcam();
    cam.border = Border {
        width: 0.006,
        color: "#C6FF3DCC".into(),
    };
    let mut circle = Source::webcam();
    circle.mask.shape = Shape::Circle;
    circle.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.05,
        y: 0.05,
        height: 0.3,
        width: 0.0,
    };
    circle.opacity = 0.8;
    let mut chamfer = Source::webcam();
    chamfer.mask = glint_core::scene::Mask {
        shape: Shape::Chamfer,
        radius: 0.2,
    };
    chamfer.crop.left = 0.2;
    chamfer.placement = Placement {
        anchor: Anchor::Top,
        x: 0.0,
        y: 0.1,
        height: 0.2,
        width: 0.0,
    };
    // Turned a little, mirrored, in a wide box it fills from its right.
    let mut tilted = Source::webcam();
    tilted.mask = glint_core::scene::Mask {
        shape: Shape::Rounded,
        radius: 0.15,
    };
    tilted.placement = Placement {
        anchor: Anchor::Left,
        x: 0.1,
        y: 0.0,
        height: 0.25,
        width: 0.6,
    };
    tilted.transform = glint_core::scene::Transform {
        rotation: -17.5,
        flip_x: true,
        flip_y: false,
        bounds: glint_core::scene::Bounds::Fill,
        align: Anchor::Right,
        locked: false,
    };
    // A quarter turn and upside down, fitted in a square box.
    let mut quarter = Source::webcam();
    quarter.placement = Placement {
        anchor: Anchor::BottomLeft,
        x: 0.05,
        y: 0.05,
        height: 0.3,
        width: 0.3,
    };
    quarter.transform.rotation = 90.0;
    quarter.transform.flip_y = true;
    quarter.transform.bounds = glint_core::scene::Bounds::Fit;
    let sources = vec![Source::game(), cam, circle, chamfer, tilted, quarter];

    let mut worst = 0u8;
    let mut off = 0usize;
    // Small frames for the pixel comparison (the CPU path is slow), then 1440p for time.
    for (frame, game_size) in [
        ((320u32, 180u32), (640u32, 360u32)),
        ((256, 256), (200, 150)),
    ] {
        let game = pattern(game_size.0, game_size.1, 0);
        let webcam = Stamped {
            time: Timestamp::from_nanos(1),
            value: pattern(160, 90, 1),
        };
        let images = BTreeMap::new();
        let inputs = Inputs {
            webcam: Some(&webcam),
            images: &images,
            sources: &sources,
        };
        let layers = scene::layers(&sources, frame, |_, s| match s.kind {
            Kind::Game => Some(game_size),
            Kind::Webcam => Some((160, 90)),
            Kind::Image
            | Kind::Display
            | Kind::Window
            | Kind::Color
            | Kind::Text
            | Kind::Slideshow
            | Kind::Video
            | Kind::Device => None,
        });
        let none = BTreeMap::new();
        let expected = cpu
            .compose(
                frame,
                &layers,
                &Live {
                    game: &game,
                    captures: &none,
                },
                &inputs,
            )
            .map_err(|e| e.to_string())?;
        let texture = upload(&device, &game)?;
        let none = BTreeMap::new();
        let out = gpu
            .compose(
                frame,
                &layers,
                &Live {
                    game: &texture,
                    captures: &none,
                },
                &inputs,
            )
            .map_err(|e| e.to_string())?;
        let got = read(&device, &out, frame.0, frame.1)?;
        let (w, o) = difference(&expected.data, &got);
        (worst, off) = (worst.max(w), off + o);
        println!(
            "{}x{} from {}x{}: worst channel difference {worst}, channels off by more than 2: {off}",
            frame.0, frame.1, game_size.0, game_size.1
        );
    }

    // Time: 1440p game into a 1440p frame with the camera, as a clip would.
    let frame = (2560u32, 1440u32);
    let game = upload(&device, &pattern(2560, 1440, 0))?;
    let images = BTreeMap::new();
    // SAFETY: returns the device's context with a new reference.
    let context = unsafe { device.GetImmediateContext() }.map_err(|e| e.to_string())?;
    let query = |kind| -> Result<ID3D11Query, String> {
        let mut q = None;
        // SAFETY: a plain query description; out parameter valid.
        unsafe {
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: kind,
                    MiscFlags: 0,
                },
                Some(&mut q),
            )
        }
        .map_err(|e| e.to_string())?;
        q.ok_or_else(|| "no query".to_owned())
    };
    // Polls a query until it writes non-zero data (S_FALSE leaves it untouched).
    let wait = |q: &ID3D11Query, out: *mut c_void, size: usize, ready: &dyn Fn() -> bool| {
        for _ in 0..100_000 {
            // SAFETY: `out` points at `size` writable bytes.
            let _ = unsafe { context.GetData(q, Some(out), size as u32, 0) };
            if ready() {
                return;
            }
            std::thread::yield_now();
        }
    };
    // One draw's GPU time in ms, unless the timer's reading is disjoint or empty.
    let timed = |draw: &mut dyn FnMut() -> Result<(), String>| -> Result<Option<f64>, String> {
        let (disjoint, begin, end) = (
            query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
            query(D3D11_QUERY_TIMESTAMP)?,
            query(D3D11_QUERY_TIMESTAMP)?,
        );
        // SAFETY: queries created on this device, ended in order on its context.
        unsafe {
            context.Begin(&disjoint);
            context.End(&begin);
        }
        draw()?;
        // SAFETY: as above.
        unsafe {
            context.End(&end);
            context.End(&disjoint);
            context.Flush();
        }
        let dj = std::cell::Cell::new(D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default());
        let (t0, t1) = (std::cell::Cell::new(0u64), std::cell::Cell::new(0u64));
        wait(
            &disjoint,
            dj.as_ptr().cast(),
            size_of::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>(),
            &|| dj.get().Frequency != 0,
        );
        wait(&begin, t0.as_ptr().cast(), 8, &|| t0.get() != 0);
        wait(&end, t1.as_ptr().cast(), 8, &|| t1.get() != 0);
        let dj = dj.get();
        Ok(
            (!dj.Disjoint.as_bool() && dj.Frequency != 0 && t1.get() > t0.get())
                .then(|| (t1.get() - t0.get()) as f64 * 1000.0 / dj.Frequency as f64),
        )
    };
    let mut times = Vec::new();
    for n in 0..240u64 {
        let webcam = Stamped {
            time: Timestamp::from_nanos(n + 1),
            value: pattern(1280, 720, (n % 2) as u32),
        };
        let inputs = Inputs {
            webcam: Some(&webcam),
            images: &images,
            sources: &sources,
        };
        let layers = scene::layers(&sources, frame, |_, s| match s.kind {
            Kind::Game => Some(frame),
            Kind::Webcam => Some((1280, 720)),
            Kind::Image
            | Kind::Display
            | Kind::Window
            | Kind::Color
            | Kind::Text
            | Kind::Slideshow
            | Kind::Video
            | Kind::Device => None,
        });
        let none = BTreeMap::new();
        let ms = timed(&mut || {
            gpu.compose(
                frame,
                &layers,
                &Live {
                    game: &game,
                    captures: &none,
                },
                &inputs,
            )
            .map(drop)
            .map_err(|e| e.to_string())
        })?;
        times.extend(ms.filter(|_| n >= 8));
    }
    times.sort_by(f64::total_cmp);
    println!(
        "1440p frame with a new 720p camera frame each time, GPU time (upload and draw): p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms ({} frames)",
        pct(&times, 0.5),
        pct(&times, 0.99),
        times[times.len() - 1],
        times.len()
    );

    // Each downscale filter: the game alone into a smaller frame.
    let alone = vec![Source::game()];
    let images = BTreeMap::new();
    let inputs = Inputs {
        webcam: None,
        images: &images,
        sources: &alone,
    };
    let (none, no_textures) = (BTreeMap::new(), BTreeMap::new());
    for filter in ScaleFilter::ALL {
        let mut cpu = CpuCompositor { filter };
        let mut gpu = D3d11Compositor::new(&device)
            .map_err(|e| e.to_string())?
            .with_filter(filter);
        let (frame, size) = ((480u32, 270u32), (640u32, 360u32));
        let picture = pattern(size.0, size.1, 0);
        let layers = scene::layers(&alone, frame, |_, _| Some(size));
        let expected = cpu
            .compose(
                frame,
                &layers,
                &Live {
                    game: &picture,
                    captures: &none,
                },
                &inputs,
            )
            .map_err(|e| e.to_string())?;
        let texture = upload(&device, &picture)?;
        let out = gpu
            .compose(
                frame,
                &layers,
                &Live {
                    game: &texture,
                    captures: &no_textures,
                },
                &inputs,
            )
            .map_err(|e| e.to_string())?;
        let got = read(&device, &out, frame.0, frame.1)?;
        let (worst, off) = difference(&expected.data, &got);
        // Time 1440p into 1080p.
        let (frame, size) = ((1920u32, 1080u32), (2560u32, 1440u32));
        let layers = scene::layers(&alone, frame, |_, _| Some(size));
        let mut times = Vec::new();
        for n in 0..120u64 {
            let ms = timed(&mut || {
                gpu.compose(
                    frame,
                    &layers,
                    &Live {
                        game: &game,
                        captures: &no_textures,
                    },
                    &inputs,
                )
                .map(drop)
                .map_err(|e| e.to_string())
            })?;
            times.extend(ms.filter(|_| n >= 8));
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{filter:?}: 640x360 into 480x270 worst channel difference {worst}, off by more than 2: {off}; 1440p into 1080p GPU p50 {:.3} ms, p99 {:.3} ms",
            pct(&times, 0.5),
            pct(&times, 0.99),
        );
    }
    Ok(())
}

/// The `p` percentile of sorted `times`.
#[cfg(windows)]
fn pct(times: &[f64], p: f64) -> f64 {
    times[((times.len() - 1) as f64 * p) as usize]
}

/// The largest channel difference between two pictures, and how many channels
/// differ by more than 2.
#[cfg(windows)]
fn difference(expected: &[u8], got: &[u8]) -> (u8, usize) {
    expected
        .iter()
        .zip(got)
        .fold((0, 0), |(worst, off), (a, b)| {
            let d = a.abs_diff(*b);
            (worst.max(d), off + usize::from(d > 2))
        })
}

#[cfg(not(windows))]
fn main() {}
