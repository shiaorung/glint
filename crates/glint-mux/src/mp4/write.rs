//! Fragmented MP4 writing: `ftyp` and `moov` up front, then one `moof` + `mdat` per
//! fragment holding a run of samples for each track, then `mfra` for random access.
//! Every fragment is self-contained, so a file cut short after any fragment still
//! plays.

use std::io::{self, Write};

use super::{Edit, Media, Run, TrackConfig, boxed, full_box};

/// Movie timescale for `mvhd`, `mehd` and edit lists: milliseconds.
const MOVIE_TIMESCALE: u32 = 1000;

/// Sample flags: a sync sample that depends on nothing.
const SYNC_FLAGS: u32 = 0x0200_0000;
/// Sample flags: depends on earlier samples, not a sync sample.
const DELTA_FLAGS: u32 = 0x0101_0000;
/// Windows' reader takes a file in pieces of this many bytes. One whose last fragments'
/// header lies across two of them ends there for it, a second or two early.
const PIECE: u64 = 256 * 1024;
/// All audio tracks are alternatives to each other: players pick one.
const AUDIO_GROUP: u16 = 1;

/// Writes tracks as fragmented MP4.
pub struct Writer<W: Write> {
    out: W,
    written: u64,
    tracks: Vec<TrackConfig>,
    sequence: u32,
    random_access: Vec<(u32, u64, u64)>,
}

impl<W: Write> Writer<W> {
    /// Writes `ftyp` and `moov`. `duration_ms` is the presentation's length, for
    /// `mehd` and the edit lists, so players show it before reading every fragment.
    pub fn new(mut out: W, tracks: Vec<TrackConfig>, duration_ms: u64) -> io::Result<Self> {
        let mut head = Vec::new();
        ftyp(&mut head, &tracks);
        moov(&mut head, &tracks, duration_ms);
        out.write_all(&head)?;
        Ok(Self {
            out,
            written: head.len() as u64,
            tracks,
            sequence: 0,
            random_access: Vec::new(),
        })
    }

