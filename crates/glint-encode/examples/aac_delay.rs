//! Dev tool (Windows): measures the Media Foundation AAC encoder's delay. Encodes
//! clicks at known frames with `MfAac`, muxes them under a placeholder video track
//! exactly as clips are muxed, and writes the file; decode it with ffmpeg and compare
//! where the clicks land with where they were put. If `AAC_DELAY` is right, they land
//! exactly. Usage: `cargo run -p glint-encode --example aac_delay -- out.mp4`.
//! Not part of any shipped binary.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to the terminal")]

#[cfg(windows)]
fn main() -> Result<(), String> {
    use std::sync::Arc;
    use std::time::Duration;

    use glint_core::audio_ring::AudioRing;
    use glint_core::clock::Timestamp;
    use glint_core::media::{Codec, Packet, StreamInfo};
    use glint_core::ring::{Limits, RingBuffer};
    use glint_encode::audio::AudioEncoder;
    use glint_encode::mf::{AAC_DELAY, MfAac};
    use glint_mux::nal::join_annex_b;
    use glint_mux::{ClipAudio, write_clip};

    const SPS: &[u8] = &[0x67, 66, 0xc0, 40, 0xf4];
    const PPS: &[u8] = &[0x68, 0xce, 0x38, 0x80];

    let path = std::env::args()
        .nth(1)
        .ok_or("usage: aac_delay <out.mp4>")?;
    let origin = 10_000_000_000u64; // the stream starts at 10 s on the clock
    let at =
        |frame: i64| Timestamp::from_nanos((origin as i64 + frame * 1_000_000_000 / 48_000) as u64);

    // 4 s of stereo with a one-frame click at 1.0 s and 2.0 s of the stream.
    let mut pcm = vec![0.0f32; 4 * 48_000 * 2];
    for f in [48_000usize, 96_000] {
        pcm[f * 2] = 0.9;
        pcm[f * 2 + 1] = 0.9;
    }
    let mut encoder = MfAac::new(160_000).map_err(|e| e.to_string())?;
    let mut ring = AudioRing::new(Duration::from_secs(60));
    ring.begin(encoder.info(), encoder.silence());
    let mut first = None;
    for block in pcm.chunks(4800) {
        for packet in encoder.encode(block).map_err(|e| e.to_string())? {
            first.get_or_insert(packet.frame);
            ring.push(
                Packet {
                    time: at(packet.frame),
                    keyframe: true,
                    data: Arc::from(packet.data),
                },
                Arc::from(vec![0u16; 4]),
            );
        }
    }

    // A placeholder video track from 10.5 s to 13.5 s at 10 fps.
    let mut video = RingBuffer::new(Limits {
        max_age: Duration::from_secs(60),
        max_bytes: usize::MAX,
    });
    video.begin(StreamInfo {
        codec: Codec::H264,
        width: 64,
        height: 64,
        fps: 10,
        color: glint_core::media::Color::default(),
    });
    for i in 0..30i64 {
        let key = i % 10 == 0;
        let slice: &[u8] = &[if key { 0x65 } else { 0x41 }, 0x88, i as u8];
        let mut units = Vec::new();
        if key {
            units.extend([SPS, PPS]);
        }
        units.push(slice);
        video.push(Packet {
            time: at(24_000 + i * 4_800),
            keyframe: key,
            data: Arc::from(join_annex_b(units)),
        });
    }
    let snap = video.snapshot(Duration::from_secs(3)).ok_or("no video")?;
    let cut = ring
        .cut(snap.packets[0].time, snap.packets[0].time + snap.span)
        .ok_or("no audio")?;
    let audio = [ClipAudio {
        cut: &cut,
        name: "Test",
        enabled: true,
    }];
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    write_clip(&snap, &audio, file).map_err(|e| e.to_string())?;
    println!(
        "{path}: AAC_DELAY = {AAC_DELAY}; first packet frame {:?}; skip {} frames; \
         clicks belong at clip frames 24000 and 72000 (stream 1.0 s and 2.0 s, clip starts at 0.5 s)",
        first, cut.skip
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    println!("aac_delay measures the Windows AAC encoder; nothing to do here.");
}
