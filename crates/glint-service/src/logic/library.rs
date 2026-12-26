//! The service's side of the library, pure: the index it holds, the
//! scans it asks the shell for, edits, deletes waiting out their undo time, and the
//! auto-clean. Everything that touches a disk leaves as an [`Effect`].
//!
//! - **Scans** run on a thread of their own (the shell's), so a big library never
//!   holds up a hotkey. One at a time; a scan asked for meanwhile runs after, and one
//!   that failed runs again by itself.
//! - **Until the first one**, which a disk asleep holds up for seconds and a drive that
//!   is away for longer, the library is the one the last service left in its cache. A
//!   client that asks before that was looked up waits for it: told of no clips, the app
//!   takes its cards away.
//! - **Edits** reach the index only once the sidecar was written, and one written
//!   while a scan runs outlives it: the scan may have read the clip before. A drive
//!   can be slow to take one, so the answer comes late, whatever happened since.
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
//! - **Only ids in the index** are edited or deleted, once the library was read: an id
//!   from a client cannot point anywhere else. Before that an edit's write looks for the
//!   clip, and one that finds none waits until the library was read.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_core::calendar::{ClockWatch, DAY_MS};
use glint_core::clock::Timestamp;
use glint_core::ipc::{Failure, Response};
use glint_core::library::{ClipEdit, ClipId, Entry, Index, to_clean};

use super::machine::{Effect, RequestId, Signal, Timer, cue};

/// A library older than this is read again when a client asks for it, so files
/// changed in Explorer show up.
pub const RESCAN_AFTER: Duration = Duration::from_secs(30);
/// First and longest wait before a library that could not be read is read again: each
/// is twice the one before.
const READ_AGAIN: (Duration, Duration) = (Duration::from_secs(5), Duration::from_secs(60));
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
    /// How long until the library is read again, should it not be read.
    next_wait: Duration,
    /// Counts those waits: only the latest leads to a scan.
    waits: u64,
    /// What the index stands on.
    basis: Basis,
    /// Clients that asked before there was something to tell.
    asking: Vec<RequestId>,
    /// Deleted, waiting out the undo time, with the root they are under.
    deleting: Vec<(PathBuf, Entry)>,
    /// One per undo time still running, by clip. A clip deleted, taken back and
    /// deleted again has two, and only the last to end may send it.
    undo_times: Vec<ClipId>,
    /// Files recycled clips left behind, to be sent again.
    leftovers: Vec<Leftover>,
    /// Clips with a wait running before what they left is sent again. One per clip
    /// at a time, so a wait an earlier delete set never stands for a later one's.
    waiting: Vec<ClipId>,
    /// Clips on their way to the Recycle Bin: sent, the answer not back yet.
    sending: Vec<Sending>,
    /// The last job number given to a send.
    jobs: u64,
    /// The wall clock as seen each clean-up; the index holds it as last written.
    clock: ClockWatch,
    /// Clips the Recycle Bin took while a scan ran: that scan may have read them
    /// before they went.
    taken: Vec<(PathBuf, ClipId)>,
    /// Clips that came back while a scan ran, a delete taken back or refused: that scan
    /// does not know them where their folder does not answer.
    back: Vec<Entry>,
    /// Edits written while a scan runs: that scan may have read the clip before them.
    edits: Vec<(ClipId, ClipEdit)>,
    /// Clips of this root the Recycle Bin would not take, since the service started:
    /// the clean-up asks for each once.
    refused: HashSet<ClipId>,
    /// Edits on their way to a sidecar.
    editing: Vec<Edit>,
    /// Edits that could not be written before the library was read, in the order given:
    /// they wait for it, each under its own root.
    early: Vec<Edit>,
}

/// An edit a client gave.
#[derive(Clone, Debug)]
struct Edit {
    /// The request that gave it.
    request: RequestId,
    /// The clip root it was given under.
    root: PathBuf,
    /// The clip.
    clip: ClipId,
    /// What changes.
    edit: ClipEdit,
    /// The client was told that it is done, before it was written.
    told: bool,
}

