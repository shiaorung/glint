//! Fragmented MP4 reading, enough to verify what the writer produced and to drive
//! later playback and editing: the video track and every audio track, each sample's
//! time, size, position and sync flag, edit lists, and the random-access table.

use std::collections::HashMap;

use glint_core::media::{AudioCodec, Codec};

/// Why a file could not be read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Mp4Error {
    /// A box runs past the end of the data.
    #[error("truncated at byte {0}")]
    Truncated(u64),
    /// A required box is absent.
    #[error("no `{0}` box")]
    Missing(&'static str),
    /// Valid MP4, but not something Glint writes.
    #[error("unsupported: {0}")]
    Unsupported(String),
}

/// The video track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackInfo {
    /// Track id.
    pub id: u32,
    /// Media time the presentation starts at (edit list), track ticks.
    pub skip: u64,
    /// How long after the presentation starts the track does (empty edits), ms.
    pub delay_ms: u64,
    /// Codec, from the sample entry.
    pub codec: Codec,
    /// Sample entry name.
    pub sample_entry: [u8; 4],
    /// Width from the sample entry.
    pub width: u32,
    /// Height from the sample entry.
    pub height: u32,
    /// Ticks per second.
    pub timescale: u32,
    /// Configuration box payload (`avcC`, `hvcC` or `av1C`).
    pub config: Vec<u8>,
    /// Color from `colr nclx`: primaries, transfer, matrix, full range.
    pub color: Option<(u16, u16, u16, bool)>,
}

/// One sample's place in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleInfo {
    /// Decode (and presentation) time, track ticks.
    pub time: u64,
    /// Duration, track ticks.
    pub duration: u32,
    /// Byte offset in the file.
    pub offset: u64,
    /// Byte size.
    pub size: u32,
    /// A sync sample.
    pub sync: bool,
}

/// An audio track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioTrack {
    /// Track id.
    pub id: u32,
    /// Codec, from the sample entry.
    pub codec: AudioCodec,
    /// Sample entry name (`mp4a` or `ipcm`).
    pub sample_entry: [u8; 4],
    /// Channels.
    pub channels: u16,
    /// Frames per second, from the sample entry.
    pub rate: u32,
    /// Ticks per second.
    pub timescale: u32,
    /// Configuration box body (`esds` or `pcmC`), version and flags included.
    pub config: Vec<u8>,
    /// Handler name.
    pub name: String,
    /// Media time the presentation starts at (edit list), track ticks.
    pub skip: u64,
    /// How long after the presentation starts the track does (empty edits), ms.
    pub delay_ms: u64,
    /// Played by default.
    pub enabled: bool,
    /// Every sample, in order.
    pub samples: Vec<SampleInfo>,
}

impl AudioTrack {
    /// Sum of every sample's duration minus the skipped start, seconds.
    pub fn duration_seconds(&self) -> f64 {
        let ticks: u64 = self.samples.iter().map(|s| u64::from(s.duration)).sum();
        ticks.saturating_sub(self.skip) as f64 / f64::from(self.timescale.max(1))
    }
}

/// A parsed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Major brand from `ftyp`.
    pub brand: [u8; 4],
    /// The video track.
    pub track: TrackInfo,
    /// Audio tracks, in file order.
    pub audio: Vec<AudioTrack>,
    /// Length from `mehd`, ms.
    pub duration_ms: u64,
    /// Every video sample, in order.
    pub samples: Vec<SampleInfo>,
    /// Fragments (`moof` boxes).
    pub fragments: u32,
    /// `mfra` entries for the video track: time in track ticks, `moof` offset.
    pub random_access: Vec<(u64, u64)>,
}

impl File {
    /// A sample's bytes, borrowed from the file data.
    pub fn sample_data<'a>(&self, data: &'a [u8], sample: &SampleInfo) -> &'a [u8] {
        let start = sample.offset as usize;
        data.get(start..start.saturating_add(sample.size as usize))
            .unwrap_or(&[])
    }

    /// Sum of every video sample's duration, seconds.
    pub fn duration_seconds(&self) -> f64 {
        let ticks: u64 = self.samples.iter().map(|s| u64::from(s.duration)).sum();
        ticks as f64 / f64::from(self.track.timescale.max(1))
    }
}

/// One box: its name, where its body starts, and the body.
struct Mp4Box<'a> {
    name: [u8; 4],
    start: u64,
    body: &'a [u8],
}

