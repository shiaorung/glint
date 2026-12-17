//! The service's side of the library, pure: the index it holds, the
//! scans it asks the shell for, edits, deletes waiting out their undo time, and the
//! auto-clean. Everything that touches a disk leaves as an [`Effect`].
//!
//! - **Scans** run on a thread of their own (the shell's), so a big library never
//!   holds up a hotkey. One at a time; a scan asked for meanwhile runs after.
//! - **Edits** reach the index only once the sidecar was written.
//! - **A delete** leaves the index at once, and the files go to the Recycle Bin only
//!   when the undo time is over. Undo within it puts the entry back; nothing on
//!   disk ever moved. A service stopped meanwhile simply leaves the clip in place.
//! - **A clip goes whole**: each in an operation of its own, video
//!   first. Whatever its video left behind is sent again; files without a video are
//!   never a clip.
//! - **The Recycle Bin answers late**: the shell moves files off the
//!   control thread. A clip on its way stays out of the library, a scan that may
//!   have read it before it went is not believed about it, and an answer for a send
//!   a newer delete replaced is ignored.
//! - **Only ids in the index** are edited or deleted: an id from a client cannot
//!   point anywhere else.

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::ipc::{Failure, Response};
use glint_core::library::{ClipEdit, ClipId, Entry, Index, to_clean};

use super::machine::{Effect, RequestId, Signal, Timer};

/// A library older than this is read again when a client asks for it, so files
/// changed in Explorer show up.
pub const RESCAN_AFTER: Duration = Duration::from_secs(30);
/// The first auto-clean, after the service starts (not in the middle of starting).
pub const CLEAN_FIRST: Duration = Duration::from_secs(60);
/// Auto-cleans after that.
pub const CLEAN_EVERY: Duration = Duration::from_secs(3600);
/// Time past the undo time a client shows, so an Undo clicked as its ring runs out
/// still counts.
pub const UNDO_GRACE: Duration = Duration::from_secs(2);

/// The clip root as the index names it.
pub fn root_name(root: &std::path::Path) -> String {
    root.to_string_lossy().into_owned()
}

/// The library.
#[derive(Clone, Debug)]
pub struct Library {
    root: PathBuf,
    index: Index,
    undo: Duration,
    scanning: bool,
    again: bool,
    last_scan: Option<Timestamp>,
    clean_scheduled: bool,
    /// Deleted, waiting out the undo time, with the root they are under.
    deleting: Vec<(PathBuf, Entry)>,
    /// Files recycled clips left behind, to be sent again.
    leftovers: Vec<Leftover>,
    /// Clips with a wait running before what they left is sent again. One per clip
    /// at a time, so a wait an earlier delete set never stands for a later one's.
    waiting: Vec<ClipId>,
    /// Clips on their way to the Recycle Bin: sent, the answer not back yet.
    sending: Vec<Sending>,
    /// The last job number given to a send.
    jobs: u64,
    /// Clips the Recycle Bin took while a scan ran: that scan may have read them
    /// before they went.
    taken: Vec<(PathBuf, ClipId)>,
}

/// The files a recycled clip left behind, waiting to be sent again.
#[derive(Clone, Debug)]
struct Leftover {
    root: PathBuf,
    id: ClipId,
    /// Sends so far, after the first.
    tries: usize,
}

/// A clip sent to the Recycle Bin whose answer has not come back.
#[derive(Clone, Debug)]
struct Sending {
    /// The job it went in.
    job: u64,
    root: PathBuf,
    id: ClipId,
    /// Sends of it before this one: 0 for a delete, more for what it left behind.
    tries: usize,
}

/// One clip after a trip to the Recycle Bin, as the shell found its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recycled {
    /// The clip root.
    pub root: PathBuf,
    /// The clip.
    pub id: ClipId,
    /// What the Recycle Bin said, if it refused.
    pub error: Option<String>,
    /// Its video is still where it was.
    pub video_left: bool,
    /// How many of its other files are still where they were.
    pub companions_left: usize,
}

