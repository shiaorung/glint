//! Exports from synthetic clips, read back frame by frame and sample by sample
//! (the export checks on any OS):
//! - a cut on keyframes copies every byte and re-encodes nothing;
//! - a cut between keyframes re-encodes only up to the next one, to the frame;
//! - a crop re-encodes all of it, showing the right part of the right frame;
//! - gaps are black and silent, joins are sample-exact, volumes and tracks apply.

use std::io::Cursor;

use glint_core::edits::{
    Aspect, Blend, CropKey, EditList, Fill, Grid, Piece, Stretch, TrackEdit, Transition,
};
use glint_core::media::{Codec, Color, ColorRange, ColorSpace, Packet};
use glint_editor::plan::{Mix, Mode, Part, Ramp, Run, Step};
use glint_editor::soft::{
    BITS, BLOCK, SoftBackend, Synthetic, blend, pattern, read_audio, read_pattern, synthetic_clip,
};
use glint_editor::{ExportError, Source, export, export_to, plan};
use glint_encode::software::SoftwareDecoder;
use glint_mux::mp4::{self, Edit, File};
use glint_mux::nal::split_sample;

const FPS: u32 = 30;
const GOP: u32 = 30;

fn clip(size: (u32, u32), frames: u32) -> (Vec<u8>, File) {
    clip_with(size, frames, 2)
}

fn clip_with(size: (u32, u32), frames: u32, tracks: usize) -> (Vec<u8>, File) {
    colored_clip(size, frames, tracks, Color::default())
}

fn colored_clip(size: (u32, u32), frames: u32, tracks: usize, color: Color) -> (Vec<u8>, File) {
    let bytes = synthetic_clip(Synthetic {
        frames,
        fps: FPS,
        gop: GOP,
        size,
        tracks,
        color,
    });
    let file = mp4::read(&bytes).expect("the synthetic clip reads");
    (bytes, file)
}

/// Frame `n`'s start, µs.
fn at(n: u64) -> u64 {
    Grid::new(FPS).time_of(n)
}

fn edit_of(file: &File, pieces: &[(u64, u64, u64)]) -> EditList {
    let mut e = EditList::new("clip.mp4", 0, file.audio.len());
    e.pieces = pieces
        .iter()
        .map(|&(gap, from, to)| Piece {
            gap_us: at(gap),
            from_us: at(from),
            to_us: at(to),
            ..Default::default()
        })
        .collect();
    e
}

fn run(
    bytes: &[u8],
    file: &File,
    edits: &EditList,
) -> (glint_editor::Exported, Vec<u8>, glint_editor::Plan) {
    let plan = plan(file, &file.audio, edits).expect("plan");
    let mut backend = SoftBackend::new(file.clone(), Cursor::new(bytes));
    let (done, out) = export(
        &plan,
        Source {
            video: file,
            video_data: Cursor::new(bytes),
            audio: &file.audio,
            audio_data: Cursor::new(bytes),
        },
        &mut backend,
        Vec::new(),
        &mut |_| true,
    )
    .expect("export");
    (done, out, plan)
}

/// Every frame of `bytes`, decoded, as the frame index it shows (`None` for
/// black), seen through `origin` in a clip frame of `size`.
fn frames_of(bytes: &[u8], origin: (u32, u32), size: (u32, u32)) -> Vec<Option<u32>> {
    let file = mp4::read(bytes).expect("the export reads");
    let mut decoder = SoftwareDecoder::new(file.track.width, file.track.height)
        .with_color(Color::from_codes(file.track.color));
    file.samples
        .iter()
        .map(|s| {
            let picture = decoder
                .decode(split_sample(file.sample_data(bytes, s)))
                .expect("decodes")
                .expect("a picture");
            read_pattern(&picture, origin, size)
        })
        .collect()
}

/// A PCM track as played: its edit list applied, as (left, right) pairs.
fn played(bytes: &[u8], file: &File, track: &mp4::AudioTrack) -> Vec<(i16, i16)> {
    let mut pcm: Vec<(i16, i16)> = Vec::new();
    for s in &track.samples {
        for f in file.sample_data(bytes, s).chunks(4) {
            pcm.push((
                i16::from_le_bytes([f[0], f[1]]),
                i16::from_le_bytes([f[2], f[3]]),
            ));
        }
    }
    let skip = track.skip as usize;
    let mut out = vec![(0, 0); track.delay_ms as usize * 48];
    out.extend(pcm.into_iter().skip(skip));
    out
}

#[test]
fn a_cut_on_keyframes_copies_every_byte() {
    let (bytes, file) = clip((64, 48), 300);
    // 2 s to 7 s: both on keyframes.
    let edits = edit_of(&file, &[(0, 60, 210)]);
    let (done, out, plan) = run(&bytes, &file, &edits);
    assert_eq!(plan.mode, Mode::Passthrough);
    assert_eq!(plan.steps, vec![Step::Copy { from: 60, to: 210 }]);
    assert_eq!((done.frames, done.encoded, done.keyframes), (150, 0, 5));
    assert_eq!(&done.sample_entry, b"avc1");
    let back = mp4::read(&out).unwrap();
    assert_eq!(
        back.track.config, file.track.config,
        "the same parameter sets"
    );
    for (o, s) in back.samples.iter().zip(&file.samples[60..210]) {
        assert_eq!(back.sample_data(&out, o), file.sample_data(&bytes, s));
        assert_eq!((o.duration, o.sync), (s.duration, s.sync));
    }
    assert_eq!(back.duration_ms, 5000);
    // Audio: every packet copied, and the first sample heard is the one at 2 s.
    for (n, (track, source)) in back.audio.iter().zip(&file.audio).enumerate() {
        let copy = plan.audio[n].copy.expect("copied");
        for (o, s) in track
            .samples
            .iter()
            .zip(&source.samples[copy.from..copy.to])
        {
            assert_eq!(back.sample_data(&out, o), file.sample_data(&bytes, s));
        }
        let pcm = played(&out, &back, track);
        assert_eq!(read_audio(pcm[0].0, pcm[0].1), Some((n, 96_000)));
        assert_eq!(read_audio(pcm[48_000].0, pcm[48_000].1), Some((n, 144_000)));
    }
    assert_eq!(back.audio[0].name, "Game");
    assert!(back.audio[0].enabled && !back.audio[1].enabled);
    assert!(done.thumbnail.is_some());
    // Every frame is the one it should be.
    let shown = frames_of(&out, (0, 0), (64, 48));
    assert_eq!(shown, (60..210).map(Some).collect::<Vec<_>>());
}

#[test]
fn a_cut_between_keyframes_re_encodes_only_to_the_next_one() {
    let (bytes, file) = clip((64, 48), 300);
    // 2.5 s (between keyframes at 2 s and 3 s) to 6.67 s (also between).
    let edits = edit_of(&file, &[(0, 75, 200)]);
    let (done, out, plan) = run(&bytes, &file, &edits);
    assert_eq!(plan.mode, Mode::Smart);
    assert_eq!(
        plan.steps,
        vec![
            Step::Encode {
                decode_from: 60,
                from: 75,
                to: 90
            },
            Step::Copy { from: 90, to: 200 }
        ]
    );
    assert_eq!((done.frames, done.encoded), (125, 15));
    // The software encoder's parameter sets match the clip's: the clip's sample
    // entry stays, and every copied sample keeps its bytes.
    assert_eq!(&done.sample_entry, b"avc1");
    let back = mp4::read(&out).unwrap();
    assert!(
        back.samples[0].sync,
        "the re-encoded edge starts on a keyframe"
    );
    for (o, s) in back.samples[15..].iter().zip(&file.samples[90..200]) {
        assert_eq!(back.sample_data(&out, o), file.sample_data(&bytes, s));
    }
    let shown = frames_of(&out, (0, 0), (64, 48));
    assert_eq!(
        shown,
        (75..200).map(Some).collect::<Vec<_>>(),
        "to the frame"
    );
    for (n, track) in back.audio.iter().enumerate() {
        let pcm = played(&out, &back, track);
        assert_eq!(read_audio(pcm[0].0, pcm[0].1), Some((n, 120_000)), "2.5 s");
    }
}

/// a clip in full range keeps it. The frames re-encoded before
/// the first copied keyframe are coded as the clip is, so their parameter sets
/// match its own (the sample entry stays), and the file declares the clip's color.
#[test]
fn a_cut_keeps_the_clip_s_color() {
    let color = Color {
        space: ColorSpace::Srgb,
        range: ColorRange::Full,
    };
    let (bytes, file) = colored_clip((64, 48), 120, 1, color);
    assert_eq!(Color::from_codes(file.track.color), color);
    let edits = edit_of(&file, &[(0, 15, 100)]);
    let (done, out, plan) = run(&bytes, &file, &edits);
    assert_eq!(plan.mode, Mode::Smart);
    assert_eq!(&done.sample_entry, b"avc1", "the same parameter sets");
    let back = mp4::read(&out).unwrap();
    assert_eq!(Color::from_codes(back.track.color), color);
    let shown = frames_of(&out, (0, 0), (64, 48));
    assert_eq!(shown, (15..100).map(Some).collect::<Vec<_>>());
}