/// The boxes in `data`, which starts at file offset `base`.
fn boxes(data: &[u8], base: u64) -> Result<Vec<Mp4Box<'_>>, Mp4Error> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let at = base + pos as u64;
        let size32 = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);
        let mut name = [0u8; 4];
        name.copy_from_slice(&data[pos + 4..pos + 8]);
        let (header, size) = match size32 {
            0 => (8, (data.len() - pos) as u64),
            1 => {
                let large = data.get(pos + 8..pos + 16).ok_or(Mp4Error::Truncated(at))?;
                (16, u64::from_be_bytes(large.try_into().unwrap_or([0; 8])))
            }
            n => (8, u64::from(n)),
        };
        let end = pos
            .checked_add(usize::try_from(size).map_err(|_| Mp4Error::Truncated(at))?)
            .filter(|end| *end <= data.len() && size >= header)
            .ok_or(Mp4Error::Truncated(at))?;
        out.push(Mp4Box {
            name,
            start: at,
            body: &data[pos + header as usize..end],
        });
        pos = end;
    }
    Ok(out)
}

fn child<'a>(data: &'a [u8], base: u64, name: [u8; 4]) -> Result<Mp4Box<'a>, Mp4Error> {
    find(data, base, name)?.ok_or(Mp4Error::Missing(missing_name(name)))
}

fn find<'a>(data: &'a [u8], base: u64, name: [u8; 4]) -> Result<Option<Mp4Box<'a>>, Mp4Error> {
    Ok(boxes(data, base)?.into_iter().find(|b| b.name == name))
}

fn missing_name(name: [u8; 4]) -> &'static str {
    match &name {
        b"moov" => "moov",
        b"trak" => "trak",
        b"tkhd" => "tkhd",
        b"mdia" => "mdia",
        b"mdhd" => "mdhd",
        b"hdlr" => "hdlr",
        b"minf" => "minf",
        b"stbl" => "stbl",
        b"stsd" => "stsd",
        b"mvex" => "mvex",
        b"traf" => "traf",
        b"tfhd" => "tfhd",
        b"trun" => "trun",
        b"ftyp" => "ftyp",
        _ => "box",
    }
}

/// Cursor over big-endian fields of one box body.
struct Fields<'a> {
    data: &'a [u8],
    pos: usize,
    at: u64,
}

impl<'a> Fields<'a> {
    fn new(b: &Mp4Box<'a>) -> Self {
        Self {
            data: b.body,
            pos: 0,
            at: b.start,
        }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], Mp4Error> {
        let out = self
            .data
            .get(self.pos..self.pos + n)
            .ok_or(Mp4Error::Truncated(self.at))?;
        self.pos += n;
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, Mp4Error> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, Mp4Error> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, Mp4Error> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, Mp4Error> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_be_bytes(a))
    }
    /// Version byte and 24 flag bits.
    fn full(&mut self) -> Result<(u8, u32), Mp4Error> {
        let version = self.u8()?;
        let f = self.take(3)?;
        Ok((
            version,
            (u32::from(f[0]) << 16) | (u32::from(f[1]) << 8) | u32::from(f[2]),
        ))
    }
    /// A 32- or 64-bit field, by box version.
    fn sized(&mut self, version: u8) -> Result<u64, Mp4Error> {
        if version == 1 {
            self.u64()
        } else {
            Ok(u64::from(self.u32()?))
        }
    }
}

enum Parsed {
    Video(TrackInfo),
    Audio(AudioTrack),
}

/// Parses a whole file held in memory.
pub fn read(data: &[u8]) -> Result<File, Mp4Error> {
    let top = boxes(data, 0)?;
    parse(&top, data.len() as u64)
}

/// The boxes [`index`] reads; every other top-level box (the media data) is
/// skipped.
const DESCRIPTIVE: [&[u8; 4]; 4] = [b"ftyp", b"moov", b"moof", b"mfra"];

