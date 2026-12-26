//! x264 as the user installed it, as data: which programs
//! count, the arguments each is run with, and how its output splits into pictures.
//! Pure: `x264` runs the program.
//!
//! Glint ships no x264. It runs `x264.exe`, or `ffmpeg.exe` with its libx264,
//! found on the PATH, as a separate program fed NV12 pictures on its standard input
//! and read for H.264 on its standard output.

use std::path::{Path, PathBuf};

use glint_core::config::{Preset, Profile};
use glint_core::media::{ColorRange, ColorSpace, RateControl};

use crate::Settings;

/// The program x264 comes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// x264's own command line program.
    X264,
    /// ffmpeg, through its libx264.
    Ffmpeg,
}

impl Tool {
    /// Every program, in the order tried.
    pub const ALL: [Tool; 2] = [Tool::X264, Tool::Ffmpeg];

    /// The program's file name, without the platform's extension.
    pub fn stem(self) -> &'static str {
        match self {
            Tool::X264 => "x264",
            Tool::Ffmpeg => "ffmpeg",
        }
    }
}

/// The programs to try, in order: x264's own in each folder of the PATH first, then
/// ffmpeg's. `suffix` is the platform's executable extension (`.exe`); `exists`
/// says whether a file is there.
pub fn candidates(
    dirs: &[PathBuf],
    suffix: &str,
    exists: impl Fn(&Path) -> bool,
) -> Vec<(Tool, PathBuf)> {
    Tool::ALL
        .into_iter()
        .flat_map(|tool| {
            dirs.iter()
                .map(move |dir| (tool, dir.join(format!("{}{suffix}", tool.stem()))))
        })
        .filter(|(_, path)| exists(path))
        .collect()
}

/// How hard x264 works on each frame: a game is running beside it, so Glint's
/// presets sit at the fast end of x264's, where OBS's own x264 default is.
pub fn preset(preset: Preset) -> &'static str {
    match preset {
        Preset::Speed => "superfast",
        Preset::Balanced => "veryfast",
        Preset::Quality => "faster",
        Preset::HighQuality => "medium",
    }
}

/// The options both programs give x264, by its own names (`x264 --help`), each as
/// name and value; a value of `None` is a switch.
///
/// - Zero latency: each picture comes out before the next goes in, as Glint asks of
///   the hardware encoders, so a clip saved now holds what was just played. It
///   cannot read ahead (look-ahead is off).
/// - No B-frames: pictures come out in the order they went in, each with its time.
/// - A keyframe every `gop_frames`, never at scene cuts, each with its parameter
///   sets, so a clip can start at any of them.
/// - An access unit delimiter before each picture, to split the stream by.
pub fn options(settings: &Settings) -> Vec<(&'static str, Option<String>)> {
    let kbps = |bps: u64| Some(bps.div_ceil(1000).max(1).to_string());
    let mut out = vec![
        ("keyint", Some(settings.gop_frames.max(1).to_string())),
        ("scenecut", Some("0".into())),
        ("bframes", Some("0".into())),
        ("repeat-headers", None),
        ("aud", None),
    ];
    match settings.rate_control {
        RateControl::Cbr => out.extend([
            ("bitrate", kbps(settings.bitrate)),
            ("vbv-maxrate", kbps(settings.bitrate)),
            ("vbv-bufsize", kbps(settings.bitrate)),
        ]),
        RateControl::Vbr => out.extend([
            ("bitrate", kbps(settings.bitrate)),
            ("vbv-maxrate", kbps(settings.peak)),
            ("vbv-bufsize", kbps(settings.peak)),
        ]),
        // x264's constant rate factor is its quality scale, under the same peak.
        RateControl::Qvbr => out.extend([
            (
                "crf",
                Some(
                    settings
                        .depth
                        .map_or(23, |d| d.quality.clamp(1, 51))
                        .to_string(),
                ),
            ),
            ("vbv-maxrate", kbps(settings.peak)),
            ("vbv-bufsize", kbps(settings.peak)),
        ]),
        RateControl::Cqp => out.push(("qp", Some(settings.qp.min(51).to_string()))),
    }
    if settings.depth.is_some_and(|d| !d.psycho_visual) {
        out.push(("no-psy", None));
    }
    let transfer = match settings.color.space {
        ColorSpace::Srgb => "iec61966-2-1",
        ColorSpace::Rec709 => "bt709",
    };
    out.extend([
        ("colorprim", Some("bt709".into())),
        ("transfer", Some(transfer.into())),
        ("colormatrix", Some("bt709".into())),
        ("range", Some(range(settings.color.range).into())),
    ]);
    out
}

fn range(range: ColorRange) -> &'static str {
    match range {
        ColorRange::Full => "pc",
        ColorRange::Limited => "tv",
    }
}

fn profile(settings: &Settings) -> Option<&'static str> {
    settings.depth.map(|d| match d.profile {
        Profile::Baseline => "baseline",
        Profile::Main => "main",
        Profile::High => "high",
    })
}

