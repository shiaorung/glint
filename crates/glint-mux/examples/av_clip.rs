//! Dev tool: writes a clip with a synthetic video track and two PCM audio tracks
//! whose clicks fall on known clip times, so an outside demuxer (ffprobe, ffmpeg) can
//! confirm the tracks, edit lists and sync. Usage: `cargo run -p glint-mux --example
//! av_clip -- out.mp4`. Not part of any shipped binary.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to the terminal")]

use std::sync::Arc;
use std::time::Duration;

use glint_core::audio_ring::AudioRing;
use glint_core::clock::Timestamp;
use glint_core::media::{AudioCodec, AudioInfo, Codec, Packet, StreamInfo};
use glint_core::ring::{Limits, RingBuffer};
use glint_mux::nal::join_annex_b;
use glint_mux::{ClipAudio, write_clip};

const SPS: &[u8] = &[0x67, 66, 0xc0, 40, 0xf4];
const PPS: &[u8] = &[0x68, 0xce, 0x38, 0x80];

fn main() -> Result<(), String> {
    let path = std::env::args().nth(1).ok_or("usage: av_clip <out.mp4>")?;
    let mut ring = RingBuffer::new(Limits {
        max_age: Duration::from_secs(60),
        max_bytes: usize::MAX,
    });
    ring.begin(StreamInfo {
        codec: Codec::H264,
        width: 1280,
        height: 720,
        fps: 10,
        color: glint_core::media::Color::default(),
    });
    for i in 0..55u64 {
        let key = i % 10 == 0;
        let slice: &[u8] = &[if key { 0x65 } else { 0x41 }, 0x88, i as u8];
        let mut units = Vec::new();
        if key {
            units.extend([SPS, PPS]);
        }
        units.push(slice);
        ring.push(Packet {
            time: Timestamp::from_nanos(1_000_000_000 + i * 100_000_000),
            keyframe: key,
            data: Arc::from(join_annex_b(units)),
        });
    }
    let snap = ring.snapshot(Duration::from_secs(3)).ok_or("empty")?;
    let from = snap.packets[0].time;
    let to = Timestamp::from_nanos(6_500_000_000);
    let game = pcm(0.5).cut(from, to).ok_or("no game cut")?;
    let mic = pcm(4.25).cut(from, to).ok_or("no mic cut")?;
    let audio = [
        ClipAudio {
            cut: &game,
            name: "Game",
            enabled: true,
        },
        ClipAudio {
            cut: &mic,
            name: "Mic",
            enabled: false,
        },
    ];
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let (summary, _) = write_clip(&snap, &audio, file).map_err(|e| e.to_string())?;
    println!(
        "{path}: {} ms; game skip {} frames, mic skip {} frames with {} silent packets; \
         clicks every 0.5 s from clip 0.0 s (game) and 1.5 s (mic)",
        summary.duration_ms(),
        game.skip,
        mic.skip,
        mic.fillers()
    );
    Ok(())
}

/// PCM from `origin` s to 7 s with a one-frame click every half second.
fn pcm(origin: f64) -> AudioRing {
    let info = AudioInfo {
        codec: AudioCodec::Pcm,
        rate: 48_000,
        channels: 2,
        bitrate: 0,
    };
    let mut ring = AudioRing::new(Duration::from_secs(60));
    ring.begin(info, Arc::from(vec![0u8; 4096]));
    let start = (origin * 48_000.0) as u64;
    for k in 0..(7.0 - origin) as u64 * 48_000 / 1024 {
        let mut data = Vec::with_capacity(4096);
        for n in 0..1024u64 {
            let v: i16 = if (start + k * 1024 + n).is_multiple_of(24_000) {
                20_000
            } else {
                0
            };
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        ring.push(
            Packet {
                time: Timestamp::from_nanos((start + k * 1024) * 1_000_000_000 / 48_000),
                keyframe: true,
                data: Arc::from(data),
            },
            Arc::from(vec![0u16; 4]),
        );
    }
    ring
}
