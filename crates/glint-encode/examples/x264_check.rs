//! Dev check, never shipped: the x264 the user installed.
//!
//! `cargo run -p glint-encode --example x264_check -- [frames] [WxH] [out.h264]`
//!
//! Finds x264 on the PATH as the service does, then encodes a moving gradient in
//! each rate control, and in full range sRGB, from NV12 in system memory: the
//! processor only, no GPU. Reports, for each, pictures out of pictures in,
//! keyframes and where they fall, whether each carries its parameter sets, whether
//! times come back in order, bytes and time. Writes the last stream to `out.h264`
//! when given, for `ffprobe`.
#![expect(
    clippy::too_many_lines,
    reason = "a manual GPU check, read top to bottom"
)]
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a dev tool reporting to its terminal"
)]

use std::process::ExitCode;

use glint_core::clock::Timestamp;
use glint_core::config::Encode;
use glint_core::media::{Codec, ColorRange, ColorSpace, RateControl};
use glint_encode::x264::{X264Encoder, found};
use glint_encode::{Encoder, Settings};
use glint_mux::nal::{Kind, kind, split_annex_b};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let frames: u64 = args.first().and_then(|f| f.parse().ok()).unwrap_or(150);
    let (w, h) = args
        .get(1)
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((1280u32, 720u32));
    let out = args.get(2);
    let Some(found) = found() else {
        println!("no x264 on the PATH (x264.exe, or ffmpeg.exe with libx264)");
        return ExitCode::from(1);
    };
    println!("x264: {:?} at {}", found.tool, found.path.display());
    let mut failed = false;
    let mut last = Vec::new();
    let runs = [
        (
            "CBR",
            RateControl::Cbr,
            ColorSpace::Rec709,
            ColorRange::Limited,
        ),
        (
            "VBR",
            RateControl::Vbr,
            ColorSpace::Rec709,
            ColorRange::Limited,
        ),
        (
            "QVBR",
            RateControl::Qvbr,
            ColorSpace::Rec709,
            ColorRange::Limited,
        ),
        (
            "CQP",
            RateControl::Cqp,
            ColorSpace::Rec709,
            ColorRange::Limited,
        ),
        (
            "CBR sRGB full",
            RateControl::Cbr,
            ColorSpace::Srgb,
            ColorRange::Full,
        ),
    ];
    for (name, rate_control, color_space, color_range) in runs {
        let encode = Encode {
            codec: Codec::H264,
            rate_control,
            color_space,
            color_range,
            keyframe_seconds: 1.0,
            ..Encode::default()
        };
        let settings = Settings::from_config(&encode, w, h, 60);
        let mut encoder = match X264Encoder::new(found, settings) {
            Ok(e) => e,
            Err(e) => {
                println!("{name}: does not start: {e}");
                failed = true;
                continue;
            }
        };
        let gop = u64::from(settings.gop_frames.max(1));
        let frame_ns = 1_000_000_000 / u64::from(settings.fps.max(1));
        let start = std::time::Instant::now();
        let mut packets = Vec::new();
        let mut error = None;
        for i in 0..frames {
            let picture = std::sync::Arc::new(gradient(w, h, i));
            let time = Timestamp::from_nanos(i * frame_ns);
            if let Err(e) = encoder.encode(&picture, time, i % gop == 0) {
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
        let keys: Vec<u64> = packets
            .iter()
            .filter(|p| p.keyframe)
            .map(|p| p.time.as_nanos() / frame_ns)
            .collect();
        let with_sets = packets
            .iter()
            .filter(|p| p.keyframe)
            .filter(|p| {
                split_annex_b(&p.data)
                    .iter()
                    .any(|u| kind(Codec::H264, u) == Kind::Sps)
            })
            .count();
        let ordered = packets.windows(2).all(|p| p[0].time < p[1].time);
        let on_gop = keys.iter().all(|k| k % gop == 0);
        let bytes: usize = packets.iter().map(|p| p.data.len()).sum();
        println!(
            "{name} ({}): {} of {frames} pictures, keyframes at {keys:?} ({with_sets} with sets), in order: {ordered}, {bytes} bytes, {:?}{}",
            encoder.backend(),
            packets.len(),
            start.elapsed(),
            error
                .as_ref()
                .map(|e| format!(", error: {e}"))
                .unwrap_or_default(),
        );
        if error.is_some()
            || packets.len() as u64 != frames
            || keys.first() != Some(&0)
            || with_sets != keys.len()
            || !ordered
            || !on_gop
        {
            failed = true;
        }
        last = packets;
    }
    if let Some(path) = out {
        let stream: Vec<u8> = last.iter().flat_map(|p| p.data.iter().copied()).collect();
        if let Err(e) = std::fs::write(path, stream) {
            eprintln!("{path}: {e}");
            failed = true;
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// A gradient that moves with `i`: luma ramps, chroma steady.
fn gradient(w: u32, h: u32, i: u64) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![128u8; w * h * 3 / 2];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = ((x + y + i as usize * 4) % 220 + 16) as u8;
        }
    }
    out
}
