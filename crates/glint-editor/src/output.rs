//! What an export is called and what its sidecar says, pure.
//!
//! An export of `Clips/<Game>/<stem>.mp4` is `Exports/<Game>/<stem>-edit.mp4`, then
//! `-edit-2`, `-edit-3` for later ones: beside its game's other exports, and named
//! after the clip so it sorts next to it in Explorer. Its sidecar is the clip's,
//! told what changed: its size, length, frames, tracks, markers on the export's own
//! timeline, and the clip it came from.

use std::io::{Read, Seek};

use glint_core::calendar::CivilTime;
use glint_core::edits::EditList;
use glint_core::library::{folder_of, stem_of};
use glint_core::sidecar::{AudioTrack, Sidecar};
use glint_mux::mp4::{File, index};

use crate::export::Exported;
use crate::plan::{Plan, frame_ticks};

/// What a clip's own file says of it, for one whose sidecar was lost: `side` with the
/// clip's length, its pictures' size, rate and codec, and its tracks. `None` when
/// `clip` is no MP4 it can read.
pub fn measure(clip: &mut (impl Read + Seek), side: Sidecar) -> Option<Sidecar> {
    Some(measured(side, &index(clip).ok()?))
}

fn measured(mut side: Sidecar, file: &File) -> Sidecar {
    let track = &file.track;
    let scale = u64::from(track.timescale.max(1));
    let end = file.samples.last().map_or(0, |s| {
        (s.time + u64::from(s.duration)).saturating_sub(track.skip)
    });
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    side.duration_ms = end.saturating_mul(1000) / scale;
    side.video.codec = track.codec;
    (side.video.width, side.video.height) = (track.width, track.height);
    side.video.fps = (scale as f64 / f64::from(frame_ticks(&file.samples))).round() as u32;
    side.video.frames = count(file.samples.len());
    side.video.keyframes = count(file.samples.iter().filter(|s| s.sync).count());
    side.audio = file
        .audio
        .iter()
        .map(|a| AudioTrack {
            name: a.name.clone(),
            codec: a.codec,
            rate: a.rate,
            channels: a.channels,
            default: a.enabled,
            ..AudioTrack::default()
        })
        .collect();
    side
}

/// The library id of output number `n` (from 1) of the clip `source`, named by
/// `tag`: `edit` for an export, the preset's for a share.
pub fn output_id(source: &str, tag: &str, n: u32) -> String {
    let folder = folder_of(source);
    let game = folder.rsplit_once('/').map_or(folder, |(_, g)| g);
    let stem = stem_of(source);
    let number = if n <= 1 {
        String::new()
    } else {
        format!("-{n}")
    };
    format!("Exports/{game}/{stem}-{tag}{number}.mp4")
}

/// A preset's name as a file name's tag: lowercase letters and digits, runs of
/// anything else one `-`; `share` when nothing is left.
pub fn share_tag(preset: &str) -> String {
    let mut tag = String::new();
    for c in preset.chars() {
        if c.is_ascii_alphanumeric() {
            tag.push(c.to_ascii_lowercase());
        } else if !tag.is_empty() && !tag.ends_with('-') {
            tag.push('-');
        }
    }
    let tag = tag.trim_end_matches('-');
    if tag.is_empty() {
        "share".to_owned()
    } else {
        tag.to_owned()
    }
}

/// What the export's files are called, and who wrote them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    /// The clip's library id.
    pub source_id: String,
    /// The export video's file name.
    pub file: String,
    /// Its thumbnail's file name, if one was written.
    pub thumbnail: Option<String>,
    /// Its peaks file's name, if one was written.
    pub peaks: Option<String>,
    /// The Glint version.
    pub written_by: String,
}