    /// Writes one fragment: a `traf` per non-empty run, data in run order.
    pub fn fragment(&mut self, runs: &[Run<'_>]) -> io::Result<()> {
        let runs: Vec<&Run<'_>> = runs.iter().filter(|r| !r.samples.is_empty()).collect();
        if runs.is_empty() {
            return Ok(());
        }
        self.sequence += 1;
        let payload: u64 = runs
            .iter()
            .flat_map(|r| r.samples.iter())
            .map(|s| s.data.len() as u64)
            .sum();
        let mdat_header = if payload + 8 > u64::from(u32::MAX) {
            16
        } else {
            8
        };
        let moof = moof(self.sequence, &runs, mdat_header);
        self.keep_whole(moof.len() as u64 + mdat_header)?;
        for run in &runs {
            let video = self
                .tracks
                .iter()
                .any(|t| t.id == run.track && matches!(t.media, Media::Video { .. }));
            if video && run.samples[0].sync {
                self.random_access
                    .push((run.track, run.decode_time, self.written));
            }
        }
        self.out.write_all(&moof)?;
        if mdat_header == 16 {
            self.out.write_all(&1u32.to_be_bytes())?;
            self.out.write_all(b"mdat")?;
            self.out.write_all(&(payload + 16).to_be_bytes())?;
        } else {
            self.out.write_all(&((payload + 8) as u32).to_be_bytes())?;
            self.out.write_all(b"mdat")?;
        }
        for run in &runs {
            for sample in run.samples {
                self.out.write_all(&sample.data)?;
            }
        }
        self.written += moof.len() as u64 + mdat_header + payload;
        Ok(())
    }

    /// Leaves room, in a box readers pass over, where the `header` bytes coming next
    /// would lie across two of Windows' pieces ([`PIECE`]).
    fn keep_whole(&mut self, header: u64) -> io::Result<()> {
        let left = PIECE - self.written % PIECE;
        if header <= left || header > PIECE {
            return Ok(());
        }
        let mut free = Vec::new();
        boxed(&mut free, *b"free", |b| {
            b.resize(b.len() + (left as usize).saturating_sub(8), 0);
        });
        self.out.write_all(&free)?;
        self.written += free.len() as u64;
        Ok(())
    }

    /// Writes `mfra` (random access for the video track) and returns the output and
    /// the bytes written.
    pub fn finish(mut self) -> io::Result<(W, u64)> {
        let mut mfra = Vec::new();
        let video: Vec<u32> = self
            .tracks
            .iter()
            .filter(|t| matches!(t.media, Media::Video { .. }))
            .map(|t| t.id)
            .collect();
        boxed(&mut mfra, *b"mfra", |b| {
            for id in &video {
                full_box(b, *b"tfra", 1, 0, |b| {
                    let entries: Vec<_> =
                        self.random_access.iter().filter(|e| e.0 == *id).collect();
                    b.extend_from_slice(&id.to_be_bytes());
                    b.extend_from_slice(&0u32.to_be_bytes()); // 1-byte traf, trun, sample numbers
                    b.extend_from_slice(&(entries.len() as u32).to_be_bytes());
                    for (_, time, offset) in entries {
                        b.extend_from_slice(&time.to_be_bytes());
                        b.extend_from_slice(&offset.to_be_bytes());
                        b.extend_from_slice(&[1, 1, 1]);
                    }
                });
            }
            full_box(b, *b"mfro", 0, 0, |b| {
                // Patched below: the size of the whole mfra box.
                b.extend_from_slice(&0u32.to_be_bytes());
            });
        });
        let size = mfra.len() as u32;
        let at = mfra.len() - 4;
        mfra[at..].copy_from_slice(&size.to_be_bytes());
        self.out.write_all(&mfra)?;
        self.out.flush()?;
        Ok((self.out, self.written + mfra.len() as u64))
    }
}

fn ftyp(out: &mut Vec<u8>, tracks: &[TrackConfig]) {
    boxed(out, *b"ftyp", |b| {
        b.extend_from_slice(b"isom");
        b.extend_from_slice(&0x200u32.to_be_bytes());
        b.extend_from_slice(b"isom");
        b.extend_from_slice(b"iso6");
        b.extend_from_slice(b"mp41");
        if tracks.iter().any(|t| &t.sample_entry == b"av01") {
            b.extend_from_slice(b"av01");
        }
    });
}

fn matrix(b: &mut Vec<u8>) {
    for v in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
        b.extend_from_slice(&v.to_be_bytes());
    }
}

fn moov(out: &mut Vec<u8>, tracks: &[TrackConfig], duration_ms: u64) {
    boxed(out, *b"moov", |b| {
        full_box(b, *b"mvhd", 0, 0, |b| {
            b.extend_from_slice(&[0; 8]); // creation, modification
            b.extend_from_slice(&MOVIE_TIMESCALE.to_be_bytes());
            b.extend_from_slice(&0u32.to_be_bytes()); // duration: in mehd
            b.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate 1.0
            b.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
            b.extend_from_slice(&[0; 10]);
            matrix(b);
            b.extend_from_slice(&[0; 24]); // pre_defined
            let next = tracks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
            b.extend_from_slice(&next.to_be_bytes());
        });
        for track in tracks {
            trak(b, track, duration_ms);
        }
        boxed(b, *b"mvex", |b| {
            full_box(b, *b"mehd", 1, 0, |b| {
                b.extend_from_slice(&duration_ms.to_be_bytes());
            });
            for track in tracks {
                full_box(b, *b"trex", 0, 0, |b| {
                    b.extend_from_slice(&track.id.to_be_bytes());
                    b.extend_from_slice(&1u32.to_be_bytes()); // sample description 1
                    b.extend_from_slice(&[0; 12]); // default duration, size, flags
                });
            }
        });
    });
}