/// Parses a file's structure from a seekable reader without its media data: only
/// the boxes that describe it are read (`ftyp`, `moov`, every `moof`, `mfra`), so a
/// long clip costs a few hundred kilobytes, not its size. Sample offsets point into
/// the file, as with [`read`]. A box cut short at the end (a file still being
/// written) ends the walk; what came before is kept.
pub fn index<R: std::io::Read + std::io::Seek>(mut reader: R) -> Result<File, Mp4Error> {
    use std::io::SeekFrom;
    let end = reader
        .seek(SeekFrom::End(0))
        .map_err(|_| Mp4Error::Truncated(0))?;
    let mut owned: Vec<(u64, [u8; 4], Vec<u8>)> = Vec::new();
    let mut pos = 0u64;
    while pos + 8 <= end {
        let mut head = [0u8; 16];
        if reader.seek(SeekFrom::Start(pos)).is_err() || reader.read_exact(&mut head[..8]).is_err()
        {
            break;
        }
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let mut name = [0u8; 4];
        name.copy_from_slice(&head[4..8]);
        let (header, size) = match size32 {
            0 => (8u64, end - pos),
            1 => {
                if reader.read_exact(&mut head[8..16]).is_err() {
                    break;
                }
                let mut large = [0u8; 8];
                large.copy_from_slice(&head[8..16]);
                (16, u64::from_be_bytes(large))
            }
            n => (8, u64::from(n)),
        };
        // The walk keeps `pos + 8 <= end`: the room left cannot underflow, and a
        // size past it cannot wrap round to an earlier box.
        if size < header || size > end - pos {
            break;
        }
        if DESCRIPTIVE.contains(&&name) {
            let len = usize::try_from(size - header).map_err(|_| Mp4Error::Truncated(pos))?;
            let mut body = vec![0u8; len];
            if reader.read_exact(&mut body).is_err() {
                break;
            }
            // `body_offset` reads bodies as behind an 8-byte header; only media
            // data ever has a large one.
            owned.push((pos, name, body));
        }
        pos += size;
    }
    let top: Vec<Mp4Box<'_>> = owned
        .iter()
        .map(|(start, name, body)| Mp4Box {
            name: *name,
            start: *start,
            body,
        })
        .collect();
    parse(&top, end)
}