#[test]
fn a_crop_re_encodes_everything_and_shows_the_right_part() {
    let size = (256, 144);
    let (bytes, file) = clip(size, 120);
    let mut edits = edit_of(&file, &[(0, 45, 100)]);
    let key = CropKey::framed(Aspect::Tall, size, 1.0, (0.3, 0.5));
    edits.set_crop(Some(key));
    let (done, out, plan) = run(&bytes, &file, &edits);
    assert_eq!(plan.mode, Mode::Full);
    let (x, y, w, h) = plan.crop.unwrap();
    assert_eq!((w, h), (82, 144));
    assert_eq!(plan.size, (w, h));
    assert_eq!((done.frames, done.encoded), (55, 55));
    let back = mp4::read(&out).unwrap();
    assert_eq!((back.track.width, back.track.height), (w, h));
    assert_eq!(&back.track.sample_entry, b"avc1");
    let shown = frames_of(&out, (x, y), size);
    assert_eq!(shown, (45..100).map(Some).collect::<Vec<_>>());
    // A tall picture: taller than wide, at 9:16 within a pixel's rounding.
    assert!((f64::from(w) / f64::from(h) - 9.0 / 16.0).abs() < 0.01);
}

#[test]
fn a_stretched_picture_fills_16_9_without_its_bars() {
    let size = (256, 144);
    let (bytes, file) = clip(size, 60);
    let mut edits = edit_of(&file, &[(0, 20, 50)]);
    edits.set_stretch(Stretch::over((0.125, 0.0), size, Fill::WIDE));
    let (done, out, plan) = run(&bytes, &file, &edits);
    assert_eq!(plan.mode, Mode::Full);
    assert_eq!((plan.crop, plan.size), (Some((32, 0, 192, 144)), size));
    let back = mp4::read(&out).unwrap();
    assert_eq!((back.track.width, back.track.height), size);
    // Squeezed back, each frame is the middle of its own, from edge to edge.
    let mut decoder =
        SoftwareDecoder::new(size.0, size.1).with_color(Color::from_codes(back.track.color));
    for (i, s) in back.samples.iter().enumerate() {
        let sample = split_sample(back.sample_data(&out, s));
        let picture = decoder.decode(sample).expect("decodes").expect("a picture");
        let middle = picture.resized(192, 144);
        assert_eq!(read_pattern(&middle, (32, 0), size), Some(20 + i as u32));
    }
    let thumbnail = done.thumbnail.expect("a picture");
    let shape = f64::from(thumbnail.width) / f64::from(thumbnail.height);
    assert!((shape - 16.0 / 9.0).abs() < 0.02, "{shape}");
}

#[test]
fn gaps_are_black_and_silent_and_joins_are_exact() {
    let (bytes, file) = clip((64, 48), 300);
    // 1 s to 2 s, then a 10-frame gap, then 4 s to 5 s.
    let edits = edit_of(&file, &[(0, 30, 60), (10, 120, 150)]);
    let (done, out, plan) = run(&bytes, &file, &edits);
    assert_eq!(plan.mode, Mode::Smart, "black frames are encoded");
    assert_eq!(
        plan.steps,
        vec![
            Step::Copy { from: 30, to: 60 },
            Step::Black { frames: 10 },
            Step::Copy { from: 120, to: 150 }
        ]
    );
    assert_eq!((done.frames, done.encoded), (70, 10));
    let shown = frames_of(&out, (0, 0), (64, 48));
    let mut want: Vec<Option<u32>> = (30..60).map(Some).collect();
    want.extend([None; 10]);
    want.extend((120..150).map(Some));
    assert_eq!(shown, want);
    // Sound: re-encoded (there is more than one part), sample-exact away from the
    // two-millisecond fades at each join.
    assert!(plan.audio.iter().all(|a| a.copy.is_none()));
    assert!(matches!(plan.audio[0].parts[1], Part::Silence { .. }));
    let back = mp4::read(&out).unwrap();
    assert_eq!(back.audio[0].skip, 1024, "one packet of lead-in, skipped");
    for (n, track) in back.audio.iter().enumerate() {
        let pcm = played(&out, &back, track);
        let check = |i: usize, want: Option<u64>| {
            let got = read_audio(pcm[i].0, pcm[i].1).map(|(t, f)| {
                assert_eq!(t, n);
                f
            });
            match want {
                Some(f) => assert_eq!(got, Some(f), "sample {i}"),
                None => assert_eq!(pcm[i], (0, 0), "sample {i} is silent"),
            }
        };
        check(200, Some(48_000 + 200));
        check(47_000, Some(48_000 + 47_000));
        check(48_000 + 8_000, None); // in the gap: 1 s to 1.33 s
        check(64_000 + 200, Some(192_000 + 200)); // 4 s on
        check(64_000 + 47_000, Some(192_000 + 47_000));
    }
}

#[test]
fn tracks_can_be_dropped_and_turned_down() {
    let (bytes, file) = clip((64, 48), 120);
    let mut edits = edit_of(&file, &[(0, 30, 90)]);
    edits.set_track(
        0,
        TrackEdit {
            on: true,
            volume: 0.5,
        },
    );
    edits.set_track(
        1,
        TrackEdit {
            on: false,
            volume: 1.0,
        },
    );
    let (_, out, plan) = run(&bytes, &file, &edits);
    assert_eq!(plan.audio.len(), 1);
    assert!(plan.audio[0].copy.is_none(), "a volume change re-encodes");
    let back = mp4::read(&out).unwrap();
    assert_eq!(back.audio.len(), 1);
    assert!(back.audio[0].enabled);
    let pcm = played(&out, &back, &back.audio[0]);
    // Half volume: frame 48,000 + 10,000's left value, halved.
    let (l, _) = pcm[10_000];
    assert_eq!(
        l,
        (((58_000 % 32_000) as f32 / 32767.0 * 0.5 * 32767.0).round()) as i16
    );
}

/// a clip's derived mix (track 0 here, of tracks 1 and 2) is made again
/// from its sources as edited. Left as recorded, it is copied like any track; a
/// share leaves it out, as its sources are already in the share's one track.
#[test]
fn a_derived_mix_is_made_again_from_its_sources_as_edited() {
    use glint_editor::plan::remix;
    use glint_editor::{Render, render};
    let (bytes, file) = clip_with((64, 48), 120, 3);
    let mixes = [(0usize, vec![1usize, 2])];
    let mut edits = edit_of(&file, &[(0, 30, 90)]);
    let mut p = plan(&file, &file.audio, &edits).expect("plan");
    remix(&mut p, &mixes, &edits);
    assert!(p.audio[0].also.is_empty() && p.audio[0].copy.is_some());

    // Track 1 turned down, track 2 off: the mix is track 1 at half, alone.
    edits.set_track(
        1,
        TrackEdit {
            on: true,
            volume: 0.5,
        },
    );
    edits.set_track(
        2,
        TrackEdit {
            on: false,
            volume: 1.0,
        },
    );
    let mut p = plan(&file, &file.audio, &edits).expect("plan");
    remix(&mut p, &mixes, &edits);
    // The mix in its place, silent itself, with track 1 at half in it; track 1 too.
    assert_eq!(
        (p.audio[0].track, p.audio[0].volume, p.audio[0].also.clone()),
        (0, 0.0, vec![(1, 0.5)])
    );
    assert_eq!(
        (p.audio.len(), p.audio[1].track, p.audio[1].volume),
        (2, 1, 0.5)
    );
    let mut backend = SoftBackend::new(file.clone(), Cursor::new(&bytes));
    let (_, out) = export(
        &p,
        Source {
            video: &file,
            video_data: Cursor::new(&bytes),
            audio: &file.audio,
            audio_data: Cursor::new(&bytes),
        },
        &mut backend,
        Vec::new(),
        &mut |_| true,
    )
    .expect("export");
    let back = mp4::read(&out).unwrap();
    assert_eq!(back.audio.len(), 2);
    let (mix, own) = (
        played(&out, &back, &back.audio[0]),
        played(&out, &back, &back.audio[1]),
    );
    // Frame 48,000 + 10,000 of track 1, halved, in both: the mix is track 1 alone.
    let half = (((58_000 % 32_000) as f32 / 32767.0 * 0.5 * 32767.0).round()) as i16;
    assert_eq!((mix[10_000].0, own[10_000].0), (half, half));

    // Every source off: no mix.
    edits.set_track(
        1,
        TrackEdit {
            on: false,
            volume: 1.0,
        },
    );
    let mut p = plan(&file, &file.audio, &edits).expect("plan");
    remix(&mut p, &mixes, &edits);
    assert!(p.audio.is_empty());

    // A share: the sources, once each.
    let edits = edit_of(&file, &[(0, 30, 90)]);
    let r = Render {
        codec: glint_core::media::Codec::H264,
        bitrate: 500_000,
        size: (64, 48),
        every: 1,
    };
    let p = render(&file, &file.audio, &edits, &mixes, &r).expect("plan");
    assert_eq!(
        (p.audio.len(), p.audio[0].track, p.audio[0].also.clone()),
        (1, 1, vec![(2, 1.0)])
    );
}

