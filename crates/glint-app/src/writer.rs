//! What the app changes in its files, written on a thread of its own. A write is
//! flushed to the disk, which takes from a millisecond to a few hundred when a clip
//! is being written to it too: on the window's thread it held the very frame a
//! switch sets off on.
//!
//! One thread writes, in the order asked, so an older change never lands on a newer
//! one. [`Writer::finish`] writes what still waits before the program ends.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use glint_core::config::Overlay;

use crate::cache::{self, Cache};
use crate::settings::{self, Known, Section};

/// One change to one of the app's files.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The save hotkey, in the config.
    SaveHotkey(String),
    /// The clips folder, in the config.
    ClipsFolder(String),
    /// The overlay's settings, in the config.
    Overlay(Box<Overlay>),
    /// A section of the config.
    Section(Box<Section>),
    /// A share preset's size cap, in `presets.toml`.
    Cap {
        /// The preset's name.
        preset: String,
        /// Its cap, MB.
        size_mb: f64,
    },
    /// What the next start shows first.
    Cache(Box<Cache>),
}

/// The files the app writes.
#[derive(Clone, Debug)]
pub struct Files {
    /// `config.toml`.
    pub config: PathBuf,
    /// `presets.toml`.
    pub presets: PathBuf,
    /// The app's cache.
    pub cache: PathBuf,
}

impl Files {
    /// The user's.
    pub fn of_user() -> Self {
        Self {
            config: glint_core::paths::config_file(),
            presets: glint_core::paths::presets_file(),
            cache: cache::path(),
        }
    }
}

impl Change {
    /// The file it is in, and what in it: a later change of the same stands for this
    /// one.
    fn sets(&self) -> (&'static str, &str) {
        match self {
            Change::SaveHotkey(_) => ("config", "save hotkey"),
            Change::ClipsFolder(_) => ("config", "clips folder"),
            Change::Overlay(_) => ("config", "overlay"),
            Change::Section(section) => ("config", section.table()),
            Change::Cap { preset, .. } => ("presets", preset),
            Change::Cache(_) => ("cache", ""),
        }
    }

    /// Writes it; to the config, only what differs from `known`, the settings as last
    /// read or written here. True when it was kept; why not is logged.
    pub fn write(&self, files: &Files, known: &Mutex<Known>) -> bool {
        // A thread that panicked with it left whole settings: each write is one.
        let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
        let config = &files.config;
        let written = match self {
            Change::SaveHotkey(keys) => known.set(config, "hotkeys", "save", keys),
            Change::ClipsFolder(folder) => known.set(config, "clips", "folder", folder),
            Change::Overlay(overlay) => known.set_overlay(config, overlay),
            Change::Section(section) => known.set_section(config, section),
            Change::Cap { preset, size_mb } => settings::set_cap(&files.presets, preset, *size_mb),
            Change::Cache(cache) => cache::write(&files.cache, cache).map_err(|e| e.to_string()),
        };
        if let Err(error) = &written {
            let (file, what) = self.sets();
            tracing::warn!(%error, file, what, "a change was not written");
        }
        written.is_ok()
    }
}

/// Puts `change` last among those waiting, in place of any it stands for.
fn queue(waiting: &mut VecDeque<Change>, change: Change) {
    waiting.retain(|c| c.sets() != change.sets());
    waiting.push_back(change);
}

