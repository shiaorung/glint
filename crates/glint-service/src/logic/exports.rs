//! Edit lists and exports, pure. An edit list is written beside its
//! clip; an export runs on a thread of the shell's, one at a time, its progress
//! held here for the status, its end in the library with a scan.
//!
//! Only clips in the index are edited or exported: an id from a client cannot
//! point anywhere else.

use std::path::PathBuf;

use glint_core::edits::EditList;
use glint_core::ipc::{ExportState, ExportStatus, Failure, Response};
use glint_core::library::{ClipId, Index};
use glint_core::presets::{Ladder, Preset, Presets};

use super::machine::{Effect, RequestId};

/// An export for the shell to run.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOrder {
    /// Its number; its progress and end carry it.
    pub job: u64,
    /// The clip root.
    pub root: PathBuf,
    /// The clip.
    pub id: ClipId,
    /// The edits.
    pub edits: EditList,
    /// Re-encoded sound's bitrate, bit/s.
    pub audio_bitrate: u32,
    /// Which encoder re-encodes.
    pub encoder: glint_core::config::EncoderChoice,
    /// For a share: where it is going, fitted to the preset by the ladder.
    pub share: Option<ShareOrder>,
}

/// What a share is fitted to.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareOrder {
    /// The preset.
    pub preset: Preset,
    /// How its cap is met.
    pub ladder: Ladder,
}

impl ShareOrder {
    /// Why the preset cannot be used, if it cannot.
    pub fn problem(&self) -> Option<String> {
        Presets {
            ladder: self.ladder.clone(),
            presets: vec![self.preset.clone()],
        }
        .problem()
    }
}

/// Exports since the service started.
#[derive(Clone, Debug, Default)]
pub struct Exports {
    job: u64,
    current: Option<ExportStatus>,
}

impl Exports {
    /// The running or last export.
    pub fn status(&self) -> Option<ExportStatus> {
        self.current.clone()
    }

    /// Whether one is running.
    pub fn running(&self) -> bool {
        matches!(
            self.current,
            Some(ExportStatus {
                state: ExportState::Running(_),
                ..
            })
        )
    }

    /// Writes `edits` beside clip `id`, if the library holds it. Not read yet (`None`),
    /// it cannot say: the write looks for the clip itself.
    pub fn save_edits(
        &mut self,
        request: RequestId,
        index: Option<&Index>,
        root: PathBuf,
        id: ClipId,
        edits: EditList,
        out: &mut Vec<Effect>,
    ) {
        if index.is_some_and(|i| i.get(&id).is_none()) {
            out.push(Effect::Reply(request, no_such_clip()));
            return;
        }
        out.push(Effect::WriteEdits {
            request,
            root,
            id,
            edits: Box::new(edits),
        });
    }

    /// The edit list was written, or not.
    pub fn edits_written(
        &mut self,
        request: RequestId,
        result: Result<(), String>,
        out: &mut Vec<Effect>,
    ) {
        let response = match result {
            Ok(()) => Response::Done,
            Err(why) => Response::Failed(Failure::Io(why)),
        };
        out.push(Effect::Reply(request, response));
    }

    /// Starts `order` (its job number is given here), unless one runs or the
    /// library does not hold its clip.
    pub fn start(
        &mut self,
        request: RequestId,
        index: &Index,
        mut order: ExportOrder,
        out: &mut Vec<Effect>,
    ) {
        if self.running() {
            out.push(Effect::Reply(request, Response::Failed(Failure::Busy)));
            return;
        }
        if index.get(&order.id).is_none() {
            out.push(Effect::Reply(request, no_such_clip()));
            return;
        }
        if let Some(why) = order.share.as_ref().and_then(ShareOrder::problem) {
            out.push(Effect::Reply(request, Response::Failed(Failure::Io(why))));
            return;
        }
        self.job += 1;
        order.job = self.job;
        self.current = Some(ExportStatus {
            job: self.job,
            clip: order.id.clone(),
            state: ExportState::Running(0.0),
            preset: order
                .share
                .as_ref()
                .map(|s| s.preset.name.clone())
                .unwrap_or_default(),
            attempt: u32::from(order.share.is_some()),
        });
        out.push(Effect::Export(Box::new(order)));
        out.push(Effect::Reply(request, Response::Done));
    }

    /// Export `job` is `share` done, on encode `attempt` (a share's; 0 for an
    /// export).
    pub fn progress(&mut self, job: u64, attempt: u32, share: f32) {
        if let Some(current) = &mut self.current
            && current.job == job
            && matches!(current.state, ExportState::Running(_))
        {
            current.state = ExportState::Running(share.clamp(0.0, 1.0));
            current.attempt = attempt;
        }
    }

    /// Export `job` ended. True when it wrote a file (the library should look).
    pub fn ended(&mut self, job: u64, state: ExportState) -> bool {
        let Some(current) = &mut self.current else {
            return false;
        };
        if current.job != job {
            return false;
        }
        let written = matches!(state, ExportState::Done(_));
        current.state = state;
        written
    }

    /// Stops the running export, if any.
    pub fn cancel(&mut self, request: RequestId, out: &mut Vec<Effect>) {
        if self.running() {
            out.push(Effect::CancelExport);
        }
        out.push(Effect::Reply(request, Response::Done));
    }
}