#[test]
fn a_render_scales_keeps_every_other_frame_and_mixes_every_track_into_one() {
    use glint_editor::{Render, render};
    let (bytes, file) = clip((128, 96), 120);
    let mut edits = edit_of(&file, &[(0, 30, 90)]);
    edits.set_track(
        0,
        TrackEdit {
            on: true,
            volume: 0.5,
        },
    );
    edits.set_track(
        1,
        TrackEdit {
            on: true,
            volume: 0.25,
        },
    );
    let r = Render {
        codec: glint_core::media::Codec::H264,
        bitrate: 500_000,
        size: (64, 48),
        every: 2,
    };
    let plan = render(&file, &file.audio, &edits, &[], &r).expect("plan");
    assert_eq!(plan.mode, Mode::Full);
    assert_eq!((plan.frames, plan.settings.fps), (30, 15));
    assert_eq!(plan.audio.len(), 1, "one track");
    assert_eq!(plan.audio[0].also, vec![(1, 0.25)]);
    let mut backend = SoftBackend::new(file.clone(), Cursor::new(&bytes));
    let (done, out) = export(
        &plan,
        Source {
            video: &file,
            video_data: Cursor::new(&bytes),
            audio: &file.audio,
            audio_data: Cursor::new(&bytes),
        },
        &mut backend,
        Vec::new(),
        &mut |_| true,
    )
    .expect("export");
    assert_eq!((done.frames, done.encoded), (30, 30));
    let back = mp4::read(&out).unwrap();
    assert_eq!((back.track.width, back.track.height), (64, 48));
    // Each kept frame stands for two: the piece keeps its length.
    let ticks: u64 = back.samples.iter().map(|s| u64::from(s.duration)).sum();
    let source: u64 = file.samples[30..90]
        .iter()
        .map(|s| u64::from(s.duration))
        .sum();
    assert_eq!(ticks, source);
    // Frames 30, 32, 34, ...: read at the clip's size.
    let mut decoder = SoftwareDecoder::new(64, 48);
    for (j, s) in back.samples.iter().enumerate() {
        let small = decoder
            .decode(split_sample(back.sample_data(&out, s)))
            .unwrap()
            .unwrap();
        let shown = read_pattern(&small.resized(128, 96), (0, 0), (128, 96));
        assert_eq!(shown, Some(30 + 2 * j as u32), "frame {j}");
    }
    // One track, both mixed: half of track 1's value and a quarter of track 2's.
    assert_eq!(back.audio.len(), 1);
    let pcm = played(&out, &back, &back.audio[0]);
    let (l, r) = pcm[10_000];
    let first = (f64::from(at(30) as u32) * 48_000.0 / 1e6) as u64 + 10_000;
    let (l0, r0) = glint_editor::soft::audio_value(0, first);
    let (l1, r1) = glint_editor::soft::audio_value(1, first);
    let mixed = |a: i16, b: i16| {
        ((f32::from(a) / 32767.0 * 0.5 + f32::from(b) / 32767.0 * 0.25) * 32767.0).round() as i16
    };
    assert!(
        (i32::from(l) - i32::from(mixed(l0, l1))).abs() <= 1,
        "{l} {l0} {l1}"
    );
    assert!(
        (i32::from(r) - i32::from(mixed(r0, r1))).abs() <= 1,
        "{r} {r0} {r1}"
    );
}

#[test]
fn an_export_can_be_stopped() {
    let (bytes, file) = clip((64, 48), 120);
    let edits = edit_of(&file, &[(0, 0, 120)]);
    let plan = plan(&file, &file.audio, &edits).unwrap();
    let mut backend = SoftBackend::new(file.clone(), Cursor::new(&bytes));
    let mut heard = Vec::new();
    let result = export(
        &plan,
        Source {
            video: &file,
            video_data: Cursor::new(&bytes),
            audio: &file.audio,
            audio_data: Cursor::new(&bytes),
        },
        &mut backend,
        Vec::new(),
        &mut |share| {
            heard.push(share);
            share < 0.5
        },
    );
    assert_eq!(result.err(), Some(ExportError::Cancelled));
    assert!(
        heard.windows(2).all(|w| w[0] <= w[1]),
        "progress only grows"
    );
}

/// The software backend, counting the pictures it hands on, its encoder's packets
/// wrapped as AV1's where asked (there is no AV1 encoder that runs anywhere).
struct Counted<'a>(SoftBackend<Cursor<&'a [u8]>>, usize, Codec);

/// The software encoder, or one whose packets are AV1 temporal units around its own.
struct Wrapped(glint_encode::software::SoftwareH264, Codec);

/// A hardware encoder's sequence header, 2560x1440, as an OBU with its size.
const SEQUENCE_HEADER: [u8; 26] = [
    0x0a, 0x18, 0x04, 0, 0, 0, 0x04, 0, 0, 0, 0xf3, 0, 0, 0x0e, 0x5d, 0x4f, 0xfd, 0x9f, 0xe8, 0x01,
    0x3e, 0x88, 0x08, 0x08, 0x08, 0x20,
];

impl Wrapped {
    fn wrap(&self, mut packet: Packet) -> Packet {
        if self.1 == Codec::Av1 {
            // A temporal delimiter, a keyframe's sequence header, then the frame.
            let mut unit = vec![0x12, 0];
            if packet.keyframe {
                unit.extend(SEQUENCE_HEADER);
            }
            let frame = glint_mux::av1::Obu {
                kind: 6,
                header: &[6 << 3],
                payload: &packet.data,
            };
            glint_mux::av1::write_obu(&mut unit, &frame);
            packet.data = unit.into();
        }
        packet
    }
}

impl glint_encode::Encoder for Wrapped {
    type Image = glint_core::media::Bgra;

    fn stream(&self) -> glint_core::media::StreamInfo {
        self.0.stream()
    }
    fn backend(&self) -> String {
        self.0.backend()
    }
    fn settings(&self) -> glint_encode::Settings {
        self.0.settings()
    }
    fn encode(
        &mut self,
        image: &Self::Image,
        time: glint_core::clock::Timestamp,
        keyframe: bool,
    ) -> Result<(), glint_encode::EncodeError> {
        self.0.encode(image, time, keyframe)
    }
    fn receive(&mut self) -> Result<Option<Packet>, glint_encode::EncodeError> {
        Ok(self.0.receive()?.map(|p| self.wrap(p)))
    }
    fn flush(&mut self) -> Result<Vec<Packet>, glint_encode::EncodeError> {
        let rest = self.0.flush()?;
        Ok(rest.into_iter().map(|p| self.wrap(p)).collect())
    }
}

impl glint_editor::Backend for Counted<'_> {
    type Image = glint_core::media::Bgra;
    type Encoder = Wrapped;
    type Mixer = glint_editor::soft::SoftMixer;

    fn pictures(
        &mut self,
        from: usize,
        to: usize,
        crop: Option<(u32, u32, u32, u32)>,
        size: (u32, u32),
        each: &mut glint_editor::export::Each<'_, Self::Image>,
    ) -> Result<(), ExportError> {
        let count = &mut self.1;
        self.0.pictures(from, to, crop, size, &mut |i, p| {
            *count += 1;
            each(i, p)
        })
    }
    fn black(&mut self, size: (u32, u32)) -> Result<Self::Image, ExportError> {
        self.0.black(size)
    }
    fn encoder(
        &mut self,
        mut settings: glint_encode::Settings,
    ) -> Result<Self::Encoder, ExportError> {
        assert_eq!(settings.codec, self.2, "the codec the export is in");
        settings.codec = Codec::H264;
        Ok(Wrapped(self.0.encoder(settings)?, self.2))
    }
    fn mixer(&mut self, size: (u32, u32)) -> Result<Self::Mixer, ExportError> {
        self.0.mixer(size)
    }
    fn thumbnail(
        &mut self,
        from: usize,
        at: usize,
        crop: Option<(u32, u32, u32, u32)>,
    ) -> Result<Option<glint_core::media::Bgra>, ExportError> {
        self.0.thumbnail(from, at, crop)
    }
    fn audio_decoder(
        &mut self,
        track: &mp4::AudioTrack,
    ) -> Result<Box<dyn glint_editor::export::AudioDecode>, ExportError> {
        self.0.audio_decoder(track)
    }
    fn audio_encoder(&mut self) -> Result<Box<dyn glint_encode::audio::AudioEncoder>, ExportError> {
        self.0.audio_encoder()
    }
}

