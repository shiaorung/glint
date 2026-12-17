//! Target-size encode, pure: which encode to try for a preset, and, when a
//! result is too big, which to try next.
//!
//! - **The first encode** gets the bitrate the cap allows: the cap less
//!   [`Ladder::overhead`], spread over the clip, less the sound. It runs on the
//!   first rung of the ladder where that bitrate still gives every pixel of every
//!   frame [`Ladder::min_bits_per_pixel`]; with none, the last rung.
//! - **A result over the cap** is tried again at a bitrate scaled down by how far
//!   over it was, on the same rung while the pixels still get enough bits, else on
//!   the next rung down.
//! - **A preset without a cap** is one encode at its bitrate.
//!
//! The frame rate only ever drops by keeping every n-th frame, so motion stays even.

use crate::edits::{Aspect, CropKey, EditList};
use crate::presets::{Ladder, MB, Preset};

/// The picture a share starts from: the clip's, after its crop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    /// Width, px.
    pub width: u32,
    /// Height, px.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
}

/// One encode to try.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attempt {
    /// Which try this is, from 1.
    pub number: u32,
    /// The rung it is on (index into [`Ladder::rungs`]); 0 without a cap.
    pub rung: usize,
    /// Output width, px (even).
    pub width: u32,
    /// Output height, px (even).
    pub height: u32,
    /// Every how many source frames one is kept.
    pub every: u32,
    /// Output frames per second.
    pub fps: u32,
    /// Video bitrate, kbit/s.
    pub video_kbps: u32,
    /// Sound bitrate, kbit/s.
    pub audio_kbps: u32,
}

/// Why a preset cannot take a clip.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum Refused {
    /// The clip is longer than the preset allows.
    #[error("{seconds:.1} s is longer than the {max:.1} s allowed")]
    TooLong {
        /// The clip's length, s.
        seconds: f64,
        /// The preset's limit, s.
        max: f64,
    },
    /// The cap leaves too few bits for any picture.
    #[error("the cap leaves {kbps} kbit/s for the picture")]
    TooSmall {
        /// What is left for the video, kbit/s.
        kbps: u32,
    },
}

/// What to do after an encode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// It fits: done.
    Fits,
    /// Too big: try this.
    Retry(Attempt),
    /// Too big, and nothing left to try.
    GiveUp,
}

/// The preset's cap, bytes; `None` without one.
pub fn cap_bytes(preset: &Preset) -> Option<u64> {
    (preset.size_mb > 0.0).then_some((preset.size_mb * MB) as u64)
}

/// The first encode for a clip of `seconds` with `picture` to `preset`.
pub fn first(
    preset: &Preset,
    ladder: &Ladder,
    picture: Picture,
    seconds: f64,
) -> Result<Attempt, Refused> {
    if preset.max_seconds > 0.0 && seconds > preset.max_seconds + 1e-3 {
        return Err(Refused::TooLong {
            seconds,
            max: preset.max_seconds,
        });
    }
    let Some(cap) = cap_bytes(preset) else {
        let (width, height) = fit(picture, preset.max_size);
        let every = every(picture.fps, preset.max_fps);
        return Ok(Attempt {
            number: 1,
            rung: 0,
            width,
            height,
            every,
            fps: fps(picture.fps, every),
            video_kbps: preset.bitrate_kbps,
            audio_kbps: preset.audio_kbps,
        });
    };
    let budget = video_budget_kbps(cap, ladder.overhead, seconds, preset.audio_kbps);
    if budget < f64::from(ladder.min_video_kbps) {
        return Err(Refused::TooSmall {
            kbps: budget.max(0.0) as u32,
        });
    }
    let rungs = rungs(preset, ladder, picture);
    let rung = rungs
        .iter()
        .position(|r| enough(budget, r, ladder))
        .unwrap_or(rungs.len() - 1);
    Ok(on_rung(1, rung, &rungs[rung], budget, preset.audio_kbps))
}

/// After `last` came out at `bytes`: done, or what to try next.
pub fn next(
    preset: &Preset,
    ladder: &Ladder,
    picture: Picture,
    seconds: f64,
    last: &Attempt,
    bytes: u64,
) -> Next {
    let Some(cap) = cap_bytes(preset) else {
        return Next::Fits;
    };
    if bytes <= cap {
        return Next::Fits;
    }
    if last.number >= ladder.attempts {
        return Next::GiveUp;
    }
    // Scale the video's bits by how far over it came out, aiming for the cap less
    // its overhead.
    let audio_bits = f64::from(last.audio_kbps) * 1000.0 * seconds;
    let target = cap as f64 * 8.0 * (1.0 - ladder.overhead) - audio_bits;
    let made = (bytes as f64 * 8.0 - audio_bits).max(1.0);
    let kbps = f64::from(last.video_kbps) * (target / made).min(1.0);
    if kbps < f64::from(ladder.min_video_kbps) {
        return Next::GiveUp;
    }
    let rungs = rungs(preset, ladder, picture);
    let mut rung = last.rung.min(rungs.len() - 1);
    if !enough(kbps, &rungs[rung], ladder) && rung + 1 < rungs.len() {
        rung += 1;
    }
    Next::Retry(on_rung(
        last.number + 1,
        rung,
        &rungs[rung],
        kbps,
        last.audio_kbps,
    ))
}