/// Where a clip stands after a trip to the Recycle Bin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// Nothing of it is left.
    Gone,
    /// Its video is still there, so it is still a clip.
    Stayed,
    /// Its video went and some of its other files did not.
    Split,
}

/// Where `recycled` stands.
fn fate(recycled: &Recycled) -> Fate {
    match (recycled.video_left, recycled.companions_left) {
        (true, _) => Fate::Stayed,
        (false, 0) => Fate::Gone,
        (false, _) => Fate::Split,
    }
}

/// When the files a recycled clip left behind are sent again: three times, then
/// they stay and the log says so.
pub const RECYCLE_AGAIN: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(300),
];

impl Library {
    /// An empty library for `root`; `undo` is how long a delete can be taken back.
    pub fn new(root: PathBuf, undo: Duration) -> Self {
        let index = Index::new(&root_name(&root));
        Self {
            root,
            index,
            undo,
            scanning: false,
            again: false,
            last_scan: None,
            clean_scheduled: false,
            deleting: Vec::new(),
            leftovers: Vec::new(),
            waiting: Vec::new(),
            sending: Vec::new(),
            jobs: 0,
            taken: Vec::new(),
        }
    }

    /// The index as it stands.
    pub fn index(&self) -> &Index {
        &self.index
    }

    /// Its revision.
    pub fn revision(&self) -> u64 {
        self.index.revision
    }

    /// Asks for a scan, or one more after the running one.
    pub fn scan(&mut self, now: Timestamp, out: &mut Vec<Effect>) {
        if self.scanning {
            self.again = true;
            return;
        }
        self.scanning = true;
        self.last_scan = Some(now);
        out.push(Effect::ScanLibrary {
            root: self.root.clone(),
            previous: Box::new(self.index.clone()),
        });
    }

    /// The clip root changed: a new, empty index and a scan.
    pub fn reroot(&mut self, root: PathBuf, now: Timestamp, out: &mut Vec<Effect>) {
        if root == self.root {
            return;
        }
        let revision = self.index.revision + 1;
        self.root = root;
        self.index = Index::new(&root_name(&self.root));
        self.index.revision = revision;
        self.scanning = false;
        self.again = false;
        self.scan(now, out);
    }

    fn changed(&mut self, out: &mut Vec<Effect>) {
        self.index.revision += 1;
        out.push(Effect::WriteIndex(Box::new(self.index.clone())));
    }

    /// A scan came back.
    pub fn scanned(&mut self, mut index: Index, now: Timestamp, out: &mut Vec<Effect>) {
        if index.root != root_name(&self.root) {
            return; // the root changed while it ran; its own scan is coming
        }
        self.scanning = false;
        // Not in the index: deleted clips, on disk until their undo time is over; clips
        // on their way to the Recycle Bin; and clips it took while this scan ran, which
        // the scan may have read before they went.
        let taken = std::mem::take(&mut self.taken);
        let root = &self.root;
        index.entries.retain(|e| {
            !(self.deleting.iter().any(|(_, d)| d.id == e.id)
                || self.sending.iter().any(|s| s.root == *root && s.id == e.id)
                || taken.iter().any(|(r, id)| r == root && *id == e.id))
        });
        index.sort();
        if index.entries != self.index.entries {
            self.index.entries = index.entries;
            out.push(Effect::Signal(Signal::LibraryRead {
                clips: self.index.entries.len(),
            }));
            self.changed(out);
        }
        if !self.clean_scheduled {
            self.clean_scheduled = true;
            out.push(Effect::Schedule {
                after: CLEAN_FIRST,
                timer: Timer::Clean,
            });
        }
        if std::mem::take(&mut self.again) {
            self.scan(now, out);
        }
    }

