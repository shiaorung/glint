//! Runs a [`Plan`]: reads the clip, copies or re-encodes, and writes the export as
//! a fragmented MP4. Decoding, cropping and encoding go through a
//! [`Backend`], so the same steps run with the software codec anywhere and with
//! the hardware on Windows.
//!
//! - **Audio** is made first (it is small): copied packets keep their bytes;
//!   mixed tracks are decoded, cut to the sample, joined with a short fade and
//!   encoded again, one packet of lead-in first for AAC's overlap.
//! - **Video** streams a group of pictures at a time into fragments, with the
//!   audio that plays during it.
//! - **Parameter sets.** Copied samples keep the clip's. A smart render asks the
//!   encoder for one picture first: if its parameter sets match the clip's, the
//!   export keeps the clip's sample entry (`avc1`, `hvc1`) and the bytes of every
//!   copied sample; if not, parameter sets travel in band (`avc3`, `hev1`) and
//!   copied keyframes carry the clip's again.
//! - **Memory.** Each packet goes to the file as it is made, a group of pictures at
//!   a time, however long the export is.

use std::io::{Read, Seek, SeekFrom, Write};

use glint_core::clock::Timestamp;
use glint_core::media::{AudioCodec, AudioInfo, Bgra, Codec, Packet};
use glint_encode::audio::AudioEncoder;
use glint_encode::{EncodeError, Encoder, Settings};
use glint_mux::mp4::{AudioTrack, Edit, File, Media, Run, Sample, SampleInfo, TrackConfig, Writer};
use glint_mux::nal::{Kind, join_sample, kind, split_annex_b, split_sample};
use glint_mux::{aac, av1, avc, hevc};

use crate::place::{Placed, Shown};
use crate::plan::{Mode, Part, Plan, PlanError, Step};

/// Microseconds per second.
const US: i64 = 1_000_000;

/// Frames per AAC packet, and the lead-in before re-encoded sound.
const PACKET: usize = 1024;

/// Packets of sound decoded or encoded between two looks at whether to stop: about
/// 5 s of it.
const PACKETS_AT_ONCE: usize = 256;

/// Where mixed sound is joined, each side fades over this many frames (2 ms at
/// 48 kHz): enough to hide the step, too short to hear.
const JOIN_FADE: usize = 96;

/// The video track's handler name.
const VIDEO_NAME: &str = "Glint";

