//! Dev check, never shipped: encodes detailed pictures that all differ through AMF, at
//! the pace of a recording, and counts the frames it wrote as a repeat of the last.
//! There should be none.
//!
//! `cargo run -p glint-encode --release --example amf_skips -- [seconds] [WxH] [mbit]`
#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]
#![cfg_attr(
    windows,
    expect(
        clippy::too_many_lines,
        reason = "a manual GPU check, read top to bottom"
    )
)]

/// A frame under this many bytes holds no new picture: a skipped 1440p frame is 42 to 60.
#[cfg(windows)]
const SKIPPED: usize = 200;
/// How many different pictures take turns.
#[cfg(windows)]
const PICTURES: u32 = 8;

/// Picture `n`: blocks of noise, finer down the picture.
#[cfg(windows)]
fn paint(n: u32, w: u32, h: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let block = (16 - y * 15 / h).max(1);
        for x in 0..w {
            let seed = (x / block) ^ (y / block).rotate_left(16) ^ n.rotate_left(27);
            let mixed = seed.wrapping_mul(0x9E37_79B9);
            let mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x85EB_CA6B);
            let [b, g, r, _] = mixed.to_le_bytes();
            pixels.extend([b, g, r, 255]);
        }
    }
    pixels
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "device and textures, each with a SAFETY note")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use glint_core::clock::Timestamp;
    use glint_core::config::Encode;
    use glint_core::media::{Codec, RateControl};
    use glint_encode::amf::AmfEncoder;
    use glint_encode::{Encoder, Settings};
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::core::Interface;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize, or: u32| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(or);
    let (seconds, mbit) = (number(0, 5), number(2, 50));
    let (w, h) = args
        .get(1)
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((2560u32, 1440u32));
    let mut device = None;
    // SAFETY: standard device creation; out parameter valid.
    unsafe {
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
    }?;
    let device = device.ok_or("no D3D11 device")?;
    // SAFETY: a plain call on the device made above; AMF needs it.
    let _ = unsafe {
        device
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true)
    };
    let mut pictures = Vec::new();
    for n in 0..PICTURES {
        let pixels = paint(n, w, h);
        let mut texture = None;
        // SAFETY: the data covers `w * h` BGRA pixels at the pitch given and outlives
        // the call; out parameter valid.
        unsafe {
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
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
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: pixels.as_ptr().cast(),
                    SysMemPitch: w * 4,
                    SysMemSlicePitch: 0,
                }),
                Some(&mut texture),
            )
        }?;
        pictures.push(texture.ok_or("no texture")?);
    }
    for (codec, rate_control) in [
        (Codec::Hevc, RateControl::Vbr),
        (Codec::H264, RateControl::Vbr),
        (Codec::Hevc, RateControl::Cbr),
    ] {
        let encode = Encode {
            codec,
            rate_control,
            bitrate_kbps: mbit * 1000,
            ..Encode::default()
        };
        let settings = Settings::from_config(&encode, w, h, 60);
        let mut encoder = AmfEncoder::new(&device, settings)?;
        let mut sizes = Vec::new();
        let start = Instant::now();
        for n in 0..seconds * 60 {
            let due = Duration::from_secs(u64::from(n)) / 60;
            std::thread::sleep(due.saturating_sub(start.elapsed()));
            let picture = &pictures[(n % PICTURES) as usize];
            let time = Timestamp::from_nanos(u64::from(n) * 1_000_000_000 / 60);
            encoder.encode(picture, time, n % settings.gop_frames.max(1) == 0)?;
            while let Some(packet) = encoder.receive()? {
                sizes.push(packet.data.len());
            }
        }
        sizes.extend(encoder.flush()?.iter().map(|p| p.data.len()));
        let skipped = sizes.iter().filter(|s| **s < SKIPPED).count();
        let mbits = sizes.iter().sum::<usize>() * 8 / 1_000_000;
        println!(
            "{codec:?} {rate_control:?}: {skipped} of {} frames skipped, {} Mbit/s, largest {} KB",
            sizes.len(),
            mbits / seconds.max(1) as usize,
            sizes.iter().max().unwrap_or(&0) / 1000,
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    println!("Windows only");
}
