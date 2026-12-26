//! What the FFmpeg decoder decides, apart from FFmpeg itself: when it reads a
//! video instead of Windows, which libraries it accepts, what it may open, and how
//! its times and colors read. Pure, so it is tested on any OS; the Windows modules
//! that decode ask it.
//!
//! The numbers are FFmpeg's own, from the headers of the build Glint ships
//! (FFmpeg 8.1: avcodec 62, avformat 62, avutil 60, swscale 9).

/// Which decoders read a video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// Windows' own, through Media Foundation: on the GPU where it can.
    Windows,
    /// FFmpeg's, shipped beside Glint: on the processor.
    Ffmpeg,
}

/// The order the decoders are tried in: Windows' first, which decode on the GPU
/// where they can, unless FFmpeg's are asked for first.
pub fn order(ffmpeg_first: bool) -> [Engine; 2] {
    if ffmpeg_first {
        [Engine::Ffmpeg, Engine::Windows]
    } else {
        [Engine::Windows, Engine::Ffmpeg]
    }
}

/// The first engine of `order` that `open` opens a video with and `first` reads a
/// picture from: the engine, its reader and the picture. A file that opens but
/// gives no picture, or fails at its first, goes to the next engine. Every
/// engine's error, in order, when none reads it.
pub fn first_that_reads<R, P>(
    order: &[Engine],
    mut open: impl FnMut(Engine) -> Result<R, String>,
    mut first: impl FnMut(&mut R) -> Result<Option<P>, String>,
) -> Result<(Engine, R, P), Vec<String>> {
    let mut errors = Vec::new();
    for &engine in order {
        let read = open(engine).and_then(|mut reader| match first(&mut reader)? {
            Some(picture) => Ok((reader, picture)),
            None => Err("no pictures".to_owned()),
        });
        match read {
            Ok((reader, picture)) => return Ok((engine, reader, picture)),
            Err(error) => errors.push(format!("{engine:?}: {error}")),
        }
    }
    Err(errors)
}

/// The library majors this code was written against: a struct's fields keep their
/// places within a major, so these and no others are loaded.
pub const MAJORS: Majors = Majors {
    avcodec: 62,
    avformat: 62,
    avutil: 60,
    swscale: 9,
};

/// The file names of the libraries, in the order they are loaded: each after the
/// ones it needs.
pub const LIBRARIES: [&str; 4] = [
    "avutil-60.dll",
    "avcodec-62.dll",
    "avformat-62.dll",
    "swscale-9.dll",
];

/// The containers it may open: the demuxers' names. Local video files only.
pub const FORMATS: &str = "mov,matroska,avi";

/// The decoders it may use: video only. AV1 is dav1d's.
pub const CODECS: &str = "h264,hevc,libdav1d,vp8,vp9,mpeg4,mpeg2video,prores,mjpeg";

/// The protocols it may read through: the file system only, never the network.
pub const PROTOCOLS: &str = "file";

/// Each library's major version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Majors {
    /// libavcodec.
    pub avcodec: u32,
    /// libavformat.
    pub avformat: u32,
    /// libavutil.
    pub avutil: u32,
    /// libswscale.
    pub swscale: u32,
}

impl Majors {
    /// The majors of versions as the libraries report them (`major << 16 |
    /// minor << 8 | micro`).
    pub fn of(avcodec: u32, avformat: u32, avutil: u32, swscale: u32) -> Self {
        Self {
            avcodec: avcodec >> 16,
            avformat: avformat >> 16,
            avutil: avutil >> 16,
            swscale: swscale >> 16,
        }
    }
}

/// FFmpeg's "no time" (`AV_NOPTS_VALUE`).
const NO_TIME: i64 = i64::MIN;

/// 100 ns units a second: media time as Windows counts it.
const HNS: i128 = 10_000_000;

/// A timestamp `ticks` of `base` (numerator, denominator seconds) in 100 ns
/// units, to the nearest, signed: an edit list can put a picture before zero.
/// `None` when it is missing or the base is not a time.
pub fn hns_of(ticks: i64, base: (i32, i32)) -> Option<i64> {
    let (num, den) = base;
    if ticks == NO_TIME || num <= 0 || den <= 0 {
        return None;
    }
    let scaled = i128::from(ticks) * i128::from(num) * HNS;
    let den = i128::from(den);
    i64::try_from((scaled * 2 + den).div_euclid(den * 2)).ok()
}

/// 100 ns units `hns` in ticks of `base`, to the nearest: where a seek aims (a
/// time read by [`hns_of`] comes back to its own tick).
pub fn ticks_of(hns: i64, base: (i32, i32)) -> i64 {
    let (num, den) = base;
    if num <= 0 || den <= 0 {
        return 0;
    }
    let unit = i128::from(num) * HNS;
    let ticks = (i128::from(hns) * i128::from(den) * 2 + unit).div_euclid(unit * 2);
    i64::try_from(ticks).unwrap_or(if ticks < 0 { i64::MIN + 1 } else { i64::MAX })
}

