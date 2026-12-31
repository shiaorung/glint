//! Dev check, never shipped: how long one Studio preview picture holds the recording
//! thread, reading a 1440p frame back from the graphics card.
//!
//! `cargo run -p glint-capture --release --example preview_cost [WxH]`. Uses the GPU.
#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
#[expect(unsafe_code, reason = "FFI: one texture to read back")]
fn main() -> Result<(), String> {
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    let size = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "2560x1440".into());
    let (w, h) = size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .ok_or("WxH")?;
    let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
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
        ..Default::default()
    };
    let mut texture = None;
    // SAFETY: a texture described above; the out value is read after the call.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }
        .map_err(|e| e.to_string())?;
    let texture = texture.ok_or("no texture")?;
    // SAFETY: the device's own context.
    let context = unsafe { device.GetImmediateContext() }.map_err(|e| e.to_string())?;
    let mut took: Vec<f64> = (0..150)
        .map(|_| {
            std::thread::sleep(Duration::from_millis(16));
            let start = Instant::now();
            let mut read = glint_capture::d3d::thumbnail(
                &device,
                &context,
                &texture,
                glint_capture::THUMBNAIL,
            )
            .expect("asked");
            let asked = start.elapsed();
            let mut looks = Duration::ZERO;
            loop {
                std::thread::sleep(Duration::from_millis(4));
                let look = Instant::now();
                let came = read().is_ready();
                looks += look.elapsed();
                if came {
                    break;
                }
            }
            (asked + looks).as_secs_f64() * 1000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    println!(
        "{w}x{h}: {:.2} ms in the middle, {:.2} at the 99th of 100, {:.2} at most",
        took[took.len() / 2],
        took[took.len() * 99 / 100],
        took[took.len() - 1]
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