    /// A client asks for the library: the index as it stands, and a fresh scan if
    /// the last one is old.
    pub fn request(&mut self, id: RequestId, now: Timestamp, out: &mut Vec<Effect>) {
        out.push(Effect::Reply(
            id,
            Response::Library(Box::new(self.index.clone())),
        ));
        if self
            .last_scan
            .is_none_or(|at| now.saturating_since(at) >= RESCAN_AFTER)
        {
            self.scan(now, out);
        }
    }

    fn failed(id: RequestId, why: &str, out: &mut Vec<Effect>) {
        out.push(Effect::Reply(id, Response::Failed(Failure::Io(why.into()))));
    }

    /// A client edits a clip: its sidecar is written first.
    pub fn edit(
        &mut self,
        request: RequestId,
        clip: ClipId,
        edit: &ClipEdit,
        out: &mut Vec<Effect>,
    ) {
        if self.index.get(&clip).is_none() {
            return Self::failed(request, "no such clip", out);
        }
        out.push(Effect::EditSidecar {
            request,
            root: self.root.clone(),
            id: clip,
            edit: edit.tidied(),
        });
    }

    /// A sidecar was written, or not.
    pub fn edited(
        &mut self,
        request: RequestId,
        clip: &str,
        edit: &ClipEdit,
        result: Result<(), String>,
        out: &mut Vec<Effect>,
    ) {
        match result {
            Ok(()) => {
                if let Some(entry) = self.index.entries.iter_mut().find(|e| e.id == clip) {
                    edit.apply_to_entry(entry);
                    self.changed(out);
                }
                out.push(Effect::Reply(request, Response::Done));
            }
            Err(error) => Self::failed(request, &error, out),
        }
    }

    /// A client deletes a clip: out of the index now, to the Recycle Bin when the
    /// undo time is over.
    pub fn delete(&mut self, request: RequestId, clip: &str, out: &mut Vec<Effect>) {
        let Some(at) = self.index.entries.iter().position(|e| e.id == clip) else {
            return Self::failed(request, "no such clip", out);
        };
        let entry = self.index.entries.remove(at);
        self.deleting.push((self.root.clone(), entry));
        self.changed(out);
        out.push(Effect::Schedule {
            after: self.undo + UNDO_GRACE,
            timer: Timer::UndoOver(clip.to_owned()),
        });
        out.push(Effect::Reply(request, Response::Done));
    }

    /// A client takes a delete back, in time or not.
    pub fn undo(&mut self, request: RequestId, clip: &str, out: &mut Vec<Effect>) {
        let Some(at) = self.deleting.iter().position(|(_, e)| e.id == clip) else {
            return Self::failed(request, "the undo time is over", out);
        };
        let (root, entry) = self.deleting.remove(at);
        if root == self.root {
            self.index.entries.push(entry);
            self.index.sort();
            self.changed(out);
        }
        out.push(Effect::Reply(request, Response::Done));
    }

    /// A delete's undo time is over: its files go to the Recycle Bin.
    pub fn undo_over(&mut self, clip: &str, out: &mut Vec<Effect>) {
        if let Some(at) = self.deleting.iter().position(|(_, e)| e.id == clip) {
            let (root, entry) = self.deleting.remove(at);
            out.push(Effect::Signal(Signal::ClipsRecycled {
                count: 1,
                cleaned: false,
            }));
            self.recycle(root, vec![entry.id], out);
        }
    }

    /// Sends clips `ids` under `root` to the Recycle Bin, each as a new delete: what
    /// an earlier delete of the same clip left waiting starts over.
    fn recycle(&mut self, root: PathBuf, ids: Vec<ClipId>, out: &mut Vec<Effect>) {
        self.leftovers
            .retain(|l| l.root != root || !ids.contains(&l.id));
        let job = self.send(&root, &ids, 0);
        out.push(Effect::Recycle { job, root, ids });
    }