/// The crop a share of `edits` uses for `preset` on pictures of `frame`: the
/// edit's when the preset takes any shape or the edit's is already its shape;
/// otherwise the preset's shape, as large as fits, around the edit's crop's centre
/// (the picture's without one).
pub fn crop(preset: &Preset, edits: &EditList, frame: (u32, u32)) -> Option<CropKey> {
    let mine = edits.crop();
    let Some(shape) = preset.shape.aspect() else {
        return mine;
    };
    if let Some(key) = mine
        && Aspect::of(&key, frame) == Some(shape)
    {
        return Some(key);
    }
    let center = mine.map_or((0.5, 0.5), |k| k.center());
    Some(CropKey::framed(shape, frame, 1.0, center))
}

/// A rung held to the clip and the preset: output size and frame keeping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rung {
    width: u32,
    height: u32,
    every: u32,
    fps: u32,
}

/// The ladder's rungs for this clip and preset, in order, without repeats.
fn rungs(preset: &Preset, ladder: &Ladder, picture: Picture) -> Vec<Rung> {
    let mut out: Vec<Rung> = Vec::new();
    for [size, rate] in &ladder.rungs {
        let size = if preset.max_size > 0 {
            (*size).min(preset.max_size)
        } else {
            *size
        };
        let rate = if preset.max_fps > 0 {
            (*rate).min(preset.max_fps)
        } else {
            *rate
        };
        let (width, height) = fit(picture, size);
        let every = every(picture.fps, rate);
        let rung = Rung {
            width,
            height,
            every,
            fps: fps(picture.fps, every),
        };
        if !out.contains(&rung) {
            out.push(rung);
        }
    }
    if out.is_empty() {
        let (width, height) = fit(picture, preset.max_size);
        out.push(Rung {
            width,
            height,
            every: 1,
            fps: picture.fps,
        });
    }
    out
}

fn on_rung(number: u32, index: usize, rung: &Rung, kbps: f64, audio_kbps: u32) -> Attempt {
    Attempt {
        number,
        rung: index,
        width: rung.width,
        height: rung.height,
        every: rung.every,
        fps: rung.fps,
        video_kbps: kbps.max(1.0) as u32,
        audio_kbps,
    }
}

/// Whether `kbps` gives each pixel of each frame of `rung` enough bits.
fn enough(kbps: f64, rung: &Rung, ladder: &Ladder) -> bool {
    let pixels = f64::from(rung.width) * f64::from(rung.height) * f64::from(rung.fps.max(1));
    kbps * 1000.0 / pixels >= ladder.min_bits_per_pixel
}

/// The video bitrate a cap allows over `seconds`, kbit/s.
fn video_budget_kbps(cap: u64, overhead: f64, seconds: f64, audio_kbps: u32) -> f64 {
    let bits = cap as f64 * 8.0 * (1.0 - overhead);
    bits / seconds.max(1e-3) / 1000.0 - f64::from(audio_kbps)
}

/// `picture` scaled so its shorter side is at most `short` (0: as it is), both
/// sides even, the shape kept.
fn fit(picture: Picture, short: u32) -> (u32, u32) {
    let even = |v: f64| ((v.round() as u32) & !1).max(2);
    let (w, h) = (f64::from(picture.width), f64::from(picture.height));
    let shorter = w.min(h);
    if short == 0 || shorter <= f64::from(short) {
        return (even(w), even(h));
    }
    let scale = f64::from(short) / shorter;
    (even(w * scale), even(h * scale))
}

/// Every how many frames one is kept so `source` fps is at most `most` (0: all).
fn every(source: u32, most: u32) -> u32 {
    if most == 0 || source <= most {
        1
    } else {
        source.div_ceil(most)
    }
}