/// Exports `edits` until `go` refuses a share: the pictures decoded for it, and every
/// share it was told.
fn stopped(
    (bytes, file): &(Vec<u8>, File),
    edits: &EditList,
    mut go: impl FnMut(f32) -> bool,
) -> (usize, Vec<f32>) {
    let plan = plan(file, &file.audio, edits).expect("plans");
    let soft = SoftBackend::new(file.clone(), Cursor::new(&bytes[..]));
    let mut backend = Counted(soft, 0, Codec::H264);
    let mut heard = Vec::new();
    let result = export(
        &plan,
        Source {
            video: file,
            video_data: Cursor::new(bytes),
            audio: &file.audio,
            audio_data: Cursor::new(bytes),
        },
        &mut backend,
        Vec::new(),
        &mut |share| {
            heard.push(share);
            go(share)
        },
    );
    assert_eq!(result.err(), Some(ExportError::Cancelled));
    assert!(heard.windows(2).all(|w| w[0] <= w[1]), "only grows");
    (backend.1, heard)
}

/// A slowed or sped up piece is encoded whole. How far it is shows while it is, and it
/// can be stopped then, as any export can.
#[test]
fn an_export_with_a_piece_at_another_speed_is_told_of_and_stops() {
    let clip = clip((64, 48), 240);
    // All of it at half speed: nothing to copy, so it is written as it is made.
    let mut slow = edit_of(&clip.1, &[(0, 0, 240)]);
    assert!(slow.set_speed(0, 50));
    let made = plan(&clip.1, &clip.1.audio, &slow).unwrap();
    assert_eq!(made.mode, Mode::Full);
    let (decoded, _) = stopped(&clip, &slow, |share| share < 0.1);
    assert!((10..40).contains(&decoded), "{decoded} pictures of 240");
    // Six seconds at half speed, the rest as recorded.
    let mut both = edit_of(&clip.1, &[(0, 0, 180), (0, 180, 240)]);
    assert!(both.set_speed(0, 50));
    let made = plan(&clip.1, &clip.1.audio, &both).unwrap();
    assert_eq!(made.mode, Mode::Smart);
    let (decoded, heard) = stopped(&clip, &both, |share| share < 0.1);
    assert!((10..60).contains(&decoded), "{decoded} pictures of 180");
    assert!(heard.len() > 10, "{heard:?}");
    // Its sound comes first, and stops as well.
    let (decoded, heard) = stopped(&clip, &both, |_| false);
    assert_eq!((decoded, heard), (0, vec![0.0]));
}

/// An AV1 export is encoded whole, in one stream: copied and re-encoded AV1 cannot
/// share a sample entry. So an AV1 clip can be cut anywhere, and any clip rendered
/// in AV1. Its keyframes keep their sequence headers and its samples no delimiters.
#[test]
fn an_av1_clip_is_cut_anywhere_by_encoding_it_whole() {
    use glint_mux::av1::{obu_type, split};
    let (bytes, mut file) = clip((64, 48), 120);
    file.track.codec = Codec::Av1;
    // Cut on keyframes, nothing needs encoding.
    let copied = plan(&file, &file.audio, &edit_of(&file, &[(0, 60, 120)])).unwrap();
    assert_eq!(copied.mode, Mode::Passthrough);
    // Cut between them, everything is.
    let made = plan(&file, &file.audio, &edit_of(&file, &[(0, 7, 90)])).unwrap();
    assert_eq!((made.mode, made.encoded), (Mode::Full, 83));
    assert!(made.steps.iter().all(|s| matches!(s, Step::Encode { .. })));
    let soft = SoftBackend::new(file.clone(), Cursor::new(&bytes[..]));
    let mut backend = Counted(soft, 0, Codec::Av1);
    let (done, out) = export(
        &made,
        Source {
            video: &file,
            video_data: Cursor::new(&bytes),
            audio: &file.audio,
            audio_data: Cursor::new(&bytes),
        },
        &mut backend,
        Vec::new(),
        &mut |_| true,
    )
    .expect("exports");
    assert_eq!((done.frames, done.sample_entry), (83, *b"av01"));
    let read = mp4::index(&mut Cursor::new(&out)).expect("reads back");
    assert_eq!(read.track.codec, Codec::Av1);
    assert_eq!(read.track.config[4..], SEQUENCE_HEADER);
    assert_eq!(read.samples.len(), 83);
    for s in &read.samples {
        let at = s.offset as usize;
        let units = split(&out[at..at + s.size as usize]).expect("a sample");
        let kinds: Vec<u8> = units.iter().map(|u| u.kind).collect();
        let wanted: &[u8] = if s.sync {
            &[obu_type::SEQUENCE_HEADER, 6]
        } else {
            &[6]
        };
        assert_eq!(kinds, wanted);
    }
}

/// Where a track was started anew while recording, a packet lasts shorter or longer
/// than the sound in it, so that what follows is in time. Mixed anew the sound keeps to
/// that: it is cut short, or as much silence follows it.
#[test]
fn sound_mixed_anew_keeps_the_times_of_its_packets() {
    let (bytes, mut file) = clip_with((64, 48), 90, 1);
    let mut time = 0;
    for (i, s) in file.audio[0].samples.iter_mut().enumerate() {
        s.time = time;
        s.duration = match i {
            0 => 300,
            3 => 1500,
            // A damaged file's: a day of silence is not made.
            90 => u32::MAX,
            _ => 1024,
        };
        time += u64::from(s.duration);
    }
    (file.audio[0].skip, file.audio[0].delay_ms) = (0, 0);
    let mut edits = edit_of(&file, &[(0, 0, 60)]);
    // Turned down, so not copied.
    let half = TrackEdit {
        on: true,
        volume: 0.5,
    };
    assert!(edits.set_track(0, half));
    let (_, out, _) = run(&bytes, &file, &edits);
    let back = mp4::read(&out).unwrap();
    let pcm = played(&out, &back, &back.audio[0]);
    let source = played(&bytes, &file, &file.audio[0]);
    // Each place in the export, and in the sound of the packets end to end.
    for (at, from) in [
        (100, 100),
        (300, 1024),
        (2_347, 3_071),
        (3_000, 3_724),
        (3_848, 4_096),
        (50_000, 50_248),
    ] {
        let (got, want) = (pcm[at].0, source[from].0);
        assert!(
            (got - want / 2).abs() <= 1,
            "at {at}: {got}, not half of {want}"
        );
    }
    assert!(pcm[3_400..3_800].iter().all(|s| s.0 == 0), "silence");
}

#[test]
fn nothing_kept_is_refused() {
    let (_, file) = clip((64, 48), 60);
    let edits = edit_of(&file, &[(0, 10, 10)]);
    assert!(plan(&file, &file.audio, &edits).is_err());
}

/// A clip recorded while the PC was busy: every tenth frame time was missed, so the
/// frame before it shows for two.
fn uneven(frames: u32) -> (Vec<u8>, File) {
    let (bytes, mut file) = clip_with((64, 48), frames, 0);
    let mut time = 0;
    for (i, s) in file.samples.iter_mut().enumerate() {
        s.time = time;
        s.duration *= 1 + u32::from(i % 10 == 9);
        time += u64::from(s.duration);
    }
    (bytes, file)
}

/// A piece at another speed shows the picture of each moment, by the clock and not by
/// counting frames: its sound is timed by the clock, and frames missed while recording
/// would leave its pictures ahead of it.
#[test]
fn a_piece_at_another_speed_keeps_its_time_over_missed_frames() {
    let (bytes, file) = uneven(200);
    let end = |s: &mp4::SampleInfo| s.time + u64::from(s.duration);
    let us = |ticks: u64| ticks * 1_000_000 / u64::from(file.track.timescale);
    for speed in [200, 50, 130] {
        let mut edits = EditList::new("clip.mp4", 0, 0);
        edits.pieces = vec![Piece {
            from_us: us(file.samples[30].time),
            to_us: us(end(&file.samples[file.samples.len() - 1])),
            speed_pct: speed,
            ..Default::default()
        }];
        let (done, out, plan) = run(&bytes, &file, &edits);
        let shown = frames_of(&out, (0, 0), (64, 48));
        assert_eq!(shown.len() as u64, done.frames);
        for (k, i) in shown.into_iter().enumerate() {
            let s = &file.samples[i.expect("a picture") as usize];
            // The middle of frame `k`, in the clip.
            let ticks = (2 * k as u64 + 1) * u64::from(plan.frame_ticks) * u64::from(speed);
            let moment = file.samples[30].time + ticks / 200;
            // The last frame may be half outside the piece: its last picture holds.
            let moment = moment.min(end(&file.samples[199]) - 1);
            assert!(
                s.time <= moment && moment < end(s),
                "frame {k} at {speed} %: {moment} is outside {} to {}",
                s.time,
                end(s)
            );
        }
    }
}

