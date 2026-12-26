//! How much memory an export takes: to mix its sound, and for its pictures. Its own
//! test binary: the allocator below counts every allocation in the process, so its
//! tests run one at a time and nothing else beside them.
#![expect(
    unsafe_code,
    reason = "a counting allocator: each unsafe block states its invariant"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Cursor;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use glint_core::edits::{EditList, Piece, TrackEdit};
use glint_core::media::Color;
use glint_editor::plan::Mode;
use glint_editor::soft::{SoftBackend, Synthetic, synthetic_clip};
use glint_editor::{Plan, Source, export, plan};
use glint_mux::mp4;

/// The system's allocator, keeping the bytes held now and the most held since
/// they were last looked at.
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

#[global_allocator]
static HEAP: Counting = Counting {
    now: AtomicUsize::new(0),
    most: AtomicUsize::new(0),
};

/// One test at a time.
static ALONE: Mutex<()> = Mutex::new(());

/// The most held at once while `plan` is exported from `bytes`.
fn held(plan: &Plan, bytes: &[u8], file: &mp4::File) -> usize {
    let mut backend = SoftBackend::new(file.clone(), Cursor::new(bytes));
    let before = HEAP.now.load(Ordering::Relaxed);
    HEAP.most.store(before, Ordering::Relaxed);
    let source = Source {
        video: file,
        video_data: Cursor::new(bytes),
        audio: &file.audio,
        audio_data: Cursor::new(bytes),
    };
    export(plan, source, &mut backend, std::io::sink(), &mut |_| true).expect("exports");
    HEAP.most.load(Ordering::Relaxed) - before
}

/// Two tracks mixed into one: the sound mixed so far and the track being added to it,
/// each once, is all that has to be held.
#[test]
fn mixing_holds_each_sound_once() {
    let _alone = ALONE.lock().unwrap();
    let bytes = synthetic_clip(Synthetic {
        frames: 120,
        fps: 2,
        gop: 2,
        size: (32, 32),
        tracks: 2,
        color: Color::default(),
    });
    let file = mp4::read(&bytes).expect("the synthetic clip reads");
    let mut edits = EditList::new("clip.mp4", 60_000_000, 2);
    let half = TrackEdit {
        on: true,
        volume: 0.5,
    };
    assert!(edits.set_track(0, half) && edits.set_track(1, half));
    let mut plan = plan(&file, &file.audio, &edits).expect("plans");
    let second = plan.audio.pop().expect("two tracks");
    plan.audio[0].also = vec![(second.track, second.volume)];
    let held = held(&plan, &bytes, &file);
    // Stereo float at 48 kHz, a minute of it.
    let sound = 60 * 48_000 * 8;
    eprintln!(
        "  a minute of sound, {:.1} MB, took {:.1} MB to mix",
        f64::from(sound) / 1e6,
        held as f64 / 1e6
    );
    assert!(
        held < sound as usize * 9 / 4,
        "{held} bytes held for {sound} of sound"
    );
}

/// A long slowed piece beside one copied as it is: its pictures are written as they are
/// made, so an export holds no more of them however long it is.
#[test]
fn a_long_slowed_piece_is_not_held_in_memory() {
    let _alone = ALONE.lock().unwrap();
    let bytes = synthetic_clip(Synthetic {
        frames: 240,
        fps: 30,
        gop: 30,
        size: (128, 96),
        tracks: 0,
        color: Color::default(),
    });
    let file = mp4::read(&bytes).expect("the synthetic clip reads");
    let sample = bytes.len() / file.samples.len();
    let piece = |from_us, to_us, speed_pct| Piece {
        from_us,
        to_us,
        speed_pct,
        ..Default::default()
    };
    let mut most = Vec::new();
    for seconds in [2, 6] {
        let mut edits = EditList::new("clip.mp4", 8_000_000, 0);
        edits.pieces = vec![
            piece(0, 1_000_000, 100),
            piece(1_000_000, (1 + seconds) * 1_000_000, 25),
        ];
        let plan = plan(&file, &file.audio, &edits).expect("plans");
        assert_eq!(plan.mode, Mode::Smart);
        let held = held(&plan, &bytes, &file);
        eprintln!(
            "  {} re-encoded pictures, {:.1} MB, took {:.1} MB",
            plan.encoded,
            (plan.encoded as usize * sample) as f64 / 1e6,
            held as f64 / 1e6
        );
        most.push(held);
    }
    // Two groups of pictures at a time, one held and one on its way, and no more for
    // three times as many.
    assert!(most[1] < 4 * 30 * sample, "{most:?}");
    assert!(most[1] < most[0] * 5 / 4, "{most:?}");
}
