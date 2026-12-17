//! Dev check, never shipped: encode a known color-patch texture through AMF into a
//! clip, so its colors, keyframes and playability can be checked with ffprobe, ffmpeg
//! and Media Foundation.
//!
//! `cargo run -p glint-encode --example amf_clip -- <h264|hevc|av1> <out.mp4> [WxH] [frames] [moving] [srgb] [full]`
//!
//! `srgb` and `full` pick the color space and range; by default
//! Rec. 709, limited. `qvbr=N` encodes with QVBR at quality level N, asked for
//! exactly.
//!
//! With `moving` the patches scroll left a few pixels a frame, darkening down the
//! picture, so every frame differs from its neighbours: the export gate's checks of
//! dissolves, speed and titles need that.
#![expect(
    clippy::too_many_lines,
    reason = "a manual GPU check, read top to bottom"
)]
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a dev tool reporting to its terminal"
)]

/// The patches, left to right, as sRGB.
pub const PATCHES: [[u8; 3]; 8] = [
    [255, 0, 0],
    [0, 255, 0],
    [0, 0, 255],
    [255, 255, 255],
    [128, 128, 128],
    [16, 16, 16],
    [224, 172, 140],
    [198, 255, 61],
];

#[cfg(windows)]
#[expect(unsafe_code, reason = "texture uploads, each with a SAFETY note")]
fn main() -> std::process::ExitCode {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use glint_core::clock::Timestamp;
    use glint_core::config::Encode;
    use glint_core::media::Codec;
    use glint_core::ring::{Limits, RingBuffer};
    use glint_encode::amf::AmfEncoder;
    use glint_encode::{Encoder, Settings};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(codec), Some(out)) = (args.first(), args.get(1)) else {
        eprintln!(
            "usage: amf_clip <h264|hevc|av1> <out.mp4> [WxH] [frames] [moving] [srgb] [full]"
        );
        return std::process::ExitCode::from(2);
    };
    let codec = match codec.as_str() {
        "h264" => Codec::H264,
        "hevc" => Codec::Hevc,
        "av1" => Codec::Av1,
        _ => return std::process::ExitCode::from(2),
    };
    let (w, h) = args
        .get(2)
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((1920u32, 1080u32));
    let frames: u32 = args.get(3).and_then(|f| f.parse().ok()).unwrap_or(180);
    let moving = args.iter().skip(4).any(|m| m == "moving");
    let flag = |name: &str| args.iter().skip(2).any(|a| a == name);
    // Frame `n`'s picture: the patches, scrolled `n * 7` px when moving, each row
    // darker down the picture.
    let paint = |n: u32, pixels: &mut [u8]| {
        let shift = if moving { n * 7 } else { 0 };
        for (i, px) in pixels.chunks_mut(4).enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let at = (x + shift) % w;
            let [r, g, b] = PATCHES[(at * PATCHES.len() as u32 / w) as usize];
            let fall = |c: u8| {
                if moving {
                    (u32::from(c) * (2 * h - y) / (2 * h)) as u8
                } else {
                    c
                }
            };
            px.copy_from_slice(&[fall(b), fall(g), fall(r), 255]);
        }
    };
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    paint(0, &mut pixels);
    let mut device = None;
    // SAFETY: standard device creation; out parameter valid.
    let created = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    };
    let Some(device) = created.ok().and(device) else {
        eprintln!("no D3D11 device");
        return std::process::ExitCode::from(1);
    };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: w * 4,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    // SAFETY: `data` covers w * h * 4 bytes alive for the call.
    if unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) }.is_err() {
        eprintln!("texture");
        return std::process::ExitCode::from(1);
    }
    let Some(texture) = texture else {
        return std::process::ExitCode::from(1);
    };
    let encode = Encode {
        codec,
        color_space: if flag("srgb") {
            glint_core::media::ColorSpace::Srgb
        } else {
            glint_core::media::ColorSpace::Rec709
        },
        color_range: if flag("full") {
            glint_core::media::ColorRange::Full
        } else {
            glint_core::media::ColorRange::Limited
        },
        ..Encode::default()
    };
    let qvbr = args
        .iter()
        .skip(2)
        .find_map(|a| a.strip_prefix("qvbr=")?.parse::<u8>().ok());
    let settings = match qvbr {
        Some(quality) => Settings::asked(
            &Encode {
                rate_control: glint_core::media::RateControl::Qvbr,
                quality,
                ..encode
            },
            w,
            h,
            60,
        ),
        None => Settings::from_config(&encode, w, h, 60),
    };
    let mut encoder = match AmfEncoder::new(&device, settings) {
        Ok(e) => e,
        Err(error) => {
            eprintln!("{error}");
            return std::process::ExitCode::from(1);
        }
    };
    let ring = Arc::new(Mutex::new(RingBuffer::new(Limits {
        max_age: Duration::from_secs(600),
        max_bytes: usize::MAX,
    })));
    if let Ok(mut r) = ring.lock() {
        r.begin(encoder.stream());
    }
    let period = 1_000_000_000 / 60u64;
    let context = if moving {
        // SAFETY: the device is alive; the context is reference counted.
        match unsafe { device.GetImmediateContext() } {
            Ok(c) => Some(c),
            Err(error) => {
                eprintln!("context: {error}");
                return std::process::ExitCode::from(1);
            }
        }
    } else {
        None
    };
    for i in 0..frames {
        if let Some(context) = &context
            && i > 0
        {
            paint(i, &mut pixels);
            // SAFETY: `texture` is a default-usage w by h BGRA texture; `pixels`
            // holds w * 4 bytes a row for h rows and outlives the call.
            unsafe {
                context.UpdateSubresource(&texture, 0, None, pixels.as_ptr().cast(), w * 4, 0);
            }
        }
        let t = Timestamp::from_nanos(u64::from(i) * period);
        if let Err(error) = encoder.encode(&texture, t, i % settings.gop_frames == 0) {
            eprintln!("{error}");
            return std::process::ExitCode::from(1);
        }
        while let Ok(Some(p)) = encoder.receive() {
            if let Ok(mut r) = ring.lock() {
                r.push(p);
            }
        }
    }
    for p in encoder.flush().unwrap_or_default() {
        if let Ok(mut r) = ring.lock() {
            r.push(p);
        }
    }
    let snapshot = ring
        .lock()
        .ok()
        .and_then(|r| r.snapshot(Duration::from_secs(600)));
    let Some(snapshot) = snapshot else {
        eprintln!("nothing encoded");
        return std::process::ExitCode::from(1);
    };
    match std::fs::File::create(out)
        .map_err(|e| e.to_string())
        .and_then(|f| glint_mux::write_clip(&snapshot, &[], f).map_err(|e| e.to_string()))
    {
        Ok((summary, _)) => {
            println!(
                "{} {:?} {w}x{h} {:?} {:?} in: {} frames, {} keyframes, {} bytes, {} ms -> {out}",
                encoder.backend(),
                codec,
                encoder.settings().color,
                encoder.input(),
                summary.frames,
                summary.keyframes,
                summary.bytes,
                summary.duration_ms()
            );
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::from(1)
        }
    }
}

#[cfg(not(windows))]
fn main() {
    unimplemented!("AMF runs on Windows");
}