/// A title starts and ends where it was put on the timeline, over missed frames too:
/// the frames it covers are counted by their times.
#[test]
fn a_title_keeps_its_time_over_missed_frames() {
    use glint_core::edits::Title;
    let (_, file) = uneven(200);
    let us = |ticks: u64| ticks * 1_000_000 / u64::from(file.track.timescale);
    let end = file.samples.last().map(|s| s.time + u64::from(s.duration));
    let mut edits = EditList::new("clip.mp4", 0, 0);
    edits.pieces = vec![Piece {
        to_us: us(end.unwrap()),
        ..Default::default()
    }];
    // From where frame 150 shows to where frame 180 does.
    edits.titles.push(Title {
        words: "GG".into(),
        from_us: us(file.samples[150].time),
        to_us: us(file.samples[180].time),
        ..Default::default()
    });
    let plan = plan(&file, &file.audio, &edits).unwrap();
    let title = &plan.titles[0];
    assert_eq!((title.from, title.shown.len()), (150, 30));
    assert_eq!(title.at(165), 1.0);
}

/// A dissolve, a dip and a fade over missed frames last as long as those frames do: the
/// picture after each still comes with its sound, and a title where it was put.
#[test]
fn transitions_keep_their_time_over_missed_frames() {
    use glint_core::edits::Title;
    let (bytes, mut file) = uneven(200);
    // One that shows for a second: the PC was too busy for more. It is in a dissolve.
    file.samples[86].duration *= 30;
    let mut time = 0;
    for s in &mut file.samples {
        s.time = time;
        time += u64::from(s.duration);
    }
    let us = |ticks: u64| ticks * 1_000_000 / u64::from(file.track.timescale);
    let mut edits = EditList::new("clip.mp4", 0, 0);
    edits.pieces = [(30, 90), (120, 160), (165, 199)]
        .map(|(from, to): (usize, usize)| Piece {
            from_us: us(file.samples[from].time),
            to_us: us(file.samples[to].time),
            ..Default::default()
        })
        .to_vec();
    let lasting = |blend| Transition { blend, us: 400_000 };
    edits.set_into(0, lasting(Blend::Dip));
    edits.set_into(1, lasting(Blend::Dissolve));
    edits.set_into(2, lasting(Blend::Dip));
    edits.set_out(2, lasting(Blend::Dip));
    // From where sample 180 shows, in the last piece, to where 190 does.
    let place = |n: usize| {
        let before: u64 = edits.pieces[..2].iter().map(Piece::len).sum();
        before + us(file.samples[n].time - file.samples[165].time)
    };
    let title = Title {
        words: "GG".into(),
        from_us: place(180),
        to_us: place(190),
        ..Default::default()
    };
    edits.titles.push(title);
    let (done, out, plan) = run(&bytes, &file, &edits);
    // Every frame shows from where its sample does in the piece, by the clock.
    let back = mp4::read(&out).unwrap();
    let kept = (30..90).chain(120..160).chain(165..199);
    assert_eq!(done.frames, kept.clone().count() as u64);
    let mut time = 0;
    for (s, i) in back.samples.iter().zip(kept) {
        assert_eq!(
            (s.time, s.duration),
            (time, file.samples[i].duration),
            "{i}"
        );
        time += u64::from(s.duration);
    }
    assert!(us(time).abs_diff(plan.duration_us) <= 2, "{}", us(time));
    assert_eq!((plan.titles[0].from, plan.titles[0].shown.len()), (115, 10));

    // At half the frame rate too.
    let half = glint_editor::plan::Render {
        codec: plan.settings.codec,
        bitrate: 1_000_000,
        size: (64, 48),
        every: 2,
    };
    let half = glint_editor::plan::render(&file, &file.audio, &edits, &[], &half).unwrap();
    let mut backend = SoftBackend::new(file.clone(), Cursor::new(&bytes));
    let source = Source {
        video: &file,
        video_data: Cursor::new(&bytes),
        audio: &file.audio,
        audio_data: Cursor::new(&bytes),
    };
    let (_, out) = export(&half, source, &mut backend, Vec::new(), &mut |_| true).unwrap();
    let back = mp4::read(&out).unwrap();
    let last = back.samples.last().unwrap();
    assert_eq!(last.time + u64::from(last.duration), time);
}

#[test]
fn a_late_picture_file_starts_with_black() {
    // The webcam file case: pictures that start 1 s into the clip.
    let (bytes, file) = clip((64, 48), 120);
    let mut late = file.clone();
    late.track.skip = 0;
    late.track.delay_ms = 1000;
    let edits = edit_of(&file, &[(0, 15, 60)]);
    let plan = plan(&late, &file.audio, &edits).unwrap();
    // From 0.5 s: half a second of black, then the file's first frame.
    assert_eq!(plan.steps[0], Step::Black { frames: 15 });
    assert_eq!(plan.steps[1], Step::Copy { from: 0, to: 30 });
    let _ = (bytes, Edit::None);
}

/// The software backend, but its encoder writes a different level in the SPS, as
/// a hardware encoder might: parameter sets then differ from the clip's. Where told
/// to, it also leaves out every tenth picture, as one holding a low bitrate might. Its
/// first encoders, so many, may write the clip's own.
struct Tweaked<'a>(SoftBackend<Cursor<&'a [u8]>>, bool, usize);

/// The encoder, the pictures it was given, where it leaves some out, and whether it writes
/// the clip's own level.
struct TweakedEncoder(glint_encode::software::SoftwareH264, Option<u64>, bool);

impl TweakedEncoder {
    fn tweak(&self, mut p: glint_core::media::Packet) -> glint_core::media::Packet {
        if self.2 {
            return p;
        }
        let units = glint_mux::nal::split_annex_b(&p.data);
        let changed: Vec<Vec<u8>> = units
            .iter()
            .map(|u| {
                let mut u = u.to_vec();
                if u[0] & 0x1f == 7 {
                    u[3] = 41; // level 4.1
                }
                u
            })
            .collect();
        p.data = std::sync::Arc::from(glint_mux::nal::join_annex_b(
            changed.iter().map(Vec::as_slice),
        ));
        p
    }
}

impl glint_encode::Encoder for TweakedEncoder {
    type Image = glint_core::media::Bgra;
    fn stream(&self) -> glint_core::media::StreamInfo {
        self.0.stream()
    }
    fn backend(&self) -> String {
        self.0.backend()
    }
    fn settings(&self) -> glint_encode::Settings {
        self.0.settings()
    }
    fn encode(
        &mut self,
        image: &glint_core::media::Bgra,
        time: glint_core::clock::Timestamp,
        keyframe: bool,
    ) -> Result<(), glint_encode::EncodeError> {
        if let Some(given) = &mut self.1 {
            *given += 1;
            if given.is_multiple_of(10) {
                return Ok(());
            }
        }
        self.0.encode(image, time, keyframe)
    }
    fn receive(&mut self) -> Result<Option<glint_core::media::Packet>, glint_encode::EncodeError> {
        Ok(self.0.receive()?.map(|p| self.tweak(p)))
    }
    fn flush(&mut self) -> Result<Vec<glint_core::media::Packet>, glint_encode::EncodeError> {
        let rest = self.0.flush()?;
        Ok(rest.into_iter().map(|p| self.tweak(p)).collect())
    }
}

impl glint_editor::Backend for Tweaked<'_> {
    type Image = glint_core::media::Bgra;
    type Encoder = TweakedEncoder;
    type Mixer = glint_editor::soft::SoftMixer;
    fn mixer(&mut self, size: (u32, u32)) -> Result<Self::Mixer, ExportError> {
        self.0.mixer(size)
    }
    fn pictures(
        &mut self,
        from: usize,
        to: usize,
        crop: Option<(u32, u32, u32, u32)>,
        size: (u32, u32),
        each: &mut glint_editor::export::Each<'_, Self::Image>,
    ) -> Result<(), ExportError> {
        self.0.pictures(from, to, crop, size, each)
    }
    fn black(&mut self, size: (u32, u32)) -> Result<Self::Image, ExportError> {
        self.0.black(size)
    }
    fn encoder(&mut self, settings: glint_encode::Settings) -> Result<TweakedEncoder, ExportError> {
        let plain = self.2 > 0;
        self.2 = self.2.saturating_sub(1);
        Ok(TweakedEncoder(
            self.0.encoder(settings)?,
            self.1.then_some(0),
            plain,
        ))
    }
    fn thumbnail(
        &mut self,
        from: usize,
        at: usize,
        crop: Option<(u32, u32, u32, u32)>,
    ) -> Result<Option<glint_core::media::Bgra>, ExportError> {
        self.0.thumbnail(from, at, crop)
    }
    fn audio_decoder(
        &mut self,
        track: &mp4::AudioTrack,
    ) -> Result<Box<dyn glint_editor::export::AudioDecode>, ExportError> {
        self.0.audio_decoder(track)
    }
    fn audio_encoder(&mut self) -> Result<Box<dyn glint_encode::audio::AudioEncoder>, ExportError> {
        self.0.audio_encoder()
    }
}