    /// Notes clips `ids` under `root`, sent `tries` times before, as on their way in
    /// a new job, and gives its number. An earlier send of one of them no longer
    /// counts: its answer is ignored.
    fn send(&mut self, root: &Path, ids: &[ClipId], tries: usize) -> u64 {
        self.jobs += 1;
        let job = self.jobs;
        self.sending
            .retain(|s| s.root != root || !ids.contains(&s.id));
        self.sending.extend(ids.iter().map(|id| Sending {
            job,
            root: root.to_path_buf(),
            id: id.clone(),
            tries,
        }));
        job
    }

    /// What the Recycle Bin took of each clip of job `job`, whenever the
    /// answer comes. A clip whose video stayed shows again with the next
    /// scan. Files a clip whose video went left behind are sent again after a wait,
    /// [`RECYCLE_AGAIN`].
    pub fn recycled(
        &mut self,
        job: u64,
        clips: Vec<Recycled>,
        now: Timestamp,
        out: &mut Vec<Effect>,
    ) {
        let mut rescan = false;
        for recycled in clips {
            let Some(at) = self
                .sending
                .iter()
                .position(|s| s.job == job && s.root == recycled.root && s.id == recycled.id)
            else {
                continue; // a newer send of the clip replaced this one
            };
            let tries = self.sending.remove(at).tries;
            let fate = fate(&recycled);
            if fate != Fate::Stayed && self.scanning {
                // The scan running now may have read it before it went.
                self.taken
                    .push((recycled.root.clone(), recycled.id.clone()));
            }
            match fate {
                Fate::Gone => {}
                Fate::Stayed => {
                    // Sent again, the video is back: restored from the Recycle Bin.
                    if tries == 0 {
                        let error = recycled.error.unwrap_or_else(|| "its video stayed".into());
                        out.push(Effect::Signal(Signal::RecycleFailed(error)));
                    }
                    rescan = true;
                }
                Fate::Split => {
                    let again = RECYCLE_AGAIN.get(tries).copied();
                    out.push(Effect::Signal(Signal::FilesLeft {
                        id: recycled.id.clone(),
                        left: recycled.companions_left,
                        again: again.is_some(),
                    }));
                    if let Some(after) = again {
                        // A wait still running, set for an earlier delete of the
                        // clip, sends this rest when it ends.
                        if !self.waiting.contains(&recycled.id) {
                            self.waiting.push(recycled.id.clone());
                            out.push(Effect::Schedule {
                                after,
                                timer: Timer::RecycleRest(recycled.id.clone()),
                            });
                        }
                        self.leftovers.push(Leftover {
                            root: recycled.root,
                            id: recycled.id,
                            tries: tries + 1,
                        });
                    }
                }
            }
        }
        if rescan {
            self.scan(now, out);
        }
    }

    /// Time to send again what clip `clip` left behind.
    pub fn recycle_rest(&mut self, clip: &str, out: &mut Vec<Effect>) {
        self.waiting.retain(|w| w != clip);
        if let Some(at) = self.leftovers.iter().position(|l| l.id == clip) {
            let left = self.leftovers.remove(at);
            let job = self.send(&left.root, std::slice::from_ref(&left.id), left.tries);
            out.push(Effect::RecycleRest {
                job,
                root: left.root,
                id: left.id,
            });
        }
    }

    /// Clean-up time: what [`to_clean`] takes with these limits
    /// (each 0: none) goes to the Recycle Bin, never further. Exports are kept.
    pub fn clean(&mut self, now_unix_ms: i64, days: u32, cap_bytes: u64, out: &mut Vec<Effect>) {
        out.push(Effect::Schedule {
            after: CLEAN_EVERY,
            timer: Timer::Clean,
        });
        let ids = to_clean(&self.index.entries, now_unix_ms, days, cap_bytes);
        if ids.is_empty() {
            return;
        }
        self.index.entries.retain(|e| !ids.contains(&e.id));
        self.changed(out);
        out.push(Effect::Signal(Signal::ClipsRecycled {
            count: ids.len(),
            cleaned: true,
        }));
        self.recycle(self.root.clone(), ids, out);
    }
}