fn no_such_clip() -> Response {
    Response::Failed(Failure::Io("no such clip in the library".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::library::Entry;

    fn order(id: &str, edits: EditList) -> ExportOrder {
        ExportOrder {
            job: 0,
            root: "root".into(),
            id: id.into(),
            edits,
            audio_bitrate: 192_000,
            encoder: glint_core::config::EncoderChoice::Auto,
            share: None,
        }
    }

    fn index() -> Index {
        let mut index = Index::new("root");
        index.entries.push(Entry::bare("Clips/Halo/a.mp4", 0));
        index
    }

    #[test]
    fn one_export_at_a_time_and_only_for_clips_in_the_library() {
        let mut e = Exports::default();
        let mut out = Vec::new();
        let edits = EditList::new("a.mp4", 1_000_000, 1);
        e.start(
            1,
            &index(),
            order("Clips/Halo/a.mp4", edits.clone()),
            &mut out,
        );
        assert!(matches!(&out[0], Effect::Export(order) if order.job == 1));
        assert_eq!(out[1], Effect::Reply(1, Response::Done));
        assert!(e.running());
        out.clear();
        e.start(
            2,
            &index(),
            order("Clips/Halo/a.mp4", edits.clone()),
            &mut out,
        );
        assert_eq!(out, vec![Effect::Reply(2, Response::Failed(Failure::Busy))]);
        e.progress(1, 0, 0.5);
        assert_eq!(e.status().unwrap().state, ExportState::Running(0.5));
        e.progress(7, 0, 0.9);
        assert_eq!(
            e.status().unwrap().state,
            ExportState::Running(0.5),
            "another job's news"
        );
        assert!(e.ended(1, ExportState::Done("Exports/Halo/a-edit.mp4".into())));
        assert!(!e.running());
        out.clear();
        e.start(
            3,
            &index(),
            order("Clips/Halo/../../x.mp4", edits),
            &mut out,
        );
        assert_eq!(out, vec![Effect::Reply(3, no_such_clip())]);
        assert_eq!(
            e.status().unwrap().job,
            1,
            "a refused export changes nothing"
        );
    }

    #[test]
    fn edits_are_written_only_beside_clips_in_the_library() {
        let mut e = Exports::default();
        let mut out = Vec::new();
        let edits = EditList::new("a.mp4", 1_000_000, 1);
        e.save_edits(
            1,
            Some(&index()),
            "root".into(),
            "Clips/Halo/a.mp4".into(),
            edits.clone(),
            &mut out,
        );
        assert!(matches!(&out[0], Effect::WriteEdits { request: 1, .. }));
        out.clear();
        e.save_edits(
            2,
            Some(&index()),
            "root".into(),
            "Clips/Halo/b.mp4".into(),
            edits,
            &mut out,
        );
        assert_eq!(out, vec![Effect::Reply(2, no_such_clip())]);
        out.clear();
        e.edits_written(3, Err("access denied".into()), &mut out);
        assert_eq!(
            out,
            vec![Effect::Reply(
                3,
                Response::Failed(Failure::Io("access denied".into()))
            )]
        );
    }

    #[test]
    fn a_share_names_its_preset_and_counts_its_attempts_and_a_bad_one_is_refused() {
        let mut e = Exports::default();
        let mut out = Vec::new();
        let edits = EditList::new("a.mp4", 1_000_000, 1);
        let presets = Presets::default();
        let mut share = order("Clips/Halo/a.mp4", edits);
        share.share = Some(ShareOrder {
            preset: presets.presets[0].clone(),
            ladder: presets.ladder.clone(),
        });
        let mut bad = share.clone();
        if let Some(s) = &mut bad.share {
            s.preset.audio_kbps = 100;
        }
        e.start(1, &index(), bad, &mut out);
        assert!(matches!(
            &out[0],
            Effect::Reply(1, Response::Failed(Failure::Io(why))) if why.contains("audio_kbps")
        ));
        assert!(e.status().is_none());
        out.clear();
        e.start(2, &index(), share, &mut out);
        let status = e.status().unwrap();
        assert_eq!((status.preset.as_str(), status.attempt), ("Discord", 1));
        e.progress(1, 3, 0.25);
        let status = e.status().unwrap();
        assert_eq!(
            (status.attempt, status.state),
            (3, ExportState::Running(0.25))
        );
    }

    #[test]
    fn a_cancel_reaches_only_a_running_export() {
        let mut e = Exports::default();
        let mut out = Vec::new();
        e.cancel(1, &mut out);
        assert_eq!(out, vec![Effect::Reply(1, Response::Done)]);
        let edits = EditList::new("a.mp4", 1_000_000, 1);
        e.start(2, &index(), order("Clips/Halo/a.mp4", edits), &mut out);
        out.clear();
        e.cancel(3, &mut out);
        assert_eq!(
            out,
            vec![Effect::CancelExport, Effect::Reply(3, Response::Done)]
        );
        assert!(!e.ended(1, ExportState::Cancelled));
        assert!(!e.ended(2, ExportState::Cancelled), "nothing written");
        assert_eq!(e.status().unwrap().state, ExportState::Cancelled);
    }
}