/// The arguments `tool` is run with to encode `settings`' pictures, NV12 on its
/// standard input, into H.264 (Annex B) on its standard output; errors only on its
/// standard error.
pub fn args(tool: Tool, settings: &Settings) -> Vec<String> {
    let size = format!("{}x{}", settings.width, settings.height);
    let fps = settings.fps.max(1).to_string();
    let preset = preset(settings.depth.map(|d| d.preset).unwrap_or_default());
    let options = options(settings);
    let mut out: Vec<String> = Vec::new();
    match tool {
        Tool::X264 => {
            out.extend(
                [
                    "--log-level",
                    "error",
                    "--no-progress",
                    "--demuxer",
                    "raw",
                    "--input-csp",
                    "nv12",
                    "--input-res",
                    &size,
                    "--fps",
                    &fps,
                    // The pictures are already in the range declared: none is
                    // converted.
                    "--input-range",
                    range(settings.color.range),
                    "--preset",
                    preset,
                    "--tune",
                    "zerolatency",
                ]
                .map(String::from),
            );
            if let Some(profile) = profile(settings) {
                out.extend(["--profile".into(), profile.into()]);
            }
            for (name, value) in options {
                out.push(format!("--{name}"));
                out.extend(value);
            }
            out.extend(["--muxer", "raw", "--output", "-", "-"].map(String::from));
        }
        Tool::Ffmpeg => {
            out.extend(
                [
                    "-hide_banner",
                    "-nostdin",
                    "-nostats",
                    "-loglevel",
                    "error",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "nv12",
                    "-video_size",
                    &size,
                    "-framerate",
                    &fps,
                    // The range on both sides: ffmpeg sets the stream's own (its
                    // libx264 overrides x264's), and with the input's the same it
                    // converts nothing.
                    "-color_range",
                    range(settings.color.range),
                    "-i",
                    "pipe:0",
                    "-an",
                    "-c:v",
                    "libx264",
                    "-color_range",
                    range(settings.color.range),
                    "-preset",
                    preset,
                    "-tune",
                    "zerolatency",
                ]
                .map(String::from),
            );
            if let Some(profile) = profile(settings) {
                out.extend(["-profile:v".into(), profile.into()]);
            }
            let params: Vec<String> = options
                .into_iter()
                .map(|(name, value)| format!("{name}={}", value.as_deref().unwrap_or("1")))
                .collect();
            out.extend(["-x264-params".into(), params.join(":")]);
            out.extend(["-f", "h264", "pipe:1"].map(String::from));
        }
    }
    out
}

/// H.264's access unit delimiter, the NAL unit each picture starts with.
const AUD: u8 = 9;

/// Splits x264's output, as it arrives, into its pictures: each starts at an
/// access unit delimiter.
#[derive(Debug, Default)]
pub struct Units {
    buf: Vec<u8>,
    /// Where the search for the next delimiter goes on from.
    from: usize,
}