/// The YUV matrix to read a picture with, as swscale names it (`SWS_CS_*`), from
/// the picture's colorspace (`AVCOL_SPC_*`). An unsaid one is read as Windows
/// reads it: BT.709 from 720 lines up, BT.601 below.
pub fn matrix(colorspace: i32, height: u32) -> i32 {
    const BT709: i32 = 1;
    const BT601: i32 = 5;
    const SMPTE240M: i32 = 7;
    const BT2020: i32 = 9;
    match colorspace {
        1 => BT709,
        5 | 6 => BT601,
        7 => SMPTE240M,
        9 | 10 => BT2020,
        _ if height >= 720 => BT709,
        _ => BT601,
    }
}

/// Whether a picture's samples use the full range (`AVCOL_RANGE_JPEG`), not the
/// limited one video usually has.
pub fn full_range(color_range: i32) -> bool {
    color_range == 2
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake engine: `Err` to open, or the pictures it would give (an `Err` among
    /// them fails there).
    type Fake = Result<Vec<Result<u32, String>>, String>;

    fn read_with(
        order: &[Engine],
        windows: Fake,
        ffmpeg: Fake,
    ) -> Result<(Engine, u32), Vec<String>> {
        let (mut windows, mut ffmpeg) = (Some(windows), Some(ffmpeg));
        first_that_reads(
            order,
            |engine| {
                match engine {
                    Engine::Windows => windows.take(),
                    Engine::Ffmpeg => ffmpeg.take(),
                }
                .expect("each engine is tried once")
                .map(Vec::into_iter)
            },
            |pictures| pictures.next().transpose(),
        )
        .map(|(engine, _, picture)| (engine, picture))
    }

    #[test]
    fn windows_reads_first_and_ffmpeg_takes_any_file_it_cannot() {
        let windows = order(false);
        let some = || Ok(vec![Ok(1), Ok(2)]);
        assert_eq!(
            read_with(&windows, some(), some()),
            Ok((Engine::Windows, 1))
        );
        // Windows cannot open it (no decoder for the codec, say).
        let cannot = || Err("no decoder".to_owned());
        assert_eq!(
            read_with(&windows, cannot(), some()),
            Ok((Engine::Ffmpeg, 1))
        );
        // It opens, then fails at the first picture, or has none.
        let fails = || Ok(vec![Err("decode".to_owned())]);
        assert_eq!(
            read_with(&windows, fails(), some()),
            Ok((Engine::Ffmpeg, 1))
        );
        assert_eq!(
            read_with(&windows, Ok(vec![]), some()),
            Ok((Engine::Ffmpeg, 1))
        );
        // Asked for, FFmpeg first; Windows when FFmpeg is not there.
        let ffmpeg = order(true);
        assert_eq!(read_with(&ffmpeg, some(), some()), Ok((Engine::Ffmpeg, 1)));
        let missing = || Err("avutil-60.dll: not found".to_owned());
        assert_eq!(
            read_with(&ffmpeg, some(), missing()),
            Ok((Engine::Windows, 1))
        );
        // Neither: both say why, in order.
        assert_eq!(
            read_with(&windows, cannot(), missing()),
            Err(vec![
                "Windows: no decoder".to_owned(),
                "Ffmpeg: avutil-60.dll: not found".to_owned()
            ])
        );
        assert_eq!(
            read_with(&[Engine::Windows], Ok(vec![]), some()),
            Err(vec!["Windows: no pictures".to_owned()])
        );
    }

    #[test]
    fn only_the_majors_written_for_are_accepted() {
        // The shipped build: avcodec 62.28.104, avformat 62.12.104, avutil
        // 60.26.104, swscale 9.5.104.
        let shipped = Majors::of(4_070_504, 4_066_408, 3_938_920, 591_208);
        assert_eq!(shipped, MAJORS);
        let next = Majors::of(63 << 16, 4_066_408, 3_938_920, 591_208);
        assert_ne!(next, MAJORS);
    }

    #[test]
    fn times_read_in_their_base_and_a_missing_one_is_none() {
        assert_eq!(hns_of(1_500, (1, 90_000)), Some(166_667));
        assert_eq!(hns_of(3, (1001, 60_000)), Some(500_500));
        assert_eq!(hns_of(-1_500, (1, 90_000)), Some(-166_667), "before zero");
        assert_eq!(hns_of(NO_TIME, (1, 90_000)), None);
        assert_eq!(hns_of(5, (0, 1)), None);
        assert_eq!(ticks_of(5_000_000, (1, 90_000)), 45_000);
        assert_eq!(ticks_of(-5_000_000, (1, 90_000)), -45_000);
        assert_eq!(ticks_of(5_000_000, (0, 0)), 0);
        // There and back lands on the same tick, whatever the base.
        for (ticks, base) in [
            (12_345, (1, 15_360)),
            (-7, (1, 90_000)),
            (1_001, (1001, 30_000)),
        ] {
            let hns = hns_of(ticks, base).expect("a time");
            assert_eq!(ticks_of(hns, base), ticks, "{ticks} of {base:?}");
        }
    }

    #[test]
    fn an_unsaid_matrix_follows_the_picture_s_height() {
        assert_eq!(matrix(1, 480), 1, "said: BT.709");
        assert_eq!(matrix(6, 1080), 5, "said: BT.601");
        assert_eq!(matrix(9, 2160), 9);
        assert_eq!(matrix(2, 1080), 1, "unsaid HD: BT.709");
        assert_eq!(matrix(2, 480), 5, "unsaid SD: BT.601");
        assert!(full_range(2));
        assert!(!full_range(1));
        assert!(!full_range(0));
    }
}