#[test]
fn different_parameter_sets_travel_in_band() {
    let (bytes, file) = clip((64, 48), 300);
    let edits = edit_of(&file, &[(0, 75, 200)]);
    let plan = plan(&file, &file.audio, &edits).unwrap();
    let soft = SoftBackend::new(file.clone(), Cursor::new(&bytes[..]));
    let mut backend = Tweaked(soft, false, 0);
    let (done, out) = export(
        &plan,
        Source {
            video: &file,
            video_data: Cursor::new(&bytes),
            audio: &file.audio,
            audio_data: Cursor::new(&bytes),
        },
        &mut backend,
        Vec::new(),
        &mut |_| true,
    )
    .unwrap();
    assert_eq!(&done.sample_entry, b"avc3");
    let back = mp4::read(&out).unwrap();
    assert_eq!(&back.track.sample_entry, b"avc3");
    assert_eq!(
        back.track.config, file.track.config,
        "the clip's sets in the entry"
    );
    let sps_level = |sample: &[u8]| {
        split_sample(sample)
            .into_iter()
            .find(|u| u[0] & 0x1f == 7)
            .map(|u| u[3])
    };
    // The re-encoded keyframe carries its own SPS, each copied one the clip's.
    assert_eq!(
        sps_level(back.sample_data(&out, &back.samples[0])),
        Some(41)
    );
    assert_eq!(
        sps_level(back.sample_data(&out, &back.samples[15])),
        Some(40)
    );
    assert_eq!(sps_level(back.sample_data(&out, &back.samples[16])), None);
    let shown = frames_of(&out, (0, 0), (64, 48));
    assert_eq!(shown, (75..200).map(Some).collect::<Vec<_>>());
}

/// Another encoder takes over in the middle of an export (the graphics card would open
/// no more), with parameter sets of its own: the file begun names others, so it is made
/// once more with them in band, and is what it would have been.
#[test]
fn an_encoder_that_changes_in_the_middle_starts_the_export_anew() {
    let (bytes, file) = clip((64, 48), 300);
    let edits = edit_of(&file, &[(0, 75, 110), (0, 135, 200)]);
    let plan = plan(&file, &file.audio, &edits).unwrap();
    let exported = |plain: usize| {
        let soft = SoftBackend::new(file.clone(), Cursor::new(&bytes[..]));
        let mut begun = 0;
        let open = || {
            begun += 1;
            let source = Source {
                video: &file,
                video_data: Cursor::new(&bytes),
                audio: &file.audio,
                audio_data: Cursor::new(&bytes),
            };
            Ok((source, Vec::new()))
        };
        let mut backend = Tweaked(soft, false, plain);
        let (done, out) = export_to(&plan, open, &mut backend, &mut |_| true).unwrap();
        (begun, done.sample_entry, out)
    };
    let (begun, name, in_band) = exported(0);
    assert_eq!((begun, &name), (1, b"avc3"));
    // The first asked for its sets, the second at the first cut, the third at the next.
    for plain in [1, 2] {
        let (begun, name, out) = exported(plain);
        assert_eq!((begun, &name), (2, b"avc3"), "{plain}");
        assert_eq!(out, in_band);
    }
    let (begun, name, out) = exported(3);
    assert_eq!((begun, &name), (1, b"avc1"));
    let shown = frames_of(&out, (0, 0), (64, 48));
    assert_eq!(
        shown,
        (75..110).chain(135..200).map(Some).collect::<Vec<_>>()
    );
}

/// Some encoders leave a picture out to hold a low bitrate. The one before it shows for
/// longer then, so every other comes when it did, with its sound: in a stretch among
/// copied ones, and in a render.
#[test]
fn pictures_an_encoder_leaves_out_move_no_other() {
    let (bytes, file) = clip((64, 48), 240);
    let smart = edit_of(&file, &[(0, 75, 200)]);
    let mut full = edit_of(&file, &[(0, 0, 240)]);
    assert!(full.set_speed(0, 50));
    for (edits, mode) in [(smart, Mode::Smart), (full, Mode::Full)] {
        let plan = plan(&file, &file.audio, &edits).unwrap();
        assert_eq!(plan.mode, mode);
        // Which picture shows from when, and when the last one ends.
        let shown = |loses: bool| {
            let soft = SoftBackend::new(file.clone(), Cursor::new(&bytes[..]));
            let source = Source {
                video: &file,
                video_data: Cursor::new(&bytes),
                audio: &file.audio,
                audio_data: Cursor::new(&bytes),
            };
            let mut backend = Tweaked(soft, loses, 0);
            let made = export(&plan, source, &mut backend, Vec::new(), &mut |_| true);
            let (done, out) = made.expect("exports");
            let back = mp4::read(&out).unwrap();
            let last = back.samples.last().expect("a picture");
            let end = last.time + u64::from(last.duration);
            let times = back.samples.iter().map(|s| s.time);
            let all: Vec<_> = times.zip(frames_of(&out, (0, 0), (64, 48))).collect();
            assert_eq!(done.frames, all.len() as u64);
            (all, end)
        };
        let ((all, end), (left, ended)) = (shown(false), shown(true));
        assert!(left.len() < all.len(), "{} of {}", left.len(), all.len());
        assert!(left.iter().all(|one| all.contains(one)), "{left:?}");
        assert_eq!(ended, end, "{mode:?}");
    }
}

#[test]
fn peaks_follow_the_edit() {
    use glint_core::config::TrackRole;
    use glint_core::peaks::Peaks;
    let (_, file) = clip((64, 48), 300);
    // A peak per 256 frames: 48,000 / 256 = 187.5 a second; value = bucket index.
    let source = Peaks {
        bucket_frames: 256,
        rate: 48_000,
        tracks: vec![
            (TrackRole::Game, (0..2000).collect()),
            (TrackRole::Mic, (0..2000).map(|v| v * 2).collect()),
        ],
    };
    let mut edits = edit_of(&file, &[(0, 30, 60), (30, 120, 150)]);
    edits.set_track(
        1,
        TrackEdit {
            on: true,
            volume: 0.5,
        },
    );
    let plan = plan(&file, &file.audio, &edits).unwrap();
    let peaks = glint_editor::plan::peaks(&source, &plan);
    assert_eq!(peaks.tracks.len(), 2);
    let game = &peaks.tracks[0].1;
    // 1 s to 2 s: buckets 187 to 374 (188 of them); then a second of silence
    // (187 buckets); then 4 s on: bucket 750.
    assert_eq!(game[0], 187);
    assert_eq!(game[187], 374);
    assert_eq!(game[188], 0, "the gap");
    assert_eq!(game[188 + 186], 0, "the gap");
    assert_eq!(game[188 + 187], 750);
    // Half volume on the mic.
    assert_eq!(peaks.tracks[1].1[0], 187);
    assert_eq!(peaks.tracks[1].0, TrackRole::Mic);
}

/// a faster piece skips pictures and a slower one repeats them, each frame
/// out showing the picture of its moment; the sound plays as long as the picture,
/// as tape (sample-exact here) or with its pitch kept.
#[test]
fn a_piece_at_another_speed_shows_and_sounds_each_moment_in_its_time() {
    let (bytes, file) = clip((64, 48), 300);
    // 2 s to 4 s at twice the speed, as tape; then 5 s to 6 s at half, pitch kept.
    let mut edits = edit_of(&file, &[(0, 60, 120), (0, 150, 180)]);
    assert!(edits.set_speed(0, 200));
    assert!(edits.set_keep_pitch(0, false));
    assert!(edits.set_speed(1, 50));
    let (done, out, plan) = run(&bytes, &file, &edits);
    assert_eq!(plan.mode, Mode::Full, "nothing left to copy");
    assert_eq!(
        plan.steps,
        vec![
            Step::Run {
                run: Run {
                    base: 60,
                    first: 0,
                    speed_pct: 200,
                    last: 299
                },
                frames: 30,
                mix: None
            },
            Step::Run {
                run: Run {
                    base: 150,
                    first: 0,
                    speed_pct: 50,
                    last: 299
                },
                frames: 60,
                mix: None
            }
        ]
    );
    assert_eq!((done.frames, done.encoded), (90, 90));
    assert_eq!(done.duration_ms, 3000);
    assert!(
        matches!(
            plan.audio[0].parts[0],
            Part::Source {
                out_us: 1_000_000,
                keep_pitch: false,
                ..
            }
        ),
        "{:?}",
        plan.audio[0].parts
    );
    assert!(plan.audio.iter().all(|a| a.copy.is_none()));
    let shown = frames_of(&out, (0, 0), (64, 48));
    let mut want: Vec<Option<u32>> = (0..30).map(|k| Some(61 + 2 * k)).collect();
    want.extend((0..60).map(|k| Some(150 + k / 2)));
    assert_eq!(shown, want);
    let back = mp4::read(&out).unwrap();
    for (n, track) in back.audio.iter().enumerate() {
        let pcm = played(&out, &back, track);
        assert!(pcm.len() >= 3 * 48_000, "as long as the picture");
        // Tape at 2x: sample i is the source's 2i from 2 s.
        for i in [100, 10_000, 40_000] {
            assert_eq!(
                read_audio(pcm[i].0, pcm[i].1),
                Some((n, 96_000 + 2 * i as u64)),
                "sample {i}"
            );
        }
        // Half speed, pitch kept: half a second in is about a quarter second into
        // 5 s, within a window's reach.
        let (t, f) = read_audio(pcm[72_000].0, pcm[72_000].1).expect("sound");
        assert_eq!(t, n);
        assert!(f.abs_diff(240_000 + 12_000) < 2_000, "{f}");
    }
}