impl Units {
    /// Takes `bytes` and returns every picture they finish.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(cut) = self.next_cut() {
            out.push(self.buf.drain(..cut).collect());
            self.from = 0;
        }
        out
    }

    /// The last picture, once the output has ended.
    pub fn finish(&mut self) -> Option<Vec<u8>> {
        self.from = 0;
        (!self.buf.is_empty()).then(|| std::mem::take(&mut self.buf))
    }

    /// Where the picture after the first one in the buffer starts.
    fn next_cut(&mut self) -> Option<usize> {
        let buf = &self.buf;
        let mut i = self.from;
        while i + 4 <= buf.len() {
            if buf[i..i + 3] == [0, 0, 1] && buf[i + 3] & 0x1f == AUD {
                // A four-byte start code's first zero goes with its picture.
                let cut = if i > 0 && buf[i - 1] == 0 { i - 1 } else { i };
                if cut > 0 {
                    return Some(cut);
                }
            }
            i += 1;
        }
        self.from = i;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Tool, Units, args, candidates, options};
    use crate::Settings;
    use glint_core::config::{Encode, Preset, Profile};
    use glint_core::media::{Codec, ColorRange, ColorSpace, RateControl};
    use std::path::{Path, PathBuf};

    fn settings(rate_control: RateControl) -> Settings {
        let encode = Encode {
            codec: Codec::H264,
            rate_control,
            bitrate_kbps: 20_000,
            max_bitrate_kbps: 30_000,
            qp: 20,
            quality: 18,
            preset: Preset::Quality,
            profile: Profile::High,
            keyframe_seconds: 1.0,
            ..Encode::default()
        };
        Settings::asked(&encode, 1920, 1080, 60)
    }

    fn find<'a>(options: &'a [(&str, Option<String>)], name: &str) -> Option<&'a str> {
        options
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_deref().unwrap_or(""))
    }

    #[test]
    fn each_rate_control_is_x264s_own() {
        let cbr = options(&settings(RateControl::Cbr));
        assert_eq!(find(&cbr, "bitrate"), Some("20000"));
        assert_eq!(find(&cbr, "vbv-maxrate"), Some("20000"));
        let vbr = options(&settings(RateControl::Vbr));
        assert_eq!(find(&vbr, "bitrate"), Some("20000"));
        assert_eq!(find(&vbr, "vbv-maxrate"), Some("30000"));
        let qvbr = options(&settings(RateControl::Qvbr));
        assert_eq!(find(&qvbr, "crf"), Some("18"));
        assert_eq!(find(&qvbr, "bitrate"), None);
        assert_eq!(find(&qvbr, "vbv-bufsize"), Some("30000"));
        let cqp = options(&settings(RateControl::Cqp));
        assert_eq!(find(&cqp, "qp"), Some("20"));
        assert_eq!(find(&cqp, "vbv-maxrate"), None);
        // Every clip can start at any keyframe: one a second, with its sets.
        assert_eq!(find(&cbr, "keyint"), Some("60"));
        assert_eq!(find(&cbr, "scenecut"), Some("0"));
        assert_eq!(find(&cbr, "bframes"), Some("0"));
        assert_eq!(find(&cbr, "repeat-headers"), Some(""));
        assert_eq!(find(&cbr, "aud"), Some(""));
        assert_eq!(find(&cbr, "no-psy"), None);
    }

    #[test]
    fn the_color_declared_is_the_color_drawn() {
        let mut s = settings(RateControl::Cbr);
        let o = options(&s);
        assert_eq!(find(&o, "transfer"), Some("bt709"));
        assert_eq!(find(&o, "range"), Some("tv"));
        s.color.space = ColorSpace::Srgb;
        s.color.range = ColorRange::Full;
        let o = options(&s);
        assert_eq!(find(&o, "transfer"), Some("iec61966-2-1"));
        assert_eq!(find(&o, "range"), Some("pc"));
        let a = args(Tool::X264, &s);
        let at = a
            .iter()
            .position(|x| x == "--input-range")
            .expect("input range");
        assert_eq!(a[at + 1], "pc");
    }

    #[test]
    fn each_program_reads_nv12_and_writes_h264_on_its_pipes() {
        let s = settings(RateControl::Vbr);
        let x = args(Tool::X264, &s);
        let joined = x.join(" ");
        for part in [
            "--demuxer raw --input-csp nv12 --input-res 1920x1080 --fps 60",
            "--preset faster --tune zerolatency --profile high",
            "--keyint 60 --scenecut 0 --bframes 0 --repeat-headers --aud",
            "--muxer raw --output - -",
        ] {
            assert!(joined.contains(part), "{part} in {joined}");
        }
        assert!(joined.ends_with("--output - -"));
        let f = args(Tool::Ffmpeg, &s).join(" ");
        for part in [
            "-f rawvideo -pix_fmt nv12 -video_size 1920x1080 -framerate 60 -color_range tv -i pipe:0",
            "-c:v libx264 -color_range tv -preset faster -tune zerolatency -profile:v high",
            "-x264-params keyint=60:scenecut=0:bframes=0:repeat-headers=1:aud=1:bitrate=20000",
            "-f h264 pipe:1",
        ] {
            assert!(f.contains(part), "{part} in {f}");
        }
        // Plain settings name no profile: x264 picks.
        let plain = s.plain();
        assert!(!args(Tool::Ffmpeg, &plain).iter().any(|a| a == "-profile:v"));
    }

    #[test]
    fn x264s_own_program_is_tried_before_ffmpeg_in_every_folder() {
        let dirs = [PathBuf::from("a"), PathBuf::from("b")];
        let there = |p: &Path| [Path::new("a/ffmpeg.exe"), Path::new("b/x264.exe")].contains(&p);
        assert_eq!(
            candidates(&dirs, ".exe", there),
            [
                (Tool::X264, PathBuf::from("b/x264.exe")),
                (Tool::Ffmpeg, PathBuf::from("a/ffmpeg.exe")),
            ]
        );
    }

    #[test]
    fn the_output_splits_into_pictures_at_each_delimiter_however_it_arrives() {
        // Two pictures: a keyframe with its sets, then one slice; four- and
        // three-byte start codes.
        let first: Vec<u8> = [
            &[0, 0, 0, 1, 9, 0x10][..],
            &[0, 0, 0, 1, 0x67, 1, 2],
            &[0, 0, 0, 1, 0x68, 3],
            &[0, 0, 1, 0x65, 4, 5, 6],
        ]
        .concat();
        let second: Vec<u8> = [&[0, 0, 0, 1, 9, 0x30][..], &[0, 0, 1, 0x41, 7, 8]].concat();
        let stream = [first.clone(), second.clone()].concat();
        for chunk in 1..stream.len() {
            let mut units = Units::default();
            let mut out = Vec::new();
            for piece in stream.chunks(chunk) {
                out.extend(units.push(piece));
            }
            out.extend(units.finish());
            assert_eq!(out, [first.clone(), second.clone()], "chunks of {chunk}");
        }
        assert_eq!(Units::default().finish(), None);
    }
}