/// Why an export failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    /// The plan could not be made.
    #[error(transparent)]
    Plan(#[from] PlanError),
    /// The clip could not be read.
    #[error("read: {0}")]
    Read(String),
    /// A picture or packet could not be decoded.
    #[error("decode: {0}")]
    Decode(String),
    /// Encoding failed.
    #[error(transparent)]
    Encode(#[from] EncodeError),
    /// The export could not be written. Keeps the kind, so a full disk shows.
    #[error("write: {1}")]
    Write(std::io::ErrorKind, String),
    /// This export cannot be made from this clip.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A re-encoded keyframe does not carry the parameter sets its encoder began with,
    /// which the file already names ([`export_to`]).
    #[error("the encoder changed its parameter sets")]
    OtherSets,
    /// Stopped on request.
    #[error("cancelled")]
    Cancelled,
}

impl From<std::io::Error> for ExportError {
    fn from(error: std::io::Error) -> Self {
        ExportError::Write(error.kind(), error.to_string())
    }
}

/// Hands decoded, cropped pictures on, with their sample index.
pub type Each<'a, I> = dyn FnMut(usize, &I) -> Result<(), ExportError> + 'a;

/// Mixes pictures for transitions: holds copies of some while others are
/// decoded, and blends.
pub trait Mixer<I> {
    /// Keeps a copy of `image` as held picture `slot` (the decoder reuses it).
    fn hold(&mut self, slot: usize, image: &I) -> Result<(), ExportError>;

    /// `image` mixed toward held picture `with` (`None`: black) by `weight`, 0 to
    /// 1.
    fn mix(&mut self, image: &I, with: Option<usize>, weight: f32) -> Result<I, ExportError>;

    /// `image` with each of `over` laid on it: a straight-alpha picture,
    /// its top left in px, and how much of it shows.
    fn overlay(&mut self, image: &I, over: &[Over<'_>]) -> Result<I, ExportError>;
}

/// A picture laid over a frame: itself, its top left in px, how much shows.
pub type Over<'a> = (&'a Bgra, (i32, i32), f32);

/// Told of each frame made (0 while the sound is); stops the export with an error.
type Tick<'a> = dyn FnMut(u64) -> Result<(), ExportError> + 'a;

/// Decodes one audio track's packets.
pub trait AudioDecode {
    /// One packet's sound, interleaved stereo.
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<f32>, ExportError>;
}

/// What an export runs on: a decoder for the clip's pictures that also crops them
/// into what the encoder takes, an encoder, and audio codecs.
pub trait Backend {
    /// What the encoder takes.
    type Image;
    /// The video encoder.
    type Encoder: Encoder<Image = Self::Image>;
    /// Mixes its pictures.
    type Mixer: Mixer<Self::Image>;

    /// Decodes samples `from..to` (from the keyframe at or before `from`), crops each picture to
    /// `crop` (source pixels: left, top, width, height) if given, scales it to
    /// `size` (the crop's own size for an export, smaller for a share), and hands
    /// it to `each` with its sample index, in order.
    fn pictures(
        &mut self,
        from: usize,
        to: usize,
        crop: Option<(u32, u32, u32, u32)>,
        size: (u32, u32),
        each: &mut Each<'_, Self::Image>,
    ) -> Result<(), ExportError>;

    /// A black picture of `size`.
    fn black(&mut self, size: (u32, u32)) -> Result<Self::Image, ExportError>;

    /// A fresh encoder.
    fn encoder(&mut self, settings: Settings) -> Result<Self::Encoder, ExportError>;

    /// A mixer for pictures of `size`.
    fn mixer(&mut self, size: (u32, u32)) -> Result<Self::Mixer, ExportError>;

    /// Sample `at` (decoded from keyframe `from`), cropped, as a small picture for
    /// the export's card; `None` if this backend makes none.
    fn thumbnail(
        &mut self,
        from: usize,
        at: usize,
        crop: Option<(u32, u32, u32, u32)>,
    ) -> Result<Option<Bgra>, ExportError>;

    /// A decoder for one of the clip's audio tracks.
    fn audio_decoder(&mut self, track: &AudioTrack) -> Result<Box<dyn AudioDecode>, ExportError>;

    /// An encoder for re-encoded sound (the master format in).
    fn audio_encoder(&mut self) -> Result<Box<dyn AudioEncoder>, ExportError>;
}

/// The clip being exported: its picture file and its audio file (the same file
/// unless the picture comes from the webcam file).
pub struct Source<'a, V, A> {
    /// The picture file's index.
    pub video: &'a File,
    /// The picture file.
    pub video_data: V,
    /// The clip's audio tracks.
    pub audio: &'a [AudioTrack],
    /// The clip's file, for its audio.
    pub audio_data: A,
}

/// What was written.
#[derive(Clone, Debug, PartialEq)]
pub struct Exported {
    /// Frames written.
    pub frames: u64,
    /// Keyframes written.
    pub keyframes: u64,
    /// Frames re-encoded.
    pub encoded: u64,
    /// File size.
    pub bytes: u64,
    /// Length, ms.
    pub duration_ms: u64,
    /// The first picture, small, for the export's card.
    pub thumbnail: Option<Bgra>,
    /// The video sample entry written (`avc1`, `hvc1`, `avc3`, `hev1`, `av01`).
    pub sample_entry: [u8; 4],
    /// What re-encoded sound was encoded as, and by what; `None` if all was copied.
    pub audio_encoder: Option<(AudioInfo, String)>,
}

/// An audio track ready to write.
struct AudioReady {
    config: TrackConfig,
    /// The encoder, if it was re-encoded.
    encoder: Option<(AudioInfo, String)>,
    /// Each sample with where it starts in the export, µs.
    samples: Vec<(i64, Sample)>,
    /// The next sample to write.
    next: usize,
    decode_time: u64,
}

/// Runs `plan` with `backend` on what `open` gives, writing the export to it.
/// `progress` hears the share done, 0 to 1, and stops the export by answering
/// `false`. Where another encoder takes over in the middle, what was written is let go
/// and the export made once more, its parameter sets in band.
pub fn export_to<'a, B, V, A, W>(
    plan: &Plan,
    mut open: impl FnMut() -> Result<(Source<'a, V, A>, W), ExportError>,
    backend: &mut B,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(Exported, W), ExportError>
where
    B: Backend,
    V: Read + Seek,
    A: Read + Seek,
    W: Write,
{
    let (source, out) = open()?;
    match export(plan, source, backend, out, progress) {
        Err(ExportError::OtherSets) => {
            let (source, out) = open()?;
            run(plan, Some(Entry::InBand), source, backend, out, progress)
        }
        done => done,
    }
}

/// [`export_to`] on `source` and `out`, once.
pub fn export<B, V, A, W>(
    plan: &Plan,
    source: Source<'_, V, A>,
    backend: &mut B,
    out: W,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(Exported, W), ExportError>
where
    B: Backend,
    V: Read + Seek,
    A: Read + Seek,
    W: Write,
{
    run(plan, None, source, backend, out, progress)
}

/// Runs `plan`, its sample entry made as `entry` says, or as suits the encoder.
fn run<B, V, A, W>(
    plan: &Plan,
    entry: Option<Entry>,
    source: Source<'_, V, A>,
    backend: &mut B,
    out: W,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(Exported, W), ExportError>
where
    B: Backend,
    V: Read + Seek,
    A: Read + Seek,
    W: Write,
{
    let Source {
        video,
        mut video_data,
        audio,
        mut audio_data,
    } = source;
    // What is written: the clip's codec, or a render's own.
    let codec = plan.settings.codec;
    let all = plan.frames.max(1);
    let mut at = 0u64;
    let mut tick = |frames: u64| -> Result<(), ExportError> {
        at += frames;
        if progress(at as f32 / all as f32) {
            Ok(())
        } else {
            Err(ExportError::Cancelled)
        }
    };
    let thumbnail = first_picture(plan, &video.samples, backend)?;
    let mut tracks = make_audio(plan, audio, &mut audio_data, backend, &mut tick)?;

    let source = (plan, video.samples.as_slice());
    let source_sets = parameter_sets(video.track.codec, &video.track.config)?;
    let entry = match entry {
        Some(entry) => entry,
        None => entry_of(plan, backend, &source_sets)?,
    };

    let mut sink = Sink {
        plan,
        codec,
        entry,
        source_entry: (video.track.sample_entry, video.track.config.clone()),
        source_sets,
        writer: None,
        out: Some(out),
        gop: Vec::new(),
        decode_time: 0,
        written: 0,
        keyframes: 0,
        tracks: &mut tracks,
        sample_entry: video.track.sample_entry,
    };
    let mut encoded = 0u64;
    for (step, first) in plan.steps.iter().zip(firsts(plan)) {
        match *step {
            Step::Copy { from, to } => {
                for s in &video.samples[from..to] {
                    sink.copied(read_sample(&mut video_data, s)?, s.duration, s.sync)?;
                    tick(1)?;
                }
            }
            Step::Encode { .. } | Step::Run { .. } | Step::Black { .. } => {
                let durations = kept_durations(plan, video, *step);
                encoded += durations.len() as u64;
                let mut placed = Placed::new(durations, frame_ns(plan));
                let mut write = |shown: Option<Shown>| -> Result<(), ExportError> {
                    let Some(shown) = shown else { return Ok(()) };
                    sink.encoded(&shown.packet, shown.lasts)?;
                    tick(shown.frames)
                };
                let mut push = |p: Packet| write(placed.next(p)?);
                encode_step(source, *step, first, backend, &mut push)?;
                write(placed.last()?)?;
            }
        }
    }
    let frames = sink.written;
    let (out, bytes, keyframes, sample_entry) = sink.finish()?;
    let audio_encoder = tracks.iter().find_map(|t| t.encoder.clone());
    Ok((
        Exported {
            frames,
            keyframes,
            encoded,
            bytes,
            duration_ms: (plan.duration_us + 500) / 1000,
            thumbnail,
            sample_entry,
            audio_encoder,
        },
        out,
    ))
}

/// The bytes of sample `s` of the file read from `data`.
pub(crate) fn read_sample(
    data: &mut (impl Read + Seek),
    s: &SampleInfo,
) -> Result<Vec<u8>, ExportError> {
    let mut bytes = vec![0u8; s.size as usize];
    data.seek(SeekFrom::Start(s.offset))
        .and_then(|_| data.read_exact(&mut bytes))
        .map_err(|e| ExportError::Read(e.to_string()))?;
    Ok(bytes)
}

/// How long each frame a re-encoded `step` keeps lasts, ticks: one of every
/// `plan.every` is kept, each lasting the frames it stands for, so the stretch keeps
/// its length.
fn kept_durations(plan: &Plan, video: &File, step: Step) -> Vec<u32> {
    step.lengths(&video.samples, plan.frame_ticks)
        .chunks(plan.every.max(1) as usize)
        .map(|c| c.iter().sum())
        .collect()
}

/// Each step's first frame in the export, for the titles over it.
fn firsts(plan: &Plan) -> Vec<u64> {
    plan.steps
        .iter()
        .scan(0u64, |at, s| {
            let first = *at;
            *at += s.frames();
            Some(first)
        })
        .collect()
}

/// How the export's video sample entry is made: the clip's when a smart render's
/// encoder makes the clip's own parameter sets, as one black picture tells. They come
/// of its settings, which are the same for every step.
fn entry_of<B: Backend>(
    plan: &Plan,
    backend: &mut B,
    source_sets: &[Vec<u8>],
) -> Result<Entry, ExportError> {
    match plan.mode {
        Mode::Passthrough => return Ok(Entry::Source),
        Mode::Full => return Ok(Entry::Encoded),
        Mode::Smart => {}
    }
    let mut encoder = backend.encoder(plan.settings)?;
    encoder.encode(&backend.black(plan.size)?, Timestamp::ZERO, true)?;
    let codec = plan.settings.codec;
    let mut packets = Vec::new();
    while let Some(p) = encoder.receive()? {
        packets.push(p);
    }
    packets.extend(encoder.flush()?);
    let same = packets.iter().all(|p| {
        let units = split_annex_b(&p.data);
        units.iter().all(|n| ours(codec, n, source_sets))
    });
    Ok(if same && !packets.is_empty() {
        Entry::Source
    } else {
        Entry::InBand
    })
}

/// Whether `nal` is none but one of the parameter sets `sets`, if it is one at all.
fn ours(codec: Codec, nal: &[u8], sets: &[Vec<u8>]) -> bool {
    !is_parameter_set(codec, nal) || sets.iter().any(|s| s == nal)
}

/// How the export's video sample entry is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    /// The clip's, as it is.
    Source,
    /// The clip's configuration, parameter sets in band.
    InBand,
    /// From the first re-encoded keyframe (full render).
    Encoded,
}

fn is_parameter_set(codec: Codec, nal: &[u8]) -> bool {
    matches!(kind(codec, nal), Kind::Vps | Kind::Sps | Kind::Pps)
}

fn parameter_sets(codec: Codec, config: &[u8]) -> Result<Vec<Vec<u8>>, ExportError> {
    let sets = match codec {
        Codec::H264 => avc::parameter_sets(config),
        Codec::Hevc => hevc::parameter_sets(config),
        Codec::Av1 => return Ok(Vec::new()),
    };
    sets.map_err(|e| ExportError::Read(e.to_string()))
}

/// The export's first picture, small, from the backend.
fn first_picture<B: Backend>(
    plan: &Plan,
    samples: &[SampleInfo],
    backend: &mut B,
) -> Result<Option<Bgra>, ExportError> {
    let first = plan.steps.iter().find_map(|s| match *s {
        Step::Copy { from, .. } => Some((from, from)),
        Step::Encode {
            decode_from, from, ..
        } => Some((decode_from, from)),
        Step::Run { run, .. } => {
            let at = run.sample(0, samples, plan.frame_ticks);
            Some((at, at))
        }
        Step::Black { .. } => None,
    });
    match first {
        // The part as it is in the clip, squeezed to the shape it is drawn at.
        Some((from, at)) => Ok(backend.thumbnail(from, at, plan.crop)?.map(|p| {
            let (w, h) = plan.size;
            let tall = (f64::from(p.width) * f64::from(h) / f64::from(w.max(1))).round();
            let tall = (tall as u32).clamp(1, p.height.max(1));
            if p.height - tall > 2 {
                p.resized(p.width, tall)
            } else {
                p
            }
        })),
        None => Ok(None),
    }
}

/// Encodes one non-copy step, whose first frame is export frame `first`, handing
/// each packet on as it is made. The first frame is a keyframe, then one every
/// `gop_frames`. Titles over its frames are laid on them. Each packet carries its
/// frame's time, [`frame_ns`] apart from 0 on.
fn encode_step<B: Backend>(
    (plan, samples): (&Plan, &[SampleInfo]),
    step: Step,
    first: u64,
    backend: &mut B,
    push: &mut dyn FnMut(Packet) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let titled = plan
        .titles
        .iter()
        .any(|t| t.from < first + step.frames() && t.from + t.shown.len() as u64 > first);
    let mut titler = if titled {
        Some(backend.mixer(plan.size)?)
    } else {
        None
    };
    let mut encoder = backend.encoder(plan.settings)?;
    let gop = u64::from(plan.settings.gop_frames.max(1));
    let every = u64::from(plan.every.max(1));
    let frame_ns = frame_ns(plan);
    // Frames fed, and frames of the stretch seen (one of every `every` is fed).
    let (mut n, mut seen) = (0u64, 0u64);
    let mut feed = |image: &B::Image| -> Result<(), ExportError> {
        let k = first + seen;
        let keep = seen.is_multiple_of(every);
        seen += 1;
        if !keep {
            return Ok(());
        }
        let over: Vec<Over<'_>> = plan
            .titles
            .iter()
            .filter_map(|t| {
                let (picture, at) = t.picture.as_ref()?;
                let shown = t.at(k);
                (shown > 0.0).then_some((picture, *at, shown))
            })
            .collect();
        let titled = match (titler.as_mut(), over.is_empty()) {
            (Some(titler), false) => Some(titler.overlay(image, &over)?),
            _ => None,
        };
        encoder.encode(
            titled.as_ref().unwrap_or(image),
            Timestamp::from_nanos(n * frame_ns),
            n.is_multiple_of(gop),
        )?;
        n += 1;
        while let Some(p) = encoder.receive()? {
            push(p)?;
        }
        Ok(())
    };
    match step {
        Step::Encode {
            decode_from,
            from,
            to,
        } => {
            backend.pictures(decode_from, to, plan.crop, plan.size, &mut |i, image| {
                if i >= from { feed(image) } else { Ok(()) }
            })?;
        }
        Step::Run { run, frames, mix } => {
            feed_run((plan, samples), backend, run, frames, mix, &mut feed)?;
        }
        Step::Black { frames } => {
            let black = backend.black(plan.size)?;
            for _ in 0..frames {
                feed(&black)?;
            }
        }
        Step::Copy { .. } => return Ok(()),
    }
    for p in encoder.flush()? {
        push(p)?;
    }
    Ok(())
}

/// From one frame given to an encoder to the next, ns.
fn frame_ns(plan: &Plan) -> u64 {
    let ticks = u64::from(plan.frame_ticks) * u64::from(plan.every.max(1));
    ticks * 1_000_000_000 / u64::from(plan.timescale.max(1))
}

/// Feeds the frames of a run of `samples` to `feed`: its pictures, each for the
/// frames whose moment it holds, mixed as `mix` says.
fn feed_run<B: Backend>(
    (plan, samples): (&Plan, &[SampleInfo]),
    backend: &mut B,
    run: crate::plan::Run,
    frames: u32,
    mix: Option<crate::plan::Mix>,
    feed: &mut dyn FnMut(&B::Image) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let frames = u64::from(frames);
    let shows = |run: crate::plan::Run, k: u64| run.sample(k, samples, plan.frame_ticks);
    let mut mixer = match mix {
        Some(_) => Some(backend.mixer(plan.size)?),
        None => None,
    };
    // Each picture shows for the frames whose moment it holds. Where two
    // runs cross, a few of the other's pictures are held at a time while
    // this one's are decoded, so memory stays small.
    let chunk = if mix.is_some_and(|m| m.with.is_some()) {
        MIX_CHUNK
    } else {
        frames.max(1)
    };
    let mut k0 = 0u64;
    while k0 < frames {
        let k1 = (k0 + chunk).min(frames);
        let with = mix.and_then(|m| m.with);
        if let (Some(other), Some(mixer)) = (with, mixer.as_mut()) {
            let mut k = k0;
            let (from, to) = (shows(other, k0), shows(other, k1 - 1) + 1);
            backend.pictures(from, to, plan.crop, plan.size, &mut |i, image| {
                while k < k1 && shows(other, k) <= i {
                    mixer.hold((k - k0) as usize, image)?;
                    k += 1;
                }
                Ok(())
            })?;
        }
        let mut k = k0;
        let (from, to) = (shows(run, k0), shows(run, k1 - 1) + 1);
        backend.pictures(from, to, plan.crop, plan.size, &mut |i, image| {
            while k < k1 && shows(run, k) <= i {
                match (mix, mixer.as_mut()) {
                    (Some(m), Some(mixer)) => {
                        let slot = m.with.map(|_| (k - k0) as usize);
                        feed(&mixer.mix(image, slot, m.ramp.at(k))?)?;
                    }
                    _ => feed(image)?,
                }
                k += 1;
            }
            Ok(())
        })?;
        k0 = k1;
    }
    Ok(())
}

/// Where the export's samples go: groups of pictures into fragments, with the
/// audio that plays meanwhile.
struct Sink<'a, W: Write> {
    plan: &'a Plan,
    codec: Codec,
    entry: Entry,
    source_entry: ([u8; 4], Vec<u8>),
    source_sets: Vec<Vec<u8>>,
    writer: Option<Writer<W>>,
    out: Option<W>,
    gop: Vec<Sample>,
    decode_time: u64,
    written: u64,
    keyframes: u64,
    tracks: &'a mut Vec<AudioReady>,
    sample_entry: [u8; 4],
}

impl<W: Write> Sink<'_, W> {
    fn copied(&mut self, data: Vec<u8>, duration: u32, sync: bool) -> Result<(), ExportError> {
        let data = if sync && self.entry == Entry::InBand {
            let mut units: Vec<&[u8]> = self.source_sets.iter().map(Vec::as_slice).collect();
            units.extend(
                split_sample(&data)
                    .into_iter()
                    .filter(|n| !is_parameter_set(self.codec, n)),
            );
            join_sample(units)
        } else {
            data
        };
        self.push(Sample {
            data,
            duration: duration.max(1),
            sync,
        })
    }

    fn encoded(&mut self, packet: &Packet, duration: u32) -> Result<(), ExportError> {
        if self.writer.is_none() && self.entry == Entry::Encoded && packet.keyframe {
            self.set_entry_from(packet)?;
        }
        let units = split_annex_b(&packet.data);
        let foreign = |n: &&[u8]| !ours(self.codec, n, &self.source_sets);
        if self.entry == Entry::Source && units.iter().any(foreign) {
            return Err(ExportError::OtherSets);
        }
        let keep_sets = self.entry == Entry::InBand;
        let data = match self.codec {
            Codec::Av1 => {
                av1::to_sample(&packet.data).map_err(|e| ExportError::Read(e.to_string()))?
            }
            Codec::H264 | Codec::Hevc => join_sample(units.into_iter().filter(|n| {
                !matches!(kind(self.codec, n), Kind::Framing)
                    && (keep_sets || !is_parameter_set(self.codec, n))
            })),
        };
        self.push(Sample {
            data,
            duration: duration.max(1),
            sync: packet.keyframe,
        })
    }

    /// Full render: the sample entry from the first keyframe's parameter sets, or an
    /// AV1 one's sequence header.
    fn set_entry_from(&mut self, packet: &Packet) -> Result<(), ExportError> {
        let units = split_annex_b(&packet.data);
        let pick = |k: Kind| -> Vec<&[u8]> {
            units
                .iter()
                .copied()
                .filter(|n| kind(self.codec, n) == k)
                .collect()
        };
        let bad = |why: String| ExportError::Encode(EncodeError::Backend(why));
        let failed = |e: glint_mux::MuxError| bad(e.to_string());
        let one = |k: Kind| {
            let first = pick(k).first().copied();
            first.ok_or_else(|| bad(format!("no {k:?} in the first keyframe")))
        };
        let (name, config) = match self.codec {
            Codec::H264 => (
                *b"avc1",
                avc::config_record(one(Kind::Sps)?, &pick(Kind::Pps)).map_err(failed)?,
            ),
            Codec::Hevc => (
                *b"hvc1",
                hevc::config_record(one(Kind::Vps)?, one(Kind::Sps)?, &pick(Kind::Pps))
                    .map_err(failed)?,
            ),
            Codec::Av1 => (*b"av01", av1::config_of(&packet.data).map_err(failed)?),
        };
        self.source_entry = (name, config);
        self.sample_entry = name;
        Ok(())
    }

    fn push(&mut self, sample: Sample) -> Result<(), ExportError> {
        if sample.sync && !self.gop.is_empty() {
            self.flush(false)?;
        }
        self.written += 1;
        self.keyframes += u64::from(sample.sync);
        self.gop.push(sample);
        Ok(())
    }

    fn writer(&mut self) -> Result<&mut Writer<W>, ExportError> {
        if self.writer.is_none() {
            let (entry, config) = match self.entry {
                Entry::InBand => (
                    match self.codec {
                        Codec::H264 => *b"avc3",
                        Codec::Hevc | Codec::Av1 => *b"hev1",
                    },
                    self.source_entry.1.clone(),
                ),
                Entry::Source | Entry::Encoded => self.source_entry.clone(),
            };
            self.sample_entry = entry;
            let video = TrackConfig {
                id: 1,
                media: Media::Video {
                    width: self.plan.size.0,
                    height: self.plan.size.1,
                    color: self.plan.settings.color,
                },
                timescale: self.plan.timescale,
                sample_entry: entry,
                config_box: match self.codec {
                    Codec::H264 => *b"avcC",
                    Codec::Hevc => *b"hvcC",
                    Codec::Av1 => *b"av1C",
                },
                config,
                name: VIDEO_NAME.into(),
                edit: Edit::None,
                enabled: true,
            };
            let mut configs = vec![video];
            configs.extend(self.tracks.iter().map(|t| t.config.clone()));
            let out = self.out.take().ok_or(ExportError::Write(
                std::io::ErrorKind::Other,
                "writer already finished".into(),
            ))?;
            self.writer = Some(Writer::new(
                out,
                configs,
                (self.plan.duration_us + 500) / 1000,
            )?);
        }
        self.writer.as_mut().ok_or(ExportError::Write(
            std::io::ErrorKind::Other,
            "no writer".into(),
        ))
    }

    /// Writes the group of pictures held, with the audio that starts before the
    /// next one (all that is left, if `last`).
    fn flush(&mut self, last: bool) -> Result<(), ExportError> {
        if self.gop.is_empty() && !last {
            return Ok(());
        }
        let gop = std::mem::take(&mut self.gop);
        let start = self.decode_time;
        let ticks: u64 = gop.iter().map(|s| u64::from(s.duration)).sum();
        self.decode_time += ticks;
        let until_us = (self.decode_time as i64) * US / i64::from(self.plan.timescale.max(1));
        let mut chunks: Vec<(u32, u64, Vec<Sample>)> = Vec::new();
        for (n, track) in self.tracks.iter_mut().enumerate() {
            let from = track.next;
            let mut to = from;
            while to < track.samples.len() && (last || track.samples[to].0 < until_us) {
                to += 1;
            }
            if to > from {
                let samples: Vec<Sample> = track.samples[from..to]
                    .iter()
                    .map(|(_, s)| s.clone())
                    .collect();
                let decode_time = track.decode_time;
                track.decode_time += samples.iter().map(|s| u64::from(s.duration)).sum::<u64>();
                track.next = to;
                chunks.push((2 + n as u32, decode_time, samples));
            }
        }
        let writer = self.writer()?;
        let mut runs = Vec::new();
        if !gop.is_empty() {
            runs.push(Run {
                track: 1,
                decode_time: start,
                samples: &gop,
            });
        }
        runs.extend(chunks.iter().map(|(track, decode_time, samples)| Run {
            track: *track,
            decode_time: *decode_time,
            samples,
        }));
        if !runs.is_empty() {
            writer.fragment(&runs)?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(W, u64, u64, [u8; 4]), ExportError> {
        self.flush(true)?;
        let writer = self.writer.take().ok_or(ExportError::Write(
            std::io::ErrorKind::Other,
            "nothing was written".into(),
        ))?;
        let (out, bytes) = writer.finish()?;
        Ok((out, bytes, self.keyframes, self.sample_entry))
    }
}

/// Every audio track of the export, ready to write.
fn make_audio<B: Backend, A: Read + Seek>(
    plan: &Plan,
    audio: &[AudioTrack],
    data: &mut A,
    backend: &mut B,
    tick: &mut Tick<'_>,
) -> Result<Vec<AudioReady>, ExportError> {
    let any_enabled = plan
        .audio
        .iter()
        .any(|o| audio.get(o.track).is_some_and(|t| t.enabled));
    let mut out = Vec::new();
    for (n, plan_track) in plan.audio.iter().enumerate() {
        tick(0)?;
        let Some(track) = audio.get(plan_track.track) else {
            continue;
        };
        let enabled = if any_enabled { track.enabled } else { n == 0 };
        let id = 2 + out.len() as u32;
        let ready = match plan_track.copy {
            Some(p) => {
                let rate = i64::from(track.timescale.max(1));
                let mut samples = Vec::new();
                let mut at_ticks = 0i64;
                for s in &track.samples[p.from..p.to] {
                    let bytes = read_sample(data, s)?;
                    let starts = p.start_us + at_ticks * US / rate;
                    at_ticks += i64::from(s.duration);
                    samples.push((
                        starts,
                        Sample {
                            data: bytes,
                            duration: s.duration,
                            sync: true,
                        },
                    ));
                }
                let edit = if p.start_us < 0 {
                    Edit::Skip(((-p.start_us) * rate / US) as u64)
                } else if p.start_us > 0 {
                    Edit::Delay((p.start_us / 1000) as u64)
                } else {
                    Edit::None
                };
                AudioReady {
                    config: TrackConfig {
                        id,
                        media: Media::Audio {
                            channels: track.channels,
                            rate: track.rate,
                        },
                        timescale: track.timescale,
                        sample_entry: track.sample_entry,
                        config_box: match track.codec {
                            AudioCodec::Aac => *b"esds",
                            AudioCodec::Pcm => *b"pcmC",
                        },
                        config: track.config.clone(),
                        name: track.name.clone(),
                        edit,
                        enabled,
                    },
                    samples,
                    encoder: None,
                    next: 0,
                    decode_time: 0,
                }
            }
            None => mix(plan_track, audio, data, backend, (id, enabled), tick)?,
        };
        out.push(ready);
    }
    Ok(out)
}

/// One track (and any mixed into it) decoded, cut, joined, scaled and encoded
/// again.
fn mix<B: Backend, A: Read + Seek>(
    out: &crate::plan::AudioOut,
    audio: &[AudioTrack],
    data: &mut A,
    backend: &mut B,
    place: (u32, bool),
    tick: &mut Tick<'_>,
) -> Result<AudioReady, ExportError> {
    let track = audio
        .get(out.track)
        .ok_or_else(|| ExportError::Read(format!("no audio track {}", out.track)))?;
    let (mut pcm, joins) = cut(&out.parts, track, data, backend, tick)?;
    for s in &mut pcm {
        *s *= out.volume;
    }
    for &(other, volume) in &out.also {
        let more = audio
            .get(other)
            .ok_or_else(|| ExportError::Read(format!("no audio track {other}")))?;
        if more.rate != track.rate {
            return Err(ExportError::Unsupported(format!(
                "mixing {} Hz into {} Hz",
                more.rate, track.rate
            )));
        }
        let (theirs, _) = cut(&out.parts, more, data, backend, tick)?;
        for (s, t) in pcm.iter_mut().zip(theirs) {
            *s += t * volume;
        }
    }
    // A short fade either side of every join: no click where pieces meet.
    for at in joins {
        for k in 0..JOIN_FADE {
            let g = k as f32 / JOIN_FADE as f32;
            for c in 0..2 {
                if let Some(s) = (at + k).checked_mul(2).and_then(|i| pcm.get_mut(i + c)) {
                    *s *= g;
                }
                if let Some(s) = at.checked_sub(k + 1).and_then(|f| pcm.get_mut(f * 2 + c)) {
                    *s *= g;
                }
            }
        }
    }
    for s in &mut pcm {
        *s = s.clamp(-1.0, 1.0);
    }
    encode_track(&pcm, track, backend, place, tick)
}

/// `track` decoded and cut to `parts` (silence for gaps), stereo at its rate, and
/// where the parts meet straight (frames). A part's lead and tail (a
/// dissolve) play over its neighbors', each fading as the other rises.
fn cut<B: Backend, A: Read + Seek>(
    parts: &[Part],
    track: &AudioTrack,
    data: &mut A,
    backend: &mut B,
    tick: &mut Tick<'_>,
) -> Result<(Vec<f32>, Vec<usize>), ExportError> {
    let rate = i64::from(track.rate.max(1));
    let mut pcm: Vec<f32> = Vec::new();
    let mut joins = Vec::new();
    // Frames laid so far, and whether the last part ended straight (no fade, no
    // more of it running on).
    let (mut cursor, mut straight) = (0usize, true);
    for part in parts {
        let at = cursor;
        match *part {
            Part::Silence { us } => {
                cursor += frames(us, rate);
                pcm.resize(pcm.len().max(cursor * 2), 0.0);
                if at > 0 && straight {
                    joins.push(at);
                }
                straight = true;
            }
            Part::Source {
                from_us,
                to_us,
                out_us,
                keep_pitch,
                lead_us,
                tail_us,
                fade_in_us,
                fade_out_us,
            } => {
                // More of the source either side, at the part's speed.
                let speed = (to_us - from_us) as f64 / out_us.max(1) as f64;
                let more = |us: i64| (us as f64 * speed).round() as i64;
                let (from, to) = (from_us - more(lead_us), to_us + more(tail_us));
                let (lead, body, tail) = (
                    frames(lead_us, rate),
                    frames(out_us, rate),
                    frames(tail_us, rate),
                );
                let mut kept = decode(track, (from, to), data, backend, tick)?;
                // At another speed: as long as it plays.
                if out_us == to_us - from_us {
                    kept.resize((lead + body + tail) * 2, 0.0);
                } else {
                    kept = glint_core::retime::retime(&kept, speed, keep_pitch, lead + body + tail);
                }
                fade(
                    &mut kept,
                    frames(fade_in_us, rate),
                    frames(fade_out_us, rate),
                );
                // Nothing laid yet: it is the sound, whole, and no copy is made of it.
                if pcm.is_empty() && at == 0 && lead == 0 {
                    pcm = kept;
                    cursor = body;
                    straight = tail == 0 && fade_out_us == 0;
                    continue;
                }
                // Its own place starts at `at`; its lead plays before.
                let start = at.saturating_sub(lead);
                let skip = lead - (at - start);
                let end = start + kept.len() / 2 - skip;
                if pcm.len() < end * 2 {
                    pcm.resize(end * 2, 0.0);
                }
                for (o, s) in pcm[start * 2..end * 2].iter_mut().zip(&kept[skip * 2..]) {
                    *o += s;
                }
                cursor = at + body;
                if at > 0 && straight && lead == 0 && fade_in_us == 0 {
                    joins.push(at);
                }
                straight = tail == 0 && fade_out_us == 0;
            }
        }
    }
    pcm.resize(cursor * 2, 0.0);
    Ok((pcm, joins))
}

/// `track`'s sound from clip time `from_us` to `to_us`, stereo; silence where the
/// track has none.
fn decode<B: Backend, A: Read + Seek>(
    track: &AudioTrack,
    (from_us, to_us): (i64, i64),
    data: &mut A,
    backend: &mut B,
    tick: &mut Tick<'_>,
) -> Result<Vec<f32>, ExportError> {
    let rate = i64::from(track.rate.max(1));
    let ts = i64::from(track.timescale.max(1));
    let skip = track.skip as i64;
    let delay = track.delay_ms as i64 * 1000;
    let starts = |s: &glint_mux::mp4::SampleInfo| (s.time as i64 - skip) * US / ts + delay;
    let want = frames(to_us - from_us, rate);
    let samples = &track.samples;
    let covering = samples.partition_point(|s| starts(s) <= from_us);
    let first = covering.saturating_sub(2);
    let mut decoder = backend.audio_decoder(track)?;
    let mut got_from = samples.get(first).map_or(from_us, starts);
    // Room for all of it at once, the packets either side too: grown as it came, the
    // sound would be held twice over at each step.
    let early = frames(from_us - got_from, rate);
    let mut got: Vec<f32> = Vec::with_capacity((early + want + 2 * PACKET) * 2);
    if covering == 0 {
        // The track starts after this part does: silence first.
        let lead = frames(got_from - from_us, rate).min(want);
        got.extend(std::iter::repeat_n(0.0, lead * 2));
        got_from = from_us;
    }
    let mut i = first;
    while i < samples.len() && got.len() / 2 < want + frames(from_us - got_from, rate) {
        let mut sound = decoder.decode(&read_sample(data, &samples[i])?)?;
        // A packet lasts shorter or longer than its sound where the track was started
        // anew, so that what follows is in time.
        if sound.len() == PACKET * 2 {
            let lasts = i64::from(samples[i].duration) * rate / ts;
            let lasts = usize::try_from(lasts).unwrap_or(PACKET).min(early + want);
            sound.resize(lasts * 2, 0.0);
        }
        got.extend(sound);
        i += 1;
        if i.is_multiple_of(PACKETS_AT_ONCE) {
            tick(0)?;
        }
    }
    let drop = frames(from_us - got_from, rate).min(got.len() / 2);
    got.drain(..drop * 2);
    got.resize(want * 2, 0.0);
    Ok(got)
}

/// Stereo `pcm` rising from silence over its first `rise` frames and falling to
/// it over its last `fall`, on equal-power curves: two sounds crossing
/// keep their loudness.
pub fn fade(pcm: &mut [f32], rise: usize, fall: usize) {
    let n = pcm.len() / 2;
    let quarter = std::f32::consts::FRAC_PI_2;
    let (rise, fall) = (rise.min(n), fall.min(n));
    for f in 0..rise {
        let g = (quarter * (f as f32 + 0.5) / rise as f32).sin();
        pcm[f * 2] *= g;
        pcm[f * 2 + 1] *= g;
    }
    for f in 0..fall {
        let g = (quarter * (f as f32 + 0.5) / fall as f32).cos();
        let at = n - fall + f;
        pcm[at * 2] *= g;
        pcm[at * 2 + 1] *= g;
    }
}

/// Mixed sound encoded into track `id` of the export, played by default if `enabled`.
fn encode_track<B: Backend>(
    pcm: &[f32],
    track: &AudioTrack,
    backend: &mut B,
    (id, enabled): (u32, bool),
    tick: &mut Tick<'_>,
) -> Result<AudioReady, ExportError> {
    let mut encoder = backend.audio_encoder()?;
    let info = encoder.info();
    let entry = aac::sample_entry(&info)
        .map_err(|e| ExportError::Encode(EncodeError::Backend(e.to_string())))?;
    // One packet of lead-in for AAC's overlap, then the sound, padded to whole
    // packets.
    let packet = PACKET * 2;
    let mut packets = encoder.encode(&vec![0.0; packet])?;
    for some in pcm.chunks(packet * PACKETS_AT_ONCE) {
        packets.extend(encoder.encode(some)?);
        tick(0)?;
    }
    let short = pcm.len().next_multiple_of(packet) - pcm.len();
    packets.extend(encoder.encode(&vec![0.0; short + packet])?);
    let packet_us = PACKET as i64 * US / i64::from(info.rate.max(1));
    let samples = packets
        .into_iter()
        .filter(|p| p.frame >= 0)
        .map(|p| {
            let starts = p.frame * US / i64::from(info.rate.max(1)) - packet_us;
            (
                starts,
                Sample {
                    data: p.data,
                    duration: PACKET as u32,
                    sync: true,
                },
            )
        })
        .collect();
    Ok(AudioReady {
        config: TrackConfig {
            id,
            media: Media::Audio {
                channels: info.channels,
                rate: info.rate,
            },
            timescale: info.rate,
            sample_entry: entry.sample_entry,
            config_box: entry.config_box,
            config: entry.config,
            name: track.name.clone(),
            edit: Edit::Skip(PACKET as u64),
            enabled,
        },
        samples,
        encoder: Some((info, encoder.backend())),
        next: 0,
        decode_time: 0,
    })
}

/// Frames of a crossing held at a time: each chunk decodes both runs
/// again from a keyframe, so fewer means less memory and more decoding.
const MIX_CHUNK: u64 = 8;

/// Frames at `rate` in `us` microseconds (none for less than nothing).
fn frames(us: i64, rate: i64) -> usize {
    usize::try_from((us * rate + US / 2) / US).unwrap_or(0)
}