/// How much of frame `b`'s picture shows in `picture`, a mix of frames `a` and
/// `b` of a synthetic clip (`None` for `b`: black), read at a block whose bit
/// tells them apart.
fn share_of(picture: &glint_core::media::Bgra, a: u32, b: Option<u32>) -> f32 {
    let columns = picture.width.div_ceil(BLOCK);
    let (on, off) = (235.0f32, 20.0f32);
    for by in 0..picture.height / BLOCK {
        for bx in 0..columns.min(picture.width / BLOCK) {
            let bit = (by * columns + bx) % BITS;
            let lit = |i: u32| (i >> bit) & 1 == 1;
            let v = f32::from(picture.pixel(bx * BLOCK + BLOCK / 2, by * BLOCK + BLOCK / 2)[1]);
            match b {
                Some(b) if lit(a) != lit(b) => {
                    let (from, to) = if lit(a) { (on, off) } else { (off, on) };
                    return (v - from) / (to - from);
                }
                None if lit(a) => return 1.0 - v / on,
                _ => {}
            }
        }
    }
    panic!("frames {a} and {b:?} look alike")
}

fn pictures_of(bytes: &[u8]) -> Vec<glint_core::media::Bgra> {
    let file = mp4::read(bytes).expect("the export reads");
    let mut decoder = SoftwareDecoder::new(file.track.width, file.track.height)
        .with_color(Color::from_codes(file.track.color));
    file.samples
        .iter()
        .map(|s| {
            decoder
                .decode(split_sample(file.sample_data(bytes, s)))
                .expect("decodes")
                .expect("a picture")
        })
        .collect()
}

#[test]
fn a_blend_mixes_channel_by_channel_and_stays_opaque() {
    let (a, b) = (pattern(1, (32, 16)), pattern(2, (32, 16)));
    let half = blend(&a, Some(&b), 0.5);
    // Block 0 is lit in frame 1 and dark in frame 2; block 1 the other way.
    assert_eq!(half.pixel(8, 8), [128, 128, 128, 255]);
    assert_eq!(half.pixel(24, 8), [128, 128, 128, 255]);
    assert_eq!(blend(&a, Some(&b), 0.0).pixel(8, 8), [235, 235, 235, 255]);
    assert_eq!(blend(&a, Some(&b), 1.0).pixel(8, 8), [20, 20, 20, 255]);
    assert_eq!(blend(&a, None, 0.5).pixel(8, 8), [118, 118, 118, 255]);
    assert_eq!(blend(&a, None, 1.0).pixel(8, 8), [0, 0, 0, 255]);
}

/// a dissolve crosses the frames either side of the cut with more of
/// each piece (past the first one's end, before the second one's start), its
/// share rising frame by frame; a fade to black darkens the last frames. The
/// sounds cross on equal-power curves over the same time, and fade; outside
/// them, every frame and sample is the source's own.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one export read back frame by frame and sample by sample"
)]
fn a_dissolve_crosses_both_pieces_and_a_fade_goes_to_black() {
    let (bytes, file) = clip((64, 48), 300);
    // 1 s to 3 s, then 4 s to 6 s: a 0.4 s dissolve between, a 0.2 s fade out.
    let mut edits = edit_of(&file, &[(0, 30, 90), (0, 120, 180)]);
    edits.set_into(
        1,
        Transition {
            blend: Blend::Dissolve,
            us: 400_000,
        },
    );
    edits.set_out(
        1,
        Transition {
            blend: Blend::Dip,
            us: 200_000,
        },
    );
    let (done, out, plan) = run(&bytes, &file, &edits);
    let run_of = |base: i64, first: i64| Run {
        base,
        first,
        speed_pct: 100,
        last: 299,
    };
    assert_eq!(
        plan.steps,
        vec![
            Step::Copy { from: 30, to: 84 },
            Step::Run {
                run: run_of(30, 54),
                frames: 6,
                mix: Some(Mix {
                    with: Some(run_of(120, -6)),
                    ramp: Ramp {
                        from: 0,
                        of: 12,
                        rising: true
                    }
                })
            },
            Step::Run {
                run: run_of(120, 0),
                frames: 6,
                mix: Some(Mix {
                    with: Some(run_of(30, 60)),
                    ramp: Ramp {
                        from: 6,
                        of: 12,
                        rising: false
                    }
                })
            },
            Step::Encode {
                decode_from: 120,
                from: 126,
                to: 150
            },
            Step::Copy { from: 150, to: 174 },
            Step::Run {
                run: run_of(120, 54),
                frames: 6,
                mix: Some(Mix {
                    with: None,
                    ramp: Ramp {
                        from: 0,
                        of: 6,
                        rising: true
                    }
                })
            },
        ]
    );
    assert_eq!(plan.mode, Mode::Smart);
    assert_eq!((done.frames, done.encoded), (120, 42));
    assert_eq!(done.duration_ms, 4000);
    // The pictures: the source's own, but where they mix.
    let shown = frames_of(&out, (0, 0), (64, 48));
    for (k, want) in (0..54)
        .map(|k| (k, 30 + k))
        .chain((66..114).map(|k| (k, 60 + k)))
    {
        assert_eq!(shown[k], Some(want as u32), "frame {k}");
    }
    let pictures = pictures_of(&out);
    let near = |got: f32, want: f32, what: &str| {
        assert!((got - want).abs() < 0.04, "{what}: {got} for {want}");
    };
    for k in 0..6u32 {
        // Before the cut: the first piece's last frames, the second's lead-in
        // rising to half.
        let mix = &pictures[54 + k as usize];
        near(
            share_of(mix, 84 + k, Some(114 + k)),
            (k as f32 + 0.5) / 12.0,
            "lead-in",
        );
        // After it: the second piece, the first one's frames past its end falling.
        let mix = &pictures[60 + k as usize];
        near(
            share_of(mix, 120 + k, Some(90 + k)),
            1.0 - (6.0 + k as f32 + 0.5) / 12.0,
            "run-on",
        );
        // The end: darker frame by frame.
        let mix = &pictures[114 + k as usize];
        near(share_of(mix, 174 + k, None), (k as f32 + 0.5) / 6.0, "fade");
    }
    // The sounds.
    let back = mp4::read(&out).unwrap();
    for (n, track) in back.audio.iter().enumerate() {
        let pcm = played(&out, &back, track);
        assert!(pcm.len() >= 4 * 48_000);
        // Outside the crossing, each sample is its own: the first piece from 1 s,
        // the second from 4 s.
        for (i, source) in [(48_000, 96_000), (80_000, 128_000), (144_000, 240_000)] {
            assert_eq!(
                read_audio(pcm[i].0, pcm[i].1),
                Some((n, source)),
                "sample {i}"
            );
        }
        // Inside it (1.8 s to 2.2 s), both, on equal-power curves: at 2.1 s the
        // first piece's run-on (3.1 s) falls and the second's start rises.
        let x = (14_400.0 + 0.5) / 19_200.0 * std::f32::consts::FRAC_PI_2;
        let (from_a, from_b) = (148_800 % 32_000, 196_800 % 32_000);
        let want = x.cos() * from_a as f32 + x.sin() * from_b as f32;
        let got = f32::from(pcm[100_800].0);
        assert!((got - want).abs() < 4.0, "{got} for {want}");
        // The last sound fades to nothing.
        let end = 4 * 48_000 - 1;
        assert!(pcm[end].0.abs() < 4, "{:?}", pcm[end]);
    }
}

