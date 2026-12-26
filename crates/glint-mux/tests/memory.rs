//! How much memory a save takes beyond the buffer it reads. Its own test binary:
//! the allocator below counts every allocation in the process, so nothing else
//! may run beside it.
#![expect(
    unsafe_code,
    reason = "a counting allocator: each unsafe block states its invariant"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::media::{Codec, Color, Packet, StreamInfo};
use glint_core::ring::Snapshot;
use glint_mux::nal::join_annex_b;
use glint_mux::write_clip;

/// The system's allocator, keeping the bytes held now and the most held since
/// the last [`Counting::reset`].
struct Counting {
    now: AtomicUsize,
    most: AtomicUsize,
}

// SAFETY: every call goes to the system allocator unchanged; only counts are kept.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, passed on as it is.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let now = self.now.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            self.most.fetch_max(now, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        // SAFETY: a pointer this allocator gave out, with its layout.
        unsafe { System.dealloc(p, layout) };
        self.now.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

impl Counting {
    /// Starts a new measure from what is held now.
    fn reset(&self) -> usize {
        let now = self.now.load(Ordering::Relaxed);
        self.most.store(now, Ordering::Relaxed);
        now
    }
}

#[global_allocator]
static HEAP: Counting = Counting {
    now: AtomicUsize::new(0),
    most: AtomicUsize::new(0),
};

/// Ten seconds at 60 fps, a keyframe a second, 40 KB a picture: 24 MB of video.
fn buffer() -> Snapshot {
    // Baseline profile, level 4.
    const SPS: &[u8] = &[0x67, 66, 0xc0, 40, 0xf4];
    const PPS: &[u8] = &[0x68, 0xce, 0x38, 0x80];
    let picture = vec![0x5a_u8; 40_000];
    let packets: Vec<Packet> = (0..600u64)
        .map(|i| {
            let key = i % 60 == 0;
            let mut slice = vec![if key { 0x65 } else { 0x41 }];
            slice.extend_from_slice(&picture);
            let mut units: Vec<&[u8]> = Vec::new();
            if key {
                units.extend([SPS, PPS]);
            }
            units.push(&slice);
            Packet {
                time: Timestamp::from_nanos(i * 16_666_667),
                keyframe: key,
                data: Arc::from(join_annex_b(units)),
            }
        })
        .collect();
    let span = Duration::from_secs(10);
    Snapshot {
        info: StreamInfo {
            codec: Codec::H264,
            width: 1920,
            height: 1080,
            fps: 60,
            color: Color::default(),
        },
        packets,
        requested: span,
        span,
        games: Vec::new(),
    }
}

#[test]
fn a_save_holds_about_a_second_of_video_beyond_the_buffer() {
    let snapshot = buffer();
    let video: usize = snapshot.packets.iter().map(|p| p.data.len()).sum();
    let before = HEAP.reset();
    let (summary, _) = write_clip(&snapshot, &[], std::io::sink()).expect("written");
    let extra = HEAP.most.load(Ordering::Relaxed) - before;
    assert_eq!(summary.frames, 600);
    eprintln!(
        "  a {:.1} MB clip held {:.1} MB more while it was written",
        video as f64 / 1e6,
        extra as f64 / 1e6
    );
    // A second of it is a tenth; twice that leaves room for the writer's own.
    assert!(
        extra < video / 5,
        "{extra} bytes beyond a {video}-byte buffer"
    );
}
