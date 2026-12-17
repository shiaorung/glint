//! The buffer test: frames through the software encoder into the ring, a
//! clip cut from the middle of the buffer, muxed and parsed back. It must start on a
//! keyframe (an IDR picture with its parameter sets in `avcC`) and cover what was
//! asked for. Set `GLINT_KEEP_CLIP=<path>` to keep the file for a player.

use std::sync::Arc;
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::media::{Bgra, Codec, RateControl};
use glint_core::ring::{Limits, RingBuffer};
use glint_encode::software::SoftwareH264;
use glint_encode::{Encoder, Settings};
use glint_mux::nal::nal_type;
use glint_mux::{mp4, write_clip};

const W: u32 = 320;
const H: u32 = 180;
const FPS: u32 = 30;

/// A moving bar over a gradient, different every frame.
fn frame(i: u32) -> Bgra {
    let mut data = vec![0u8; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let at = ((y * W + x) * 4) as usize;
            let bar = (x + i * 4) % W < 24;
            let v = if bar { 235 } else { ((x + y) % 200) as u8 };
            data[at..at + 4].copy_from_slice(&[v, v / 2, 255 - v, 255]);
        }
    }
    Bgra {
        width: W,
        height: H,
        data: Arc::from(data),
    }
}

#[test]
fn clip_cut_from_the_buffer_starts_on_a_keyframe_and_parses() {
    let settings = Settings {
        codec: Codec::H264,
        rate_control: RateControl::Cqp,
        bitrate: 0,
        peak: 0,
        depth: None,
        color: glint_core::media::Color::default(),
        qp: 0,
        fps: FPS,
        gop_frames: FPS,
        width: W,
        height: H,
    };
    let mut encoder = SoftwareH264::new(settings).unwrap();
    let mut ring = RingBuffer::new(Limits {
        max_age: Duration::from_secs(4),
        max_bytes: usize::MAX,
    });
    ring.begin(encoder.stream());
    // 8 s of frames through a 4 s buffer: the oldest GOPs must have gone.
    for i in 0..FPS * 8 {
        // Per-frame times, as the pipeline computes them: no accumulated rounding.
        let time =
            Timestamp::from_nanos(5_000_000_000 + u64::from(i) * 1_000_000_000 / u64::from(FPS));
        encoder
            .encode(&frame(i), time, i % settings.gop_frames == 0)
            .unwrap();
        while let Some(packet) = encoder.receive().unwrap() {
            ring.push(packet);
        }
    }
    let stats = ring.stats();
    assert!(stats.span >= Duration::from_secs(4) && stats.span < Duration::from_secs(6));

    let snapshot = ring.snapshot(Duration::from_millis(2500)).unwrap();
    assert!(snapshot.packets[0].keyframe);
    assert!(!snapshot.is_short());
    // 2.5 s rounds out to whole GOPs: 3 s, to within the nanosecond frame times.
    assert!(snapshot.span.abs_diff(Duration::from_secs(3)) < Duration::from_micros(1));

    let (summary, bytes) = write_clip(&snapshot, &[], Vec::new()).unwrap();
    assert_eq!(summary.frames, 90);
    assert_eq!(summary.keyframes, 3);
    assert_eq!(summary.duration_ms(), 3000);
    if let Some(path) = std::env::var_os("GLINT_KEEP_CLIP") {
        std::fs::write(path, &bytes).unwrap();
    }

    let file = mp4::read(&bytes).unwrap();
    assert_eq!(&file.track.sample_entry, b"avc1");
    assert_eq!((file.track.width, file.track.height), (W, H));
    let first = &file.samples[0];
    assert!(first.sync);
    let data = file.sample_data(&bytes, first);
    assert_eq!(nal_type(Codec::H264, &data[4..]), 5, "an IDR slice");
    assert!((file.duration_seconds() - 3.0).abs() < 1e-6);
    let sync_times: Vec<u64> = file
        .samples
        .iter()
        .filter(|s| s.sync)
        .map(|s| s.time)
        .collect();
    assert_eq!(sync_times, [0, 90_000, 180_000], "one keyframe per second");
}