fn trak(b: &mut Vec<u8>, track: &TrackConfig, duration_ms: u64) {
    let audio = matches!(track.media, Media::Audio { .. });
    boxed(b, *b"trak", |b| {
        // enabled | in movie | in preview; a disabled track stays in the movie.
        let flags = if track.enabled { 0x7 } else { 0x6 };
        full_box(b, *b"tkhd", 0, flags, |b| {
            b.extend_from_slice(&[0; 8]);
            b.extend_from_slice(&track.id.to_be_bytes());
            b.extend_from_slice(&[0; 4]); // reserved
            b.extend_from_slice(&0u32.to_be_bytes()); // duration
            b.extend_from_slice(&[0; 8]); // reserved
            b.extend_from_slice(&0u16.to_be_bytes()); // layer
            let group = if audio { AUDIO_GROUP } else { 0 };
            b.extend_from_slice(&group.to_be_bytes());
            let volume: u16 = if audio { 0x0100 } else { 0 };
            b.extend_from_slice(&volume.to_be_bytes());
            b.extend_from_slice(&[0; 2]);
            matrix(b);
            let (w, h) = match track.media {
                Media::Video { width, height, .. } => (width, height),
                Media::Audio { .. } => (0, 0),
            };
            b.extend_from_slice(&(w << 16).to_be_bytes());
            b.extend_from_slice(&(h << 16).to_be_bytes());
        });
        // Entries: (segment duration in movie ms, media time in track ticks; -1 is
        // an empty edit). A sound's lasts to its end, written 0 in a fragmented file:
        // of a track with a length here Windows' reader gives no sound at all.
        let rest = |ms: u64| if audio { 0 } else { ms };
        let entries: Vec<(u64, i64)> = match track.edit {
            Edit::None => Vec::new(),
            Edit::Skip(ticks) => {
                vec![(rest(duration_ms), i64::try_from(ticks).unwrap_or(i64::MAX))]
            }
            Edit::Delay(ms) => vec![(ms, -1), (rest(duration_ms.saturating_sub(ms)), 0)],
        };
        if !entries.is_empty() {
            boxed(b, *b"edts", |b| {
                full_box(b, *b"elst", 1, 0, |b| {
                    b.extend_from_slice(&(entries.len() as u32).to_be_bytes());
                    for (segment, media_time) in &entries {
                        b.extend_from_slice(&segment.to_be_bytes());
                        b.extend_from_slice(&media_time.to_be_bytes());
                        b.extend_from_slice(&1u16.to_be_bytes()); // rate 1.0
                        b.extend_from_slice(&0u16.to_be_bytes());
                    }
                });
            });
        }
        boxed(b, *b"mdia", |b| {
            full_box(b, *b"mdhd", 0, 0, |b| {
                b.extend_from_slice(&[0; 8]);
                b.extend_from_slice(&track.timescale.to_be_bytes());
                b.extend_from_slice(&0u32.to_be_bytes());
                b.extend_from_slice(&0x55c4u16.to_be_bytes()); // language "und"
                b.extend_from_slice(&[0; 2]);
            });
            full_box(b, *b"hdlr", 0, 0, |b| {
                b.extend_from_slice(&[0; 4]);
                b.extend_from_slice(if audio { b"soun" } else { b"vide" });
                b.extend_from_slice(&[0; 12]);
                b.extend_from_slice(track.name.as_bytes());
                b.push(0);
            });
            boxed(b, *b"minf", |b| {
                if audio {
                    full_box(b, *b"smhd", 0, 0, |b| b.extend_from_slice(&[0; 4]));
                } else {
                    full_box(b, *b"vmhd", 0, 1, |b| b.extend_from_slice(&[0; 8]));
                }
                boxed(b, *b"dinf", |b| {
                    full_box(b, *b"dref", 0, 0, |b| {
                        b.extend_from_slice(&1u32.to_be_bytes());
                        full_box(b, *b"url ", 0, 1, |_| {});
                    });
                });
                boxed(b, *b"stbl", |b| {
                    full_box(b, *b"stsd", 0, 0, |b| {
                        b.extend_from_slice(&1u32.to_be_bytes());
                        match track.media {
                            Media::Video {
                                width,
                                height,
                                color,
                            } => {
                                video_entry(b, track, width, height, color);
                            }
                            Media::Audio { channels, rate } => {
                                audio_entry(b, track, channels, rate);
                            }
                        }
                    });
                    for name in [*b"stts", *b"stsc", *b"stco"] {
                        full_box(b, name, 0, 0, |b| b.extend_from_slice(&0u32.to_be_bytes()));
                    }
                    full_box(b, *b"stsz", 0, 0, |b| b.extend_from_slice(&[0; 8]));
                });
            });
        });
    });
}