/// What the index stands on, since the service started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Basis {
    /// Nothing yet: it is empty and says nothing.
    Nothing,
    /// What the last service left, or that it left nothing.
    Cache,
    /// The library as read. The first clean-up comes some time after that.
    Disk,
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
    /// The clip, to show again should it stay; none of what one left behind.
    entry: Option<Entry>,
    /// Sends of it before this one: 0 for a delete, more for what it left behind.
    tries: usize,
    /// The user deleted it: a refusal is heard.
    by_hand: bool,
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
            next_wait: READ_AGAIN.0,
            waits: 0,
            basis: Basis::Nothing,
            asking: Vec::new(),
            deleting: Vec::new(),
            undo_times: Vec::new(),
            leftovers: Vec::new(),
            waiting: Vec::new(),
            sending: Vec::new(),
            jobs: 0,
            clock: ClockWatch::default(),
            taken: Vec::new(),
            back: Vec::new(),
            edits: Vec::new(),
            refused: HashSet::new(),
            editing: Vec::new(),
            early: Vec::new(),
        }
    }

    /// The index as it stands.
    pub fn index(&self) -> &Index {
        &self.index
    }

    /// The index, once the library was read: until then no one can say that a clip is
    /// not in it.
    pub fn known(&self) -> Option<&Index> {
        self.read().then_some(&self.index)
    }

    fn read(&self) -> bool {
        self.basis == Basis::Disk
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
            fresh: !self.read() || self.index.entries.is_empty(),
        });
    }

    /// The library as the last service left it (empty: nothing was kept), told before
    /// this one has read it. It stands until then.
    pub fn cached(&mut self, index: Index, out: &mut Vec<Effect>) {
        if self.basis != Basis::Nothing || index.root != root_name(&self.root) {
            return;
        }
        self.basis = Basis::Cache;
        self.clock = index.clock;
        self.index.clock = index.clock;
        if !index.entries.is_empty() {
            self.index.entries = index.entries;
            self.index.sort();
            self.index.revision += 1;
        }
        self.answer(out);
    }

    /// Answers the clients that asked before there was something to tell.
    fn answer(&mut self, out: &mut Vec<Effect>) {
        for id in std::mem::take(&mut self.asking) {
            let mut index = Box::new(self.index.clone());
            // Edits that waited for their drive, or still do, show as they were told.
            let given = self.editing.iter().chain(&self.early);
            for given in given.filter(|given| given.told && given.root == self.root) {
                if let Some(entry) = index.entries.iter_mut().find(|e| e.id == given.clip) {
                    given.edit.apply_to_entry(entry);
                }
            }
            out.push(Effect::Reply(id, Response::Library(index)));
        }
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
        self.next_wait = READ_AGAIN.0;
        self.back.clear();
        self.edits.clear();
        self.refused.clear();
        self.scan(now, out);
    }

    fn changed(&mut self, out: &mut Vec<Effect>) {
        self.index.revision += 1;
        self.write(out);
    }

    fn write(&mut self, out: &mut Vec<Effect>) {
        self.index.clock = self.clock;
        out.push(Effect::WriteIndex(Box::new(self.index.clone())));
    }

    /// A scan came back.
    pub fn scanned(&mut self, mut index: Index, now: Timestamp, out: &mut Vec<Effect>) {
        if index.root != root_name(&self.root) {
            return; // the root changed while it ran; its own scan is coming
        }
        self.scanning = false;
        self.next_wait = READ_AGAIN.0;
        // The clock as the last run saw it, before this one looks.
        if self.clock == ClockWatch::default() {
            self.clock = index.clock;
            self.index.clock = index.clock;
        }
        for entry in std::mem::take(&mut self.back) {
            if index.get(&entry.id).is_none() {
                index.entries.push(entry);
                self.again = true; // the next one knows it, and tells whether it is there
            }
        }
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
        // A star or a title given while this scan ran outlives it, in the order given.
        for (id, edit) in std::mem::take(&mut self.edits) {
            if let Some(entry) = index.entries.iter_mut().find(|e| e.id == id) {
                edit.apply_to_entry(entry);
            }
        }
        index.sort();
        if index.entries != self.index.entries {
            self.index.entries = index.entries;
            out.push(Effect::Signal(Signal::LibraryRead {
                clips: self.index.entries.len(),
            }));
            self.changed(out);
        }
        if !self.read() {
            self.basis = Basis::Disk;
            out.push(Effect::Schedule {
                after: CLEAN_FIRST,
                timer: Timer::Clean,
            });
        }
        self.write_early(out);
        self.answer(out);
        if std::mem::take(&mut self.again) {
            self.scan(now, out);
        }
    }

    /// A scan failed: the index stands, and the next scan starts clean, as soon as a
    /// client asks for the library, or after a while.
    pub fn unread(&mut self, root: &Path, now: Timestamp, out: &mut Vec<Effect>) {
        if root != self.root {
            return; // the root changed while it ran; its own scan is coming
        }
        self.scanning = false;
        self.last_scan = None;
        self.taken.clear();
        self.back.clear();
        self.edits.clear();
        if self.basis == Basis::Nothing {
            self.basis = Basis::Cache;
        }
        self.answer(out);
        if std::mem::take(&mut self.again) {
            self.scan(now, out);
            return;
        }
        self.waits += 1;
        out.push(Effect::Schedule {
            after: self.next_wait,
            timer: Timer::ReadLibrary(self.waits),
        });
        self.next_wait = (self.next_wait * 2).min(READ_AGAIN.1);
    }

    /// Wait number `wait` of a library that could not be read is over: it is read
    /// again, unless a client asked for that meanwhile.
    pub fn read_again(&mut self, wait: u64, now: Timestamp, out: &mut Vec<Effect>) {
        if wait == self.waits && self.last_scan.is_none() {
            self.scan(now, out);
        }
    }

    /// A client asks for the library: the index as it stands, and a fresh scan if
    /// the last one is old.
    pub fn request(&mut self, id: RequestId, now: Timestamp, out: &mut Vec<Effect>) {
        self.asking.push(id);
        if self.basis != Basis::Nothing {
            self.answer(out);
        }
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

    /// A client edits a clip: its sidecar is written first. Before the library was read
    /// nobody can say that the clip is not there: the write looks for it, behind those
    /// that wait already.
    pub fn edit(
        &mut self,
        request: RequestId,
        clip: ClipId,
        edit: &ClipEdit,
        out: &mut Vec<Effect>,
    ) {
        if self.known().is_some_and(|i| i.get(&clip).is_none()) {
            return Self::failed(request, "no such clip", out);
        }
        // One found its drive away: the next would only wait for that too, and the app
        // for each.
        if self.early.iter().any(|given| given.root == self.root) {
            return self.wait_for_library(request, clip, edit.clone(), out);
        }
        self.write_edit(request, clip, edit, false, out);
    }

    /// The library was read: the edits that waited for it go to their clips, in the order
    /// given. One whose clip is not there is let go, but not where it is only waiting out
    /// its undo time.
    fn write_early(&mut self, out: &mut Vec<Effect>) {
        let (own, others) = std::mem::take(&mut self.early)
            .into_iter()
            .partition(|given| given.root == self.root);
        self.early = others;
        for Edit {
            request,
            clip,
            edit,
            ..
        } in own
        {
            let mut deleting = self.deleting.iter();
            let deleted = deleting.any(|(root, entry)| *root == self.root && entry.id == clip);
            if deleted || self.index.get(&clip).is_some() {
                self.write_edit(request, clip, &edit, true, out);
            }
        }
    }

    fn write_edit(
        &mut self,
        request: RequestId,
        clip: ClipId,
        edit: &ClipEdit,
        told: bool,
        out: &mut Vec<Effect>,
    ) {
        let edit = edit.tidied();
        self.editing.push(Edit {
            request,
            root: self.root.clone(),
            clip: clip.clone(),
            edit: edit.clone(),
            told,
        });
        out.push(Effect::EditSidecar {
            request,
            root: self.root.clone(),
            id: clip,
            edit,
        });
    }

    /// Keeps an edit until the library was read. The client is told now: its line to
    /// the service carries nothing else meanwhile, and a drive can be away for hours.
    fn wait_for_library(
        &mut self,
        request: RequestId,
        clip: ClipId,
        edit: ClipEdit,
        out: &mut Vec<Effect>,
    ) {
        self.early.push(Edit {
            request,
            root: self.root.clone(),
            clip,
            edit,
            told: true,
        });
        out.push(Effect::Reply(request, Response::Done));
    }

    /// Those of `ids` the clean-up may send now. A clip with an edit on its way to
    /// its sidecar may be getting its star, so it waits for the next clean-up. One the
    /// Recycle Bin would not take stays: asked every hour, it would leave the library
    /// and come back each time.
    fn free_to_go(&self, mut ids: Vec<ClipId>) -> Vec<ClipId> {
        let edited = |id: &str| {
            let mut editing = self.editing.iter();
            editing.any(|given| given.root == self.root && given.clip == *id)
        };
        ids.retain(|id| !edited(id) && !self.refused.contains(id));
        ids
    }

    /// A sidecar was written, or not, whenever the answer comes: the clip may have
    /// been deleted since, or the root changed, where its id names another clip.
    pub fn edited(
        &mut self,
        request: RequestId,
        clip: &str,
        edit: &ClipEdit,
        result: Result<(), String>,
        now: Timestamp,
        out: &mut Vec<Effect>,
    ) {
        let asked = self
            .editing
            .iter()
            .position(|given| given.request == request);
        let root = asked.map_or_else(|| self.root.clone(), |at| self.editing.remove(at).root);
        match result {
            Ok(()) => {
                let deleting = self.deleting.iter_mut().map(|(r, entry)| (r, Some(entry)));
                let sending = self.sending.iter_mut();
                let sending = sending.map(|s| (&mut s.root, s.entry.as_mut()));
                for (_, entry) in deleting.chain(sending).filter(|(r, _)| **r == root) {
                    if let Some(entry) = entry.filter(|e| e.id == clip) {
                        edit.apply_to_entry(entry);
                    }
                }
                if root == self.root {
                    if self.scanning {
                        self.edits.push((clip.to_owned(), edit.clone()));
                    }
                    if let Some(entry) = self.index.entries.iter_mut().find(|e| e.id == clip) {
                        edit.apply_to_entry(entry);
                        self.changed(out);
                    }
                }
                out.push(Effect::Reply(request, Response::Done));
            }
            // The drive may only be away.
            Err(_) if !self.read() && root == self.root => {
                self.wait_for_library(request, clip.to_owned(), edit.clone(), out);
            }
            Err(error) => {
                Self::failed(request, &error, out);
                // The app shows an edit as it is made: a moved revision has it ask
                // again, so a star that was not written comes off its card.
                self.index.revision += 1;
                // The clip may be gone (deleted in Explorer), and its card with it.
                self.scan(now, out);
            }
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
        self.undo_times.push(clip.to_owned());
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
            self.put_back(vec![entry], out);
        }
        out.push(Effect::Reply(request, Response::Done));
    }

    /// Clips that left show again.
    fn put_back(&mut self, clips: Vec<Entry>, out: &mut Vec<Effect>) {
        if self.scanning {
            self.back.extend_from_slice(&clips);
        }
        self.index.entries.extend(clips);
        self.index.sort();
        self.changed(out);
    }

    /// A delete's undo time is over: its files go to the Recycle Bin, unless a later
    /// delete of the clip has its own still running.
    pub fn undo_over(&mut self, clip: &str, out: &mut Vec<Effect>) {
        if let Some(at) = self.undo_times.iter().position(|c| c == clip) {
            self.undo_times.swap_remove(at);
        }
        if self.undo_times.iter().any(|c| c == clip) {
            return;
        }
        if let Some(at) = self.deleting.iter().position(|(_, e)| e.id == clip) {
            let (root, entry) = self.deleting.remove(at);
            out.push(Effect::Signal(Signal::ClipsRecycled {
                count: 1,
                cleaned: false,
            }));
            self.recycle(root, vec![entry], out);
            if let Some(sent) = self.sending.last_mut() {
                sent.by_hand = true;
            }
        }
    }

    /// Sends `clips` under `root` to the Recycle Bin, each as a new delete: what an
    /// earlier delete of the same clip left waiting starts over.
    fn recycle(&mut self, root: PathBuf, clips: Vec<Entry>, out: &mut Vec<Effect>) {
        let ids: Vec<ClipId> = clips.iter().map(|e| e.id.clone()).collect();
        self.leftovers
            .retain(|l| l.root != root || !ids.contains(&l.id));
        let clips = clips.into_iter().map(|e| (e.id.clone(), Some(e)));
        let job = self.send(&root, clips.collect(), 0);
        out.push(Effect::Recycle { job, root, ids });
    }

    /// Notes `clips` under `root`, sent `tries` times before, as on their way in
    /// a new job, and gives its number. An earlier send of one of them no longer
    /// counts: its answer is ignored.
    fn send(&mut self, root: &Path, clips: Vec<(ClipId, Option<Entry>)>, tries: usize) -> u64 {
        self.jobs += 1;
        let job = self.jobs;
        self.sending
            .retain(|s| s.root != root || !clips.iter().any(|(id, _)| *id == s.id));
        self.sending
            .extend(clips.into_iter().map(|(id, entry)| Sending {
                job,
                root: root.to_path_buf(),
                id,
                entry,
                tries,
                by_hand: false,
            }));
        job
    }

    /// What the Recycle Bin took of each clip of job `job`, whenever the
    /// answer comes. A clip whose video stayed shows again at once, and a scan tells
    /// it as it is. Files a clip whose video went left behind are sent again after a
    /// wait, [`RECYCLE_AGAIN`].
    pub fn recycled(
        &mut self,
        job: u64,
        clips: Vec<Recycled>,
        now: Timestamp,
        out: &mut Vec<Effect>,
    ) {
        let mut rescan = false;
        let mut stayed = Vec::new();
        for recycled in clips {
            let Some(at) = self
                .sending
                .iter()
                .position(|s| s.job == job && s.root == recycled.root && s.id == recycled.id)
            else {
                continue; // a newer send of the clip replaced this one
            };
            let sent = self.sending.remove(at);
            let (tries, by_hand) = (sent.tries, sent.by_hand);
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
                        if by_hand {
                            // Seconds after the delete, the card alone would come back.
                            out.push(Effect::Cue(cue::FAILED));
                        }
                        if recycled.root == self.root {
                            self.refused.insert(recycled.id);
                            stayed.extend(sent.entry);
                        }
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
        if !stayed.is_empty() {
            self.put_back(stayed, out);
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
            let job = self.send(&left.root, vec![(left.id.clone(), None)], left.tries);
            out.push(Effect::RecycleRest {
                job,
                root: left.root,
                id: left.id,
            });
        }
    }

    /// Clean-up time: what [`to_clean`] takes with these limits
    /// (each 0: none) goes to the Recycle Bin, never further. Exports are kept. The
    /// age limit waits while the wall clock is not believed, having just jumped.
    /// Returns whether it is.
    pub fn clean(
        &mut self,
        now_unix_ms: i64,
        days: u32,
        cap_bytes: u64,
        out: &mut Vec<Effect>,
    ) -> bool {
        out.push(Effect::Schedule {
            after: CLEAN_EVERY,
            timer: Timer::Clean,
        });
        let believed = self.clock.look(now_unix_ms);
        // Kept for the next run: a jump at once, else once a day.
        let kept = self.index.clock;
        let moved = self.clock.seen_unix_ms.saturating_sub(kept.seen_unix_ms);
        if self.clock.ran_ms < kept.ran_ms || moved.saturating_abs() >= DAY_MS {
            self.write(out);
        }
        let days = if believed { days } else { 0 };
        let ids = to_clean(&self.index.entries, now_unix_ms, days, cap_bytes);
        if ids.is_empty() {
            return believed;
        }
        let ids = self.free_to_go(ids);
        if ids.is_empty() {
            return believed;
        }
        let going = |e: &mut Entry| ids.contains(&e.id);
        let mut clips: Vec<Entry> = self.index.entries.extract_if(.., going).collect();
        clips.sort_by_key(|e| e.started_unix_ms); // the oldest first, should Glint quit
        self.changed(out);
        out.push(Effect::Signal(Signal::ClipsRecycled {
            count: clips.len(),
            cleaned: true,
        }));
        self.recycle(self.root.clone(), clips, out);
        believed
    }
}