/// the frames under a title are re-encoded with its drawing laid over
/// them, fading in and out; copying starts again at the next keyframe, and every
/// other frame is the clip's own.
#[test]
fn a_title_is_laid_over_its_frames_and_fades() {
    use glint_core::edits::Title;
    use glint_core::media::Bgra;
    let (bytes, file) = clip((64, 48), 300);
    let mut edits = edit_of(&file, &[(0, 0, 300)]);
    edits.titles.push(Title {
        words: "GG".into(),
        from_us: 1_000_000,
        to_us: 2_000_000,
        ..Title::default()
    });
    let mut plan = plan(&file, &file.audio, &edits).expect("plan");
    assert_eq!(
        plan.steps,
        vec![
            Step::Copy { from: 0, to: 30 },
            Step::Encode {
                decode_from: 30,
                from: 30,
                to: 60
            },
            Step::Copy { from: 60, to: 300 }
        ]
    );
    let title = &plan.titles[0];
    assert_eq!((title.from, title.shown.len()), (30, 30));
    // In over 0.2 s (6 frames), out over the last 6.
    assert!((title.at(30) - 0.5 / 6.0).abs() < 1e-3);
    assert_eq!(title.at(45), 1.0);
    assert!((title.at(59) - 0.5 / 6.0).abs() < 1e-3);
    assert_eq!(title.at(60), 0.0);
    // Placed at its middle, inside the frame.
    assert_eq!(title.place((64, 48), (20, 8)), (22, 35));
    assert_eq!(title.place((64, 48), (80, 8)), (-8, 35));
    // The shell's drawing: a white block in the top left.
    let white = Bgra {
        width: 16,
        height: 16,
        data: std::sync::Arc::from(vec![255u8; 16 * 16 * 4]),
    };
    plan.titles[0].picture = Some((white, (0, 0)));
    let mut backend = SoftBackend::new(file.clone(), Cursor::new(&bytes[..]));
    let (done, out) = export(
        &plan,
        Source {
            video: &file,
            video_data: Cursor::new(&bytes),
            audio: &file.audio,
            audio_data: Cursor::new(&bytes),
        },
        &mut backend,
        Vec::new(),
        &mut |_| true,
    )
    .expect("export");
    assert_eq!((done.frames, done.encoded), (300, 30));
    let shown = frames_of(&out, (0, 0), (64, 48));
    for k in (0..30).chain(45..46).chain(60..300) {
        assert_eq!(shown[k], Some(k as u32), "frame {k}");
    }
    let pictures = pictures_of(&out);
    let block = |k: usize| f32::from(pictures[k].pixel(8, 8)[1]);
    // Frame 30 (bit 0 dark, 20): a twelfth of the way to white.
    assert!(
        (block(30) - (20.0 + (255.0 - 20.0) / 12.0)).abs() < 6.0,
        "{}",
        block(30)
    );
    assert!(block(45) > 245.0, "{}", block(45));
    // After it, the clip's own: frame 60's bit 0 is dark.
    assert!(block(60) < 30.0, "{}", block(60));
}

/// A fixed sequence of numbers: each call gives one below `n`.
fn numbers(mut seed: u64) -> impl FnMut(u64) -> u64 {
    move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n.max(1)
    }
}

/// An edit list made at random from `next` over a clip `source` µs long with
/// `tracks` tracks: pieces anywhere in it, off the frame grid, at any speed,
/// with any transitions, a crop or none, tidied as the editor tidies them.
/// `damaged`, now and then a number is one a damaged file could hold instead,
/// and the list comes untidied, as a request reaches the service.
fn random_edits(
    next: &mut dyn FnMut(u64) -> u64,
    source: u64,
    tracks: usize,
    damaged: bool,
) -> EditList {
    use glint_core::edits::{Blend, SPEEDS};
    let mut e = EditList::new("clip.mp4", 0, tracks);
    let transition = |next: &mut dyn FnMut(u64) -> u64| Transition {
        blend: [Blend::Cut, Blend::Dissolve, Blend::Dip][next(3) as usize],
        us: next(source / 2),
    };
    e.pieces = (0..next(6))
        .map(|_| {
            let from = next(source + 1);
            Piece {
                gap_us: if next(3) == 0 { next(source) } else { 0 },
                from_us: from,
                // Mostly a piece that runs forward; now and then one that does not.
                to_us: if next(8) == 0 {
                    next(source + 1)
                } else {
                    from + next(source - from + 1)
                },
                speed_pct: SPEEDS[next(SPEEDS.len() as u64) as usize],
                keep_pitch: next(2) == 1,
                into: transition(next),
                out: transition(next),
            }
        })
        .collect();
    if next(4) == 0 {
        let share = |next: &mut dyn FnMut(u64) -> u64| next(1001) as f64 / 1000.0;
        e.set_crop(Some(CropKey {
            at_us: 0,
            x: share(next),
            y: share(next),
            w: share(next),
            h: share(next),
        }));
    }
    if damaged {
        damage(next, &mut e);
        return e;
    }
    e.tidy_to(Some(source));
    e
}

/// Numbers a damaged edit list could hold, put in place of some of `e`'s.
fn damage(next: &mut dyn FnMut(u64) -> u64, e: &mut EditList) {
    const TIMES: [u64; 5] = [0, 1, u64::MAX, u64::MAX / 2, i64::MAX as u64];
    const SHARES: [f64; 7] = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -1.0,
        2.0,
        0.0,
        1e300,
    ];
    let time = |next: &mut dyn FnMut(u64) -> u64, kept: u64| {
        if next(4) == 0 {
            TIMES[next(TIMES.len() as u64) as usize]
        } else {
            kept
        }
    };
    for p in &mut e.pieces {
        p.gap_us = time(next, p.gap_us);
        p.from_us = time(next, p.from_us);
        p.to_us = time(next, p.to_us);
        p.into.us = time(next, p.into.us);
        p.out.us = time(next, p.out.us);
        if next(4) == 0 {
            p.speed_pct = u16::try_from(next(65_536)).unwrap_or(u16::MAX);
        }
    }
    for c in &mut e.crop {
        for v in [&mut c.x, &mut c.y, &mut c.w, &mut c.h] {
            if next(3) == 0 {
                *v = SHARES[next(SHARES.len() as u64) as usize];
            }
        }
        c.at_us = time(next, c.at_us);
    }
}

/// Random edit lists each plan or are refused, and never panic.
fn random_edits_plan_or_are_refused(cases: u32) {
    let (_, file) = clip((64, 48), 300);
    let mut next = numbers(0x9E37_79B9_7F4A_7C15);
    let mut planned = 0u32;
    for _ in 0..cases {
        let e = random_edits(&mut next, at(300), file.audio.len(), false);
        // The planner tidies to past the clip: a list the editor tidied stays.
        let mut again = e.clone();
        again.tidy_to(Some(at(300) * 2 + 1_000_000));
        assert_eq!(again, e);
        if plan(&file, &file.audio, &e).is_ok() {
            planned += 1;
        }
    }
    assert!(
        planned > cases / 2,
        "most of them plan: {planned} of {cases}"
    );
}

/// Random edit lists that plan export, with every track, to a file of the
/// frames planned that reads back.
fn random_edits_export(cases: u32, damaged: bool) {
    let (bytes, file) = clip((64, 48), 120);
    let mut next = numbers(0xD1B5_4A32_D192_ED03);
    for case in 0..cases {
        let e = random_edits(&mut next, at(120), file.audio.len(), damaged);
        let Ok(plan) = plan(&file, &file.audio, &e) else {
            continue;
        };
        let mut backend = SoftBackend::new(file.clone(), Cursor::new(&bytes));
        let (done, out) = export(
            &plan,
            Source {
                video: &file,
                video_data: Cursor::new(&bytes),
                audio: &file.audio,
                audio_data: Cursor::new(&bytes),
            },
            &mut backend,
            Vec::new(),
            &mut |_| true,
        )
        .unwrap_or_else(|error| panic!("case {case}: {error}\n{e:?}"));
        assert_eq!(done.frames, plan.frames, "case {case}: {e:?}");
        let back = mp4::read(&out).unwrap_or_else(|error| panic!("case {case}: {error}"));
        assert_eq!(back.samples.len() as u64, plan.frames, "case {case}");
    }
}

#[test]
fn random_edits_export_to_what_they_plan() {
    random_edits_export(12, false);
}

#[test]
#[ignore = "a stress run: --ignored, in release for speed"]
fn many_random_edits_export_to_what_they_plan() {
    random_edits_export(400, false);
}

#[test]
fn random_edits_plan_or_are_refused_quickly() {
    random_edits_plan_or_are_refused(2_000);
}

#[test]
#[ignore = "a stress run: --ignored, in release for speed"]
fn many_random_edits_plan_or_are_refused() {
    random_edits_plan_or_are_refused(100_000);
}

/// Edit lists a damaged file could hold (times past the clip or at the
/// largest number, any speed, a crop of not-a-number or out of the picture)
/// plan or are refused, as they arrive and tidied, never panic, and those that
/// plan export whole.
fn damaged_edits_plan_or_are_refused(cases: u32) {
    let (_, file) = clip((64, 48), 300);
    let mut next = numbers(0x2545_F491_4F6C_DD1D);
    for _ in 0..cases {
        let mut e = random_edits(&mut next, at(300), file.audio.len(), true);
        let _ = plan(&file, &file.audio, &e);
        e.tidy_to(Some(at(300)));
        let _ = plan(&file, &file.audio, &e);
    }
}

#[test]
fn damaged_edits_plan_or_are_refused_quickly() {
    damaged_edits_plan_or_are_refused(2_000);
    random_edits_export(6, true);
}

#[test]
#[ignore = "a stress run: --ignored, in release for speed"]
fn many_damaged_edits_plan_or_are_refused() {
    damaged_edits_plan_or_are_refused(100_000);
    random_edits_export(200, true);
}
