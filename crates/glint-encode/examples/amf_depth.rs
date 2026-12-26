//! Dev check, never shipped: opens AMF with each encoder option on this
//! machine's GPU and reports, per codec, whether the encoder took it or
//! opened without it, what it wrote, and for H.264 the profile its SPS declares.
//! QVBR at two quality levels shows which way the scale runs.
//!
//! Each case asks exactly what it names (`Settings::asked`), QVBR and look-ahead
//! too while Glint holds them back (`config::PRE_ANALYSIS`): their refusal is
//! reported but does not fail the run.
//!
//! `cargo run -p glint-encode --example amf_depth -- [frames] [WxH] [only]`
//! (`only`: run the cases whose name holds it, like `preset`).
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
#[expect(unsafe_code, reason = "device creation, with its SAFETY note")]
fn main() -> std::process::ExitCode {
    use glint_core::config::{Encode, Preset, Profile};
    use glint_core::media::{Codec, ColorRange, ColorSpace, RateControl};
    use glint_encode::Settings;
    use glint_encode::amf::probe;
    use glint_mux::nal::split_annex_b;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let frames: u32 = args.first().and_then(|f| f.parse().ok()).unwrap_or(120);
    let (w, h) = args
        .get(1)
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((1920u32, 1080u32));
    let only = args.get(2);
    println!("{w}x{h}, {frames} frames a case");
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
    // The H.264 profile its SPS declares.
    let profile_of = |keyframe: &[u8]| {
        split_annex_b(keyframe)
            .into_iter()
            .find(|nal| nal.first().is_some_and(|h| h & 0x1f == 7))
            .and_then(|sps| glint_mux::avc::parse_sps(sps).ok())
            .map(|s| s.profile)
    };
    let mut failed = false;
    for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
        println!("== {codec:?}");
        let base = Encode {
            codec,
            rate_control: RateControl::Vbr,
            bitrate_kbps: 20_000,
            keyframe_seconds: 1.0,
            ..Encode::default()
        };
        let mut cases: Vec<(String, Encode)> = Vec::new();
        for rate in [
            RateControl::Cbr,
            RateControl::Vbr,
            RateControl::Cqp,
            RateControl::Qvbr,
        ] {
            cases.push((
                format!("{rate:?}"),
                Encode {
                    rate_control: rate,
                    ..base.clone()
                },
            ));
        }
        for preset in Preset::ALL {
            cases.push((
                format!("preset {preset:?}"),
                Encode {
                    preset,
                    ..base.clone()
                },
            ));
        }
        if codec == Codec::H264 {
            for profile in Profile::ALL {
                cases.push((
                    format!("profile {profile:?}"),
                    Encode {
                        profile,
                        ..base.clone()
                    },
                ));
            }
        }
        for rate in [RateControl::Vbr, RateControl::Qvbr] {
            cases.push((
                format!("look-ahead {rate:?}"),
                Encode {
                    lookahead: true,
                    rate_control: rate,
                    ..base.clone()
                },
            ));
        }
        for (space, range) in [
            (ColorSpace::Srgb, ColorRange::Limited),
            (ColorSpace::Rec709, ColorRange::Full),
            (ColorSpace::Srgb, ColorRange::Full),
        ] {
            cases.push((
                format!("color {space:?} {range:?}"),
                Encode {
                    color_space: space,
                    color_range: range,
                    ..base.clone()
                },
            ));
        }
        for on in [false, true] {
            cases.push((
                format!("psycho-visual {on} CBR"),
                Encode {
                    psycho_visual: on,
                    rate_control: RateControl::Cbr,
                    ..base.clone()
                },
            ));
        }
        for quality in [18u8, 34] {
            cases.push((
                format!("QVBR quality {quality}"),
                Encode {
                    rate_control: RateControl::Qvbr,
                    quality,
                    ..base.clone()
                },
            ));
        }
        for (name, encode) in cases {
            if only.is_some_and(|o| !name.contains(o.as_str())) {
                continue;
            }
            let settings = Settings::asked(&encode, w, h, 60);
            let held = !glint_core::config::PRE_ANALYSIS
                && settings != Settings::from_config(&encode, w, h, 60);
            match probe(&device, settings, frames) {
                Ok((p, input)) => {
                    let taken = p.settings == settings;
                    failed |= !taken && !held;
                    if !taken
                        && let Err(error) = glint_encode::amf::AmfEncoder::exact(&device, settings)
                    {
                        println!("{name:<28} refused: {error}");
                    }
                    let profile = if codec == Codec::H264 {
                        format!(" profile_idc {:?}", profile_of(&p.keyframe))
                    } else {
                        String::new()
                    };
                    println!(
                        "{name:<28} {} {:>9} bytes {:>3} keyframes {:>5.0} fps {:?}{profile}",
                        match (taken, held) {
                            (true, _) => "taken  ",
                            (false, true) => "held   ",
                            (false, false) => "REFUSED",
                        },
                        p.bytes,
                        p.keyframes,
                        f64::from(p.frames) / p.elapsed.as_secs_f64().max(1e-9),
                        input,
                    );
                }
                Err(error) => {
                    failed = true;
                    println!("{name:<28} FAILED  {error}");
                }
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
