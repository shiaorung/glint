//! Dev check, never shipped: the Media Foundation encoders on this machine.
//!
//! - `list`: every encoder maker Windows offers, and its codecs. Reads Windows'
//!   lists only: no GPU work.
//! - `encode [frames] [WxH] [kbps]`: opens each offer for each of its codecs on this
//!   machine's GPU, encodes a gradient, and reports packets, keyframes, bytes, time,
//!   and whether every keyframe carries its parameter sets. With `kbps`, encodes noise
//!   that changes each frame at that constant bitrate, as a share held to a small size
//!   would, and reports the frames left out. GPU work: run it only when the machine is
//!   free.
//!
//! `cargo run -p glint-encode --example mf_check -- list`
#![expect(
    clippy::too_many_lines,
    reason = "a manual GPU check, read top to bottom"
)]
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a dev tool reporting to its terminal"
)]

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "device and texture creation, with their SAFETY notes"
)]
fn main() -> std::process::ExitCode {
    use glint_core::clock::Timestamp;
    use glint_core::config::Encode;
    use glint_core::media::{Codec, RateControl};
    use glint_encode::mf_encode::{MfEncoder, offers};
    use glint_encode::{Encoder, Settings};
    use glint_mux::nal::{Kind, kind, split_annex_b};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let offered = offers();
    for offer in &offered {
        println!(
            "{} {:?}: {:?}",
            offer.vendor.as_deref().unwrap_or("software"),
            offer.name,
            offer.codecs
        );
    }
    if args.first().map(String::as_str) != Some("encode") {
        return std::process::ExitCode::SUCCESS;
    }
    let frames: u32 = args.get(1).and_then(|f| f.parse().ok()).unwrap_or(120);
    let (w, h) = args
        .get(2)
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((1920u32, 1080u32));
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
    if let Ok(multithread) = windows::core::Interface::cast::<ID3D11Multithread>(&device) {
        // SAFETY: turns on the device's lock, as the service's device has it.
        let _ = unsafe { multithread.SetMultithreadProtected(true) };
    }
    let kbps: Option<u32> = args.get(3).and_then(|k| k.parse().ok());
    let gradient = |i: usize| {
        let (x, y) = (i as u32 % w, i as u32 / w);
        [(x % 256) as u8, (y % 256) as u8, 128, 255]
    };
    let mut seed = 1u32;
    let mut noise = |_| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [a, b, c, _] = seed.to_le_bytes();
        [a, b, c, 255]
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
    let mut textures = Vec::new();
    for _ in 0..if kbps.is_some() { 8 } else { 1 } {
        let pixels: Vec<u8> = if kbps.is_some() {
            (0..(w * h) as usize).flat_map(&mut noise).collect()
        } else {
            (0..(w * h) as usize).flat_map(gradient).collect()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: w * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: `data` points at w * h * 4 bytes alive for the call; out param valid.
        let made = unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) };
        let Some(texture) = made.ok().and(texture) else {
            eprintln!("no texture");
            return std::process::ExitCode::from(1);
        };
        textures.push(texture);
    }
    let mut failed = false;
    for offer in &offered {
        for &codec in &offer.codecs {
            let encode = Encode {
                codec,
                rate_control: match kbps {
                    Some(_) => RateControl::Cbr,
                    None => RateControl::Vbr,
                },
                bitrate_kbps: 20_000,
                keyframe_seconds: 1.0,
                ..Encode::default()
            };
            let settings = Settings::from_config(&encode, w, h, 60);
            let settings = match kbps {
                Some(kbps) => Settings {
                    bitrate: u64::from(kbps) * 1000,
                    peak: u64::from(kbps) * 1000,
                    fps: 30,
                    gop_frames: 30,
                    ..settings
                },
                None => settings,
            };
            let who = format!(
                "{} {codec:?}",
                offer.vendor.as_deref().unwrap_or("software")
            );
            let mut encoder = match MfEncoder::new(&device, offer.vendor.as_deref(), settings) {
                Ok(encoder) if kbps.is_some() => encoder.whole(),
                Ok(encoder) => encoder,
                Err(e) => {
                    println!("{who}: does not open: {e}");
                    failed = true;
                    continue;
                }
            };
            let start = std::time::Instant::now();
            let frame = 1_000_000_000 / u64::from(settings.fps.max(1));
            let gop = settings.gop_frames.max(1);
            let mut packets = Vec::new();
            let mut error = None;
            for i in 0..frames {
                let time = Timestamp::from_nanos(u64::from(i) * frame);
                let texture = &textures[i as usize % textures.len()];
                if let Err(e) = encoder.encode(texture, time, i % gop == 0) {
                    error = Some(e);
                    break;
                }
                while let Ok(Some(p)) = encoder.receive() {
                    packets.push(p);
                }
            }
            match encoder.flush() {
                Ok(rest) => packets.extend(rest),
                Err(e) => error = error.or(Some(e)),
            }
            let keyframes: Vec<_> = packets.iter().filter(|p| p.keyframe).collect();
            let with_sets = keyframes
                .iter()
                .filter(|p| {
                    codec == Codec::Av1
                        || split_annex_b(&p.data)
                            .iter()
                            .any(|u| kind(codec, u) == Kind::Sps)
                })
                .count();
            let ordered = packets.windows(2).all(|p| p[0].time <= p[1].time);
            let first_key = packets.first().is_some_and(|p| p.keyframe);
            println!(
                "{who} ({}): {} of {frames} frames, {} keyframes ({} with parameter sets), {} bytes, {:?}, first a keyframe: {first_key}, in order: {ordered}{}",
                encoder.backend(),
                packets.len(),
                keyframes.len(),
                with_sets,
                packets.iter().map(|p| p.data.len()).sum::<usize>(),
                start.elapsed(),
                error.map(|e| format!(", error: {e}")).unwrap_or_default(),
            );
            if kbps.is_some() {
                let times: Vec<u64> = packets.iter().map(|p| p.time.as_nanos() / frame).collect();
                let out = (0..u64::from(frames)).filter(|i| !times.contains(i));
                println!("  left out: {:?}", out.collect::<Vec<_>>());
            }
            let whole = packets.len() == frames as usize;
            if !whole || !first_key || with_sets < keyframes.len() || !ordered {
                failed = true;
            }
        }
    }
    if failed {
        std::process::ExitCode::from(1)
    } else {
        std::process::ExitCode::SUCCESS
    }
}

#[cfg(not(windows))]
fn main() {}