/// Writes the changes as they come until no more can, all of them. Of a file's changes
/// that were not written the last of each is told, together, once none of that file
/// waits.
fn run(changes: &Receiver<Change>, write: &dyn Fn(&Change) -> bool, tell: &dyn Fn(Told<'_>)) {
    let mut waiting = VecDeque::new();
    let mut refused: Vec<Change> = Vec::new();
    while let Ok(first) = changes.recv() {
        waiting.push_back(first);
        for more in changes.try_iter() {
            queue(&mut waiting, more);
        }
        while let Some(change) = waiting.pop_front() {
            let written = write(&change);
            for more in changes.try_iter() {
                queue(&mut waiting, more);
            }
            let file = change.sets().0;
            let last = waiting.iter().all(|c| c.sets().0 != file);
            if written && last {
                tell(Told::Kept(&change));
            }
            refused.retain(|c| c.sets() != change.sets());
            if !written {
                refused.push(change);
            }
            if last {
                let told: Vec<_> = refused.extract_if(.., |c| c.sets().0 == file).collect();
                if !told.is_empty() {
                    tell(Told::Refused(told));
                }
            }
        }
    }
}

/// What came of the changes, told on the writer's thread.
#[derive(Debug)]
pub enum Told<'a> {
    /// This one is in its file, with no other of that file waiting.
    Kept(&'a Change),
    /// These are not in their file, which stands as it was.
    Refused(Vec<Change>),
}

/// How a change is written, and who is told what came of it.
type Write = Arc<dyn Fn(&Change) -> bool + Send + Sync>;
type Tell = Arc<dyn Fn(Told<'_>) + Send + Sync>;

/// The thread that writes.
pub struct Writer {
    write: Write,
    tell: Tell,
    thread: Option<(Sender<Change>, JoinHandle<()>)>,
}

impl Writer {
    /// Writes each change with `write`, which says whether it was kept, and has `tell`
    /// told what came of them.
    pub fn new(
        write: impl Fn(&Change) -> bool + Send + Sync + 'static,
        tell: impl Fn(Told<'_>) + Send + Sync + 'static,
    ) -> Self {
        Self {
            write: Arc::new(write),
            tell: Arc::new(tell),
            thread: None,
        }
    }

    /// Has `change` written, and returns at once.
    pub fn change(&mut self, change: Change) {
        if self.thread.is_none() {
            self.thread = self.start();
        }
        let change = match &self.thread {
            Some((changes, _)) => changes.send(change).err().map(|e| e.0),
            None => Some(change),
        };
        // No thread to be had: here, rather than not at all.
        if let Some(change) = change {
            let written = (self.write)(&change);
            (self.tell)(if written {
                Told::Kept(&change)
            } else {
                Told::Refused(vec![change.clone()])
            });
        }
    }

    /// The thread, from the first change on.
    fn start(&self) -> Option<(Sender<Change>, JoinHandle<()>)> {
        let (changes, asked) = mpsc::channel();
        let (write, tell) = (Arc::clone(&self.write), Arc::clone(&self.tell));
        std::thread::Builder::new()
            .name("glint-writer".into())
            .spawn(move || run(&asked, &*write, &*tell))
            .ok()
            .map(|thread| (changes, thread))
    }

    /// Returns once everything asked for so far is written: before the program ends.
    pub fn finish(&mut self) {
        if let Some((changes, thread)) = self.thread.take() {
            drop(changes);
            let _ = thread.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(preset: &str, size_mb: f64) -> Change {
        Change::Cap {
            preset: preset.into(),
            size_mb,
        }
    }

    fn folder(name: &str) -> Change {
        Change::ClipsFolder(name.into())
    }

    /// Through a disk that takes its time: the caller goes on at once, the changes
    /// land in order, of two that wait the newer, and none is lost at the end.
    #[test]
    fn changes_are_written_in_order_off_the_thread_that_makes_them() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::new(Mutex::new(Vec::new()));
        let refused = Arc::new(Mutex::new(Vec::new()));
        let (disk, told) = (Arc::clone(&written), Arc::clone(&kept));
        let no = Arc::clone(&refused);
        let (begun, busy) = mpsc::channel();
        // Each write waits for its turn; once no more turns are given, none does.
        let (turns, turn) = mpsc::channel::<()>();
        let turn = Mutex::new(turn);
        let mut writer = Writer::new(
            move |change| {
                let _ = begun.send(());
                let _ = turn.lock().expect("lock").recv();
                disk.lock().expect("lock").push(change.clone());
                !matches!(change, Change::ClipsFolder(f) if f == "refused")
                    && !matches!(change, Change::Section(_))
            },
            move |tell| match tell {
                Told::Kept(change) => told.lock().expect("lock").push(change.clone()),
                Told::Refused(changes) => no.lock().expect("lock").push(changes),
            },
        );
        writer.change(folder("a"));
        busy.recv().expect("under way");
        let hotkey = Change::SaveHotkey("Alt+F10".into());
        for change in [
            cap("Discord", 50.0),
            folder("b"),
            hotkey.clone(),
            cap("Discord", 500.0),
            cap("X", 512.0),
            folder("c"),
        ] {
            writer.change(change);
        }
        assert!(written.lock().expect("lock").is_empty(), "still under way");
        drop(turns);
        writer.finish();
        let last = [hotkey, cap("Discord", 500.0), cap("X", 512.0), folder("c")];
        let all = written.lock().expect("lock").clone();
        assert_eq!(all[0], folder("a"));
        assert_eq!(all[1..], last);
        // Told once each file holds its last.
        assert_eq!(*kept.lock().expect("lock"), last[2..]);
        // Changed again after that, it writes again; one not kept is told as such.
        writer.change(folder("refused"));
        writer.finish();
        assert_eq!(written.lock().expect("lock").len(), 6);
        assert_eq!(kept.lock().expect("lock").len(), 2);
        assert_eq!(*refused.lock().expect("lock"), [vec![folder("refused")]]);
    }

    /// A file that takes nothing (a full disk, a mistake in it) refuses each change made
    /// meanwhile: they are told together, the last of each, and one written after all
    /// is not among them.
    #[test]
    fn what_a_file_does_not_take_is_told_once() {
        let (begun, busy) = mpsc::channel();
        let (turns, turn) = mpsc::channel::<bool>();
        let turn = Mutex::new(turn);
        let refused = Arc::new(Mutex::new(Vec::new()));
        let no = Arc::clone(&refused);
        let mut writer = Writer::new(
            move |_| {
                let _ = begun.send(());
                turn.lock().expect("lock").recv().unwrap_or(false)
            },
            move |tell| {
                if let Told::Refused(changes) = tell {
                    no.lock().expect("lock").push(changes);
                }
            },
        );
        writer.change(folder("a"));
        busy.recv().expect("under way");
        let hotkey = Change::SaveHotkey("Alt+F10".into());
        writer.change(hotkey.clone());
        writer.change(folder("b"));
        writer.change(cap("Discord", 50.0));
        drop(turns);
        writer.finish();
        let told = refused.lock().expect("lock").clone();
        assert_eq!(
            told,
            [vec![hotkey, folder("b")], vec![cap("Discord", 50.0)]]
        );
    }

    /// Each change lands in its file, whichever others share it.
    #[test]
    fn what_was_changed_is_in_the_files_once_it_is_finished() {
        use glint_core::config::{Config, Sound, Volume};
        let dir = tempfile::tempdir().expect("a folder");
        let files = Files {
            config: dir.path().join("config.toml"),
            presets: dir.path().join("presets.toml"),
            cache: dir.path().join("cache.bin"),
        };
        let to = files.clone();
        let known = Mutex::new(Known::default());
        let mut writer = Writer::new(move |change| change.write(&to, &known), |_| ());
        let sound = |volume| {
            Change::Section(Box::new(Section::Sound(Sound {
                master_volume: Volume::new(volume),
                ..Sound::default()
            })))
        };
        let cache = Cache {
            welcome: cache::Welcome::Done,
            ..Cache::default()
        };
        writer.change(Change::SaveHotkey("Alt+F9".into()));
        for step in 0u8..20 {
            writer.change(sound(f32::from(step) / 20.0));
        }
        writer.change(folder("E:/Clips"));
        writer.change(cap("Discord", 500.0));
        writer.change(Change::Cache(Box::new(cache.clone())));
        writer.finish();
        let config = std::fs::read_to_string(&files.config).expect("written");
        let config = glint_core::schema::load::<Config>(&config).expect("loads");
        assert_eq!(config.value.hotkeys.save, "Alt+F9");
        assert_eq!(config.value.clips.folder, "E:/Clips");
        assert_eq!(config.value.sound.master_volume, Volume::new(0.95));
        let presets = std::fs::read_to_string(&files.presets).expect("written");
        assert!(presets.contains("size_mb = 500.0"), "{presets}");
        assert_eq!(cache::read(&files.cache), Some(cache));
    }
}