/// `end`: the file's length, which every sample's bytes lie within.
fn parse(top: &[Mp4Box<'_>], end: u64) -> Result<File, Mp4Error> {
    let ftyp = top
        .iter()
        .find(|b| &b.name == b"ftyp")
        .ok_or(Mp4Error::Missing("ftyp"))?;
    let mut brand = [0u8; 4];
    brand.copy_from_slice(ftyp.body.get(..4).ok_or(Mp4Error::Truncated(0))?);
    let moov = top
        .iter()
        .find(|b| &b.name == b"moov")
        .ok_or(Mp4Error::Missing("moov"))?;
    let base = body_offset(moov);
    let mut video = None;
    let mut audio = Vec::new();
    for trak in boxes(moov.body, base)?
        .into_iter()
        .filter(|b| &b.name == b"trak")
    {
        match read_trak(&trak)? {
            Parsed::Video(track) if video.is_none() => video = Some(track),
            Parsed::Video(_) => return Err(Mp4Error::Unsupported("two video tracks".into())),
            Parsed::Audio(track) => audio.push(track),
        }
    }
    let track = video.ok_or(Mp4Error::Missing("trak"))?;
    let mvex = child(moov.body, base, *b"mvex")?;
    let duration_ms = match find(mvex.body, body_offset(&mvex), *b"mehd")? {
        Some(mehd) => {
            let mut f = Fields::new(&mehd);
            let (version, _) = f.full()?;
            f.sized(version)?
        }
        None => 0,
    };

    let mut samples: HashMap<u32, Vec<SampleInfo>> = HashMap::new();
    let mut fragments = 0;
    let mut random_access = Vec::new();
    for b in top {
        match &b.name {
            b"moof" => {
                fragments += 1;
                read_moof(b, &mut samples, end)?;
            }
            b"mfra" => random_access = read_mfra(b, track.id)?,
            _ => {}
        }
    }
    for a in &mut audio {
        a.samples = samples.remove(&a.id).unwrap_or_default();
    }
    Ok(File {
        brand,
        samples: samples.remove(&track.id).unwrap_or_default(),
        track,
        audio,
        duration_ms,
        fragments,
        random_access,
    })
}

fn body_offset(b: &Mp4Box<'_>) -> u64 {
    // Bodies here are always behind an 8-byte header.
    b.start + 8
}

fn read_trak(trak: &Mp4Box<'_>) -> Result<Parsed, Mp4Error> {
    let base = body_offset(trak);
    let tkhd = child(trak.body, base, *b"tkhd")?;
    let mut f = Fields::new(&tkhd);
    let (version, flags) = f.full()?;
    f.take(if version == 1 { 16 } else { 8 })?;
    let id = f.u32()?;
    let enabled = flags & 0x1 != 0;

    // Empty edits delay the track (movie ms); the first real edit says where its
    // media starts (track ticks).
    let (mut skip, mut delay_ms) = (0, 0);
    if let Some(edts) = find(trak.body, base, *b"edts")?
        && let Some(elst) = find(edts.body, body_offset(&edts), *b"elst")?
    {
        let mut f = Fields::new(&elst);
        let (version, _) = f.full()?;
        let empty = if version == 1 {
            u64::MAX
        } else {
            u64::from(u32::MAX)
        };
        for _ in 0..f.u32()? {
            let segment = f.sized(version)?;
            let media_time = f.sized(version)?;
            f.u32()?; // rate
            if media_time == empty {
                delay_ms += segment;
            } else {
                skip = media_time;
                break;
            }
        }
    }

    let mdia = child(trak.body, base, *b"mdia")?;
    let mdhd = child(mdia.body, body_offset(&mdia), *b"mdhd")?;
    let mut f = Fields::new(&mdhd);
    let (version, _) = f.full()?;
    f.take(if version == 1 { 16 } else { 8 })?;
    let timescale = f.u32()?;
    let hdlr = child(mdia.body, body_offset(&mdia), *b"hdlr")?;
    let mut f = Fields::new(&hdlr);
    f.full()?;
    f.u32()?;
    let handler = f.take(4)?;
    let audio = handler == b"soun";
    f.take(12)?;
    let rest = f.take(f.data.len() - f.pos)?;
    let name = String::from_utf8_lossy(rest.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();

    let minf = child(mdia.body, body_offset(&mdia), *b"minf")?;
    let stbl = child(minf.body, body_offset(&minf), *b"stbl")?;
    let stsd = child(stbl.body, body_offset(&stbl), *b"stsd")?;
    let entries = stsd.body.get(8..).ok_or(Mp4Error::Truncated(stsd.start))?;
    let entry = boxes(entries, body_offset(&stsd) + 8)?
        .into_iter()
        .next()
        .ok_or(Mp4Error::Missing("sample entry"))?;
    let mut sample_entry = [0u8; 4];
    sample_entry.copy_from_slice(&entry.name);
    if audio {
        read_audio_entry(
            &entry,
            sample_entry,
            id,
            timescale,
            name,
            (skip, delay_ms),
            enabled,
        )
    } else {
        read_video_entry(&entry, sample_entry, id, timescale, (skip, delay_ms))
    }
}

/// A sample entry this reader does not know.
fn unsupported(sample_entry: [u8; 4]) -> Mp4Error {
    Mp4Error::Unsupported(format!(
        "sample entry {}",
        String::from_utf8_lossy(&sample_entry)
    ))
}

fn read_video_entry(
    entry: &Mp4Box<'_>,
    sample_entry: [u8; 4],
    id: u32,
    timescale: u32,
    (skip, delay_ms): (u64, u64),
) -> Result<Parsed, Mp4Error> {
    let codec = match &sample_entry {
        b"avc1" | b"avc3" => Codec::H264,
        b"hvc1" | b"hev1" => Codec::Hevc,
        b"av01" => Codec::Av1,
        other => return Err(unsupported(*other)),
    };
    let mut f = Fields::new(entry);
    f.take(24)?;
    let width = u32::from(f.u16()?);
    let height = u32::from(f.u16()?);
    let children = entry
        .body
        .get(78..)
        .ok_or(Mp4Error::Truncated(entry.start))?;
    let mut config = None;
    let mut color = None;
    for b in boxes(children, body_offset(entry) + 78)? {
        match &b.name {
            b"avcC" | b"hvcC" | b"av1C" => config = Some(b.body.to_vec()),
            b"colr" if b.body.get(..4) == Some(b"nclx") => {
                let mut f = Fields::new(&b);
                f.take(4)?;
                color = Some((f.u16()?, f.u16()?, f.u16()?, f.u8()? & 0x80 != 0));
            }
            _ => {}
        }
    }
    Ok(Parsed::Video(TrackInfo {
        id,
        skip,
        delay_ms,
        codec,
        sample_entry,
        width,
        height,
        timescale,
        config: config.ok_or(Mp4Error::Missing("codec configuration"))?,
        color,
    }))
}

fn read_audio_entry(
    entry: &Mp4Box<'_>,
    sample_entry: [u8; 4],
    id: u32,
    timescale: u32,
    name: String,
    (skip, delay_ms): (u64, u64),
    enabled: bool,
) -> Result<Parsed, Mp4Error> {
    let (codec, config_box) = match &sample_entry {
        b"mp4a" => (AudioCodec::Aac, *b"esds"),
        b"ipcm" => (AudioCodec::Pcm, *b"pcmC"),
        other => return Err(unsupported(*other)),
    };
    let mut f = Fields::new(entry);
    f.take(16)?;
    let channels = f.u16()?;
    f.take(6)?;
    let rate = f.u32()? >> 16;
    let children = entry
        .body
        .get(28..)
        .ok_or(Mp4Error::Truncated(entry.start))?;
    let config = find(children, body_offset(entry) + 28, config_box)?
        .ok_or(Mp4Error::Missing("codec configuration"))?
        .body
        .to_vec();
    Ok(Parsed::Audio(AudioTrack {
        id,
        codec,
        sample_entry,
        channels,
        rate,
        timescale,
        config,
        name,
        skip,
        delay_ms,
        enabled,
        samples: Vec::new(),
    }))
}

fn read_moof(
    moof: &Mp4Box<'_>,
    samples: &mut HashMap<u32, Vec<SampleInfo>>,
    end: u64,
) -> Result<(), Mp4Error> {
    let moof_start = moof.start;
    for traf in boxes(moof.body, body_offset(moof))?
        .into_iter()
        .filter(|b| &b.name == b"traf")
    {
        let parts = boxes(traf.body, body_offset(&traf))?;
        let tfhd = parts
            .iter()
            .find(|b| &b.name == b"tfhd")
            .ok_or(Mp4Error::Missing("tfhd"))?;
        let mut f = Fields::new(tfhd);
        let (_, flags) = f.full()?;
        let track = f.u32()?;
        let base = if flags & 0x1 != 0 {
            f.u64()?
        } else {
            moof_start
        };
        if flags & 0x2 != 0 {
            f.u32()?;
        }
        let default_duration = if flags & 0x8 != 0 { f.u32()? } else { 0 };
        let default_size = if flags & 0x10 != 0 { f.u32()? } else { 0 };
        let default_flags = if flags & 0x20 != 0 { f.u32()? } else { 0 };

        let out = samples.entry(track).or_default();
        let mut time = match parts.iter().find(|b| &b.name == b"tfdt") {
            Some(tfdt) => {
                let mut f = Fields::new(tfdt);
                let (version, _) = f.full()?;
                f.sized(version)?
            }
            None => out.last().map_or(0, |s| s.time + u64::from(s.duration)),
        };
        let mut offset = base;
        for trun in parts.iter().filter(|b| &b.name == b"trun") {
            let mut f = Fields::new(trun);
            let (_, tflags) = f.full()?;
            let count = f.u32()?;
            if tflags & 0x1 != 0 {
                offset = base.wrapping_add_signed(i64::from(f.u32()? as i32));
            }
            let first_flags = if tflags & 0x4 != 0 {
                Some(f.u32()?)
            } else {
                None
            };
            for i in 0..count {
                let duration = if tflags & 0x100 != 0 {
                    f.u32()?
                } else {
                    default_duration
                };
                let size = if tflags & 0x200 != 0 {
                    f.u32()?
                } else {
                    default_size
                };
                let mut sample_flags = if tflags & 0x400 != 0 {
                    f.u32()?
                } else {
                    default_flags
                };
                if i == 0
                    && let Some(first) = first_flags
                {
                    sample_flags = first;
                }
                if tflags & 0x800 != 0 {
                    f.u32()?; // composition offset
                }
                // A sample's bytes lie in the file: the run ends at one that does
                // not (a file still being written) or at an empty one, which Glint
                // never writes, so a count cannot run on past the data.
                let Some(next) = offset
                    .checked_add(u64::from(size))
                    .filter(|&next| size > 0 && next <= end)
                else {
                    break;
                };
                out.push(SampleInfo {
                    time,
                    duration,
                    offset,
                    size,
                    sync: sample_flags & 0x0001_0000 == 0,
                });
                time = time.saturating_add(u64::from(duration));
                offset = next;
            }
        }
    }
    Ok(())
}

fn read_mfra(mfra: &Mp4Box<'_>, video: u32) -> Result<Vec<(u64, u64)>, Mp4Error> {
    let mut out = Vec::new();
    for tfra in boxes(mfra.body, body_offset(mfra))?
        .into_iter()
        .filter(|b| &b.name == b"tfra")
    {
        let mut f = Fields::new(&tfra);
        let (version, _) = f.full()?;
        let track = f.u32()?;
        let lengths = f.u32()?;
        let count = f.u32()?;
        let skip = |bits: u32| (((lengths >> bits) & 3) + 1) as usize;
        for _ in 0..count {
            let time = f.sized(version)?;
            let offset = f.sized(version)?;
            f.take(skip(4) + skip(2) + skip(0))?;
            if track == video {
                out.push((time, offset));
            }
        }
    }
    Ok(out)
}