fn fps(source: u32, every: u32) -> u32 {
    (f64::from(source) / f64::from(every.max(1))).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::{Presets, Shape};

    fn discord() -> (Preset, Ladder) {
        let seed = Presets::default();
        (seed.presets[0].clone(), seed.ladder)
    }

    const QHD: Picture = Picture {
        width: 2560,
        height: 1440,
        fps: 60,
    };

    #[test]
    fn a_minute_in_ten_megabytes_is_720p30_at_the_bitrate_the_cap_allows() {
        let (preset, ladder) = discord();
        let a = first(&preset, &ladder, QHD, 60.0).unwrap();
        // 10 MB less 4%, over 60 s, less 128 kbit/s of sound.
        assert_eq!(a.video_kbps, 1152);
        assert_eq!((a.width, a.height, a.fps, a.every), (1280, 720, 30, 2));
        let total = (f64::from(a.video_kbps + a.audio_kbps) * 1000.0 * 60.0 / 8.0) as u64;
        assert!(total <= cap_bytes(&preset).unwrap(), "{total}");
    }

    #[test]
    fn a_short_clip_keeps_more_and_the_preset_holds_the_size() {
        let (preset, ladder) = discord();
        let a = first(&preset, &ladder, QHD, 15.0).unwrap();
        assert_eq!((a.width, a.height, a.fps), (1920, 1080, 60), "{a:?}");
        // A 9:16 crop: its shorter side is the width, kept as it is under 1080.
        let tall = Picture {
            width: 810,
            height: 1440,
            fps: 60,
        };
        let a = first(&preset, &ladder, tall, 15.0).unwrap();
        assert_eq!((a.width, a.height), (810, 1440));
    }

    #[test]
    fn too_big_retries_lower_then_steps_down_then_gives_up() {
        let (preset, ladder) = discord();
        let cap = cap_bytes(&preset).unwrap();
        let a = first(&preset, &ladder, QHD, 30.0).unwrap();
        assert_eq!((a.height, a.fps), (720, 60), "{a:?}");
        assert_eq!(next(&preset, &ladder, QHD, 30.0, &a, cap), Next::Fits);
        // 2% over: the bitrate drops by more than 2%, still enough for 720p60.
        let Next::Retry(b) = next(&preset, &ladder, QHD, 30.0, &a, cap * 102 / 100) else {
            panic!()
        };
        assert_eq!((b.number, b.rung, b.height, b.fps), (2, a.rung, 720, 60));
        assert!(
            f64::from(b.video_kbps) < f64::from(a.video_kbps) / 1.02,
            "{b:?}"
        );
        // Twice over: too few bits for 720p60, so 720p30.
        let Next::Retry(c) = next(&preset, &ladder, QHD, 30.0, &b, cap * 2) else {
            panic!()
        };
        assert_eq!((c.height, c.fps, c.every), (720, 30, 2), "{c:?}");
        let mut last = c;
        last.number = ladder.attempts;
        assert_eq!(
            next(&preset, &ladder, QHD, 30.0, &last, cap * 2),
            Next::GiveUp
        );
    }

    #[test]
    fn limits_refuse_and_presets_without_a_cap_encode_once() {
        let (preset, ladder) = discord();
        assert_eq!(
            first(&preset, &ladder, QHD, 2000.0),
            Err(Refused::TooSmall { kbps: 0 })
        );
        let x = Presets::default().presets[2].clone();
        assert!(matches!(
            first(&x, &ladder, QHD, 200.0),
            Err(Refused::TooLong { .. })
        ));
        let shorts = Presets::default().presets[1].clone();
        assert_eq!(shorts.shape, Shape::Tall);
        let a = first(&shorts, &ladder, QHD, 90.0).unwrap();
        assert_eq!((a.width, a.height, a.video_kbps), (1920, 1080, 12_000));
        assert_eq!(next(&shorts, &ladder, QHD, 90.0, &a, u64::MAX), Next::Fits);
    }

    #[test]
    fn a_tall_preset_keeps_a_tall_crop_and_frames_one_otherwise() {
        let frame = (2560, 1440);
        let shorts = Presets::default().presets[1].clone();
        let discord = Presets::default().presets[0].clone();
        let mut edits = EditList::new("clip.mp4", 30_000_000, 1);
        assert_eq!(crop(&discord, &edits, frame), None);
        let tall = crop(&shorts, &edits, frame).unwrap();
        assert_eq!(Aspect::of(&tall, frame), Some(Aspect::Tall));
        assert!((tall.center().0 - 0.5).abs() < 1e-9);
        // The edit's square crop at the left: the tall one is framed around it.
        let square = CropKey::framed(Aspect::Square, frame, 1.0, (0.3, 0.5));
        edits.set_crop(Some(square));
        assert_eq!(crop(&discord, &edits, frame), Some(square));
        let around = crop(&shorts, &edits, frame).unwrap();
        assert_eq!(Aspect::of(&around, frame), Some(Aspect::Tall));
        assert!((around.center().0 - 0.3).abs() < 1e-3, "{around:?}");
        // Already tall: kept as edited.
        let mine = CropKey::framed(Aspect::Tall, frame, 1.5, (0.6, 0.4));
        edits.set_crop(Some(mine));
        assert_eq!(crop(&shorts, &edits, frame), Some(mine));
    }

    #[test]
    fn frame_rates_drop_by_whole_frames_and_sizes_stay_even() {
        assert_eq!((every(144, 60), fps(144, every(144, 60))), (3, 48));
        assert_eq!(every(60, 0), 1);
        let odd = Picture {
            width: 811,
            height: 1441,
            fps: 60,
        };
        assert_eq!(fit(odd, 0), (810, 1440));
        assert_eq!(fit(QHD, 720), (1280, 720));
    }
}