/// The export's sidecar, from the clip's.
pub fn sidecar(
    source: &Sidecar,
    plan: &Plan,
    edits: &EditList,
    done: &Exported,
    made: Made,
) -> Sidecar {
    let first_ms = edits.pieces.first().map_or(0, |p| p.from_us / 1000);
    let shift_s = i64::try_from(first_ms / 1000).unwrap_or(0);
    let started_local = CivilTime::parse(&source.started_local)
        .map_or(source.started_local.clone(), |c| {
            c.minus_seconds(-shift_s).to_string()
        });
    let mut video = source.video.clone();
    if edits.webcam
        && let Some(w) = &source.webcam
    {
        video.codec = w.codec;
        video.encoder = w.encoder.clone();
    }
    video.width = plan.size.0;
    video.height = plan.size.1;
    video.fps = plan.settings.fps;
    video.frames = u32::try_from(done.frames).unwrap_or(u32::MAX);
    video.keyframes = u32::try_from(done.keyframes).unwrap_or(u32::MAX);
    let audio = plan
        .audio
        .iter()
        .filter_map(|out| {
            let mut track = source.audio.get(out.track)?.clone();
            if !out.also.is_empty() {
                // Several tracks made one (a rebuilt mix, or a share's one track):
                // it lists the sources heard in it.
                let heard: Vec<&glint_core::sidecar::AudioTrack> = (out.volume > 0.0)
                    .then_some(out.track)
                    .into_iter()
                    .chain(out.also.iter().map(|(j, _)| *j))
                    .filter_map(|j| source.audio.get(j))
                    .collect();
                let mut sources: Vec<String> = Vec::new();
                for s in heard.iter().flat_map(|t| &t.sources) {
                    if !sources.contains(s) {
                        sources.push(s.clone());
                    }
                }
                if track.role != glint_core::config::TrackRole::Mix {
                    track.role = glint_core::config::TrackRole::Mix;
                    let names: Vec<&str> = heard.iter().map(|t| t.name.as_str()).collect();
                    track.name = names.join(" + ");
                }
                track.sources = sources;
            }
            if out.copy.is_none()
                && let Some((info, backend)) = &done.audio_encoder
            {
                track.codec = info.codec;
                track.rate = info.rate;
                track.channels = info.channels;
                track.bitrate_kbps = info.bitrate / 1000;
                track.encoder = backend.clone();
            }
            Some(track)
        })
        .collect();
    let mut markers: Vec<u64> = edits
        .markers
        .iter()
        .flat_map(|&us| edits.timeline_of(us))
        .map(|us| us / 1000)
        .collect();
    markers.sort_unstable();
    markers.dedup();
    Sidecar {
        file: made.file,
        game: source.game.clone(),
        started_unix_ms: source
            .started_unix_ms
            .saturating_add(i64::try_from(first_ms).unwrap_or(0)),
        started_local,
        duration_ms: done.duration_ms,
        requested_ms: done.duration_ms,
        video,
        audio,
        webcam: None,
        thumbnail: made.thumbnail,
        peaks: made.peaks,
        markers,
        written_by: made.written_by,
        title: source.title.clone(),
        favorite: false,
        tags: source.tags.clone(),
        // A new file: never opened yet.
        viewed_unix_ms: None,
        source: Some(made.source_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::edits::{Piece, TrackEdit};
    use glint_core::media::{AudioCodec, AudioInfo};
    use glint_core::sidecar::{AudioTrack, Game};

    /// The library id of export number `n` (from 1) of the clip `source`.
    fn export_id(source: &str, n: u32) -> String {
        output_id(source, "edit", n)
    }

    #[test]
    fn exports_are_numbered_beside_their_game() {
        let id = "Clips/Roblox/2026-12-06_10-00-00.mp4";
        assert_eq!(
            export_id(id, 1),
            "Exports/Roblox/2026-12-06_10-00-00-edit.mp4"
        );
        assert_eq!(
            export_id(id, 2),
            "Exports/Roblox/2026-12-06_10-00-00-edit-2.mp4"
        );
        assert_eq!(
            export_id("Exports/Roblox/a-edit.mp4", 1),
            "Exports/Roblox/a-edit-edit.mp4"
        );
        assert_eq!(
            output_id(id, &share_tag("Discord"), 2),
            "Exports/Roblox/2026-12-06_10-00-00-discord-2.mp4"
        );
        assert_eq!(share_tag("Shorts / Reels!"), "shorts-reels");
        assert_eq!(share_tag("ツイッター"), "share");
    }

    /// A clip whose sidecar was lost says itself how long and how large it is.
    #[test]
    fn a_clip_is_measured_from_its_own_file() {
        use crate::soft::{Synthetic, synthetic_clip};
        let bytes = synthetic_clip(Synthetic {
            frames: 135,
            fps: 30,
            gop: 30,
            size: (64, 48),
            tracks: 2,
            color: glint_core::media::Color::default(),
        });
        let lost = Sidecar {
            title: "clutch".into(),
            ..Sidecar::default()
        };
        let side = measure(&mut std::io::Cursor::new(&bytes), lost.clone()).expect("read");
        assert_eq!((side.duration_ms, side.title.as_str()), (4_500, "clutch"));
        let v = &side.video;
        assert_eq!((v.width, v.height, v.fps), (64, 48, 30));
        assert_eq!((v.frames, v.keyframes), (135, 5));
        let tracks: Vec<_> = side.audio.iter().map(|a| (&*a.name, a.default)).collect();
        assert_eq!(tracks, [("Game", true), ("Mic", false)]);
        assert_eq!(measure(&mut std::io::Cursor::new(b"no clip"), lost), None);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one export, every field of its sidecar checked"
    )]
    fn the_sidecar_follows_the_edit() {
        use crate::soft::{Synthetic, synthetic_clip};
        let bytes = synthetic_clip(Synthetic {
            frames: 120,
            fps: 30,
            gop: 30,
            size: (64, 48),
            tracks: 2,
            color: glint_core::media::Color::default(),
        });
        let file = glint_mux::mp4::read(&bytes).unwrap();
        let source = Sidecar {
            game: Game {
                name: "Roblox".into(),
                exe: "RobloxPlayerBeta.exe".into(),
            },
            started_unix_ms: 1_796_000_000_000,
            started_local: "2026-12-06T10:00:00".into(),
            duration_ms: 4000,
            audio: vec![
                AudioTrack {
                    name: "Game".into(),
                    ..AudioTrack::default()
                },
                AudioTrack {
                    name: "Mic".into(),
                    ..AudioTrack::default()
                },
            ],
            markers: vec![1500, 3500],
            title: "clutch".into(),
            favorite: true,
            ..Sidecar::default()
        };
        let mut edits = EditList::new("x.mp4", 4_000_000, 2);
        edits.pieces = vec![
            Piece {
                gap_us: 0,
                from_us: 1_000_000,
                to_us: 2_000_000,
                ..Default::default()
            },
            Piece {
                gap_us: 0,
                from_us: 3_000_000,
                to_us: 4_000_000,
                ..Default::default()
            },
        ];
        edits.markers = vec![1_500_000, 2_500_000, 3_500_000];
        edits.set_track(
            1,
            TrackEdit {
                on: false,
                volume: 1.0,
            },
        );
        let plan = crate::plan::plan(&file, &file.audio, &edits).unwrap();
        let done = Exported {
            frames: 60,
            keyframes: 2,
            encoded: 0,
            bytes: 1000,
            duration_ms: 2000,
            thumbnail: None,
            sample_entry: *b"avc1",
            audio_encoder: Some((
                AudioInfo {
                    codec: AudioCodec::Aac,
                    rate: 48_000,
                    channels: 2,
                    bitrate: 192_000,
                },
                "Microsoft AAC Audio Encoder MFT".into(),
            )),
        };
        let made = Made {
            source_id: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
            file: "2026-12-06_10-00-00-edit.mp4".into(),
            thumbnail: Some("2026-12-06_10-00-00-edit.thumb.png".into()),
            peaks: None,
            written_by: "0.1.0".into(),
        };
        let s = sidecar(&source, &plan, &edits, &done, made);
        assert_eq!(
            s.source.as_deref(),
            Some("Clips/Roblox/2026-12-06_10-00-00.mp4")
        );
        assert_eq!(
            s.markers,
            vec![500, 1500],
            "the marker in the cut-out part is gone"
        );
        assert_eq!(s.audio.len(), 1, "the mic was turned off");
        assert_eq!(s.audio[0].name, "Game");
        assert_eq!(s.audio[0].bitrate_kbps, 192, "two pieces: re-encoded");
        assert_eq!(
            (s.video.width, s.video.height, s.video.frames),
            (64, 48, 60)
        );
        assert_eq!(s.duration_ms, 2000);
        assert_eq!(s.started_unix_ms, 1_796_000_001_000);
        assert_eq!(s.started_local, "2026-12-06T10:00:01");
        assert!(!s.favorite);
        assert_eq!(s.title, "clutch");
        assert!(s.webcam.is_none());
    }
}