fn video_entry(
    b: &mut Vec<u8>,
    track: &TrackConfig,
    width: u32,
    height: u32,
    color: glint_core::media::Color,
) {
    boxed(b, track.sample_entry, |b| {
        b.extend_from_slice(&[0; 6]);
        b.extend_from_slice(&1u16.to_be_bytes()); // data_reference_index
        b.extend_from_slice(&[0; 16]);
        b.extend_from_slice(&(width as u16).to_be_bytes());
        b.extend_from_slice(&(height as u16).to_be_bytes());
        b.extend_from_slice(&0x0048_0000u32.to_be_bytes()); // 72 dpi
        b.extend_from_slice(&0x0048_0000u32.to_be_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&1u16.to_be_bytes()); // frame_count
        let mut name = [0u8; 32];
        name[0] = 5;
        name[1..6].copy_from_slice(b"Glint");
        b.extend_from_slice(&name);
        b.extend_from_slice(&0x0018u16.to_be_bytes()); // depth
        b.extend_from_slice(&(-1i16).to_be_bytes());
        boxed(b, track.config_box, |b| b.extend_from_slice(&track.config));
        // What the encoder was set up to write, as its VUI declares it too.
        let (primaries, transfer, matrix, full) = color.codes();
        boxed(b, *b"colr", |b| {
            b.extend_from_slice(b"nclx");
            b.extend_from_slice(&primaries.to_be_bytes());
            b.extend_from_slice(&transfer.to_be_bytes());
            b.extend_from_slice(&matrix.to_be_bytes());
            b.push(if full { 0x80 } else { 0 });
        });
    });
}

fn audio_entry(b: &mut Vec<u8>, track: &TrackConfig, channels: u16, rate: u32) {
    boxed(b, track.sample_entry, |b| {
        b.extend_from_slice(&[0; 6]);
        b.extend_from_slice(&1u16.to_be_bytes()); // data_reference_index
        b.extend_from_slice(&[0; 8]); // reserved
        b.extend_from_slice(&channels.to_be_bytes());
        b.extend_from_slice(&16u16.to_be_bytes()); // sample size
        b.extend_from_slice(&[0; 4]); // pre_defined, reserved
        b.extend_from_slice(&(rate.min(0xffff) << 16).to_be_bytes());
        boxed(b, track.config_box, |b| b.extend_from_slice(&track.config));
    });
}

fn moof(sequence: u32, runs: &[&Run<'_>], mdat_header: u64) -> Vec<u8> {
    let mut out = Vec::new();
    let mut offsets_at = Vec::new();
    boxed(&mut out, *b"moof", |b| {
        full_box(b, *b"mfhd", 0, 0, |b| {
            b.extend_from_slice(&sequence.to_be_bytes());
        });
        for run in runs {
            boxed(b, *b"traf", |b| {
                // default-base-is-moof: offsets count from this moof.
                full_box(b, *b"tfhd", 0, 0x02_0000, |b| {
                    b.extend_from_slice(&run.track.to_be_bytes());
                });
                full_box(b, *b"tfdt", 1, 0, |b| {
                    b.extend_from_slice(&run.decode_time.to_be_bytes());
                });
                // data offset, duration, size and flags per sample.
                full_box(b, *b"trun", 0, 0x00_0701, |b| {
                    b.extend_from_slice(&(run.samples.len() as u32).to_be_bytes());
                    offsets_at.push(b.len());
                    b.extend_from_slice(&0u32.to_be_bytes());
                    for sample in run.samples {
                        b.extend_from_slice(&sample.duration.to_be_bytes());
                        b.extend_from_slice(&(sample.data.len() as u32).to_be_bytes());
                        let flags = if sample.sync { SYNC_FLAGS } else { DELTA_FLAGS };
                        b.extend_from_slice(&flags.to_be_bytes());
                    }
                });
            });
        }
    });
    // `boxed` writes in place, so positions are absolute within `out`. Each run's
    // data follows the previous run's in the one `mdat`.
    let mut offset = out.len() as u64 + mdat_header;
    for (at, run) in offsets_at.into_iter().zip(runs) {
        out[at..at + 4].copy_from_slice(&(offset as u32).to_be_bytes());
        offset += run.samples.iter().map(|s| s.data.len() as u64).sum::<u64>();
    }
    out
}
