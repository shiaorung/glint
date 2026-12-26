//! Installing and uninstalling, step by step, over a [`World`] that stands for
//! Windows, so a test can fail any step and look at what is left.
//!
//! An update that fails puts the old Glint back, whole, and starts what was running
//! again. An uninstall that fails keeps its entry in Settings > Apps, and the setup
//! that entry runs, until everything else has gone, so it can be tried again.

use std::path::Path;

use crate::files::{self, Update};
use crate::plan::{APP_EXE, SERVICE_EXE};

/// What became of a program asked to quit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quit {
    /// It was not running.
    NotRunning,
    /// It ended.
    Ended,
    /// It still runs, with something to finish: its file moves aside while it does.
    StillEnding,
    /// It still runs, and answers nothing.
    Hung,
}

/// What a setup asks of Windows.
pub trait World {
    /// Asks the open app to close, and waits a while for it.
    fn close_app(&mut self) -> Quit;
    /// Asks the running service to quit, and waits a while for it.
    fn stop_service(&mut self) -> Quit;
    /// Ends `program` where it still runs from the install folder, and nothing else.
    fn end(&mut self, program: &str) -> Quit;
    /// Starts `program`, one of those installed.
    fn start(&mut self, program: &str) -> Result<(), String>;
    /// Puts Glint in the Start menu.
    fn add_shortcut(&mut self) -> Result<(), String>;
    /// Takes it out again.
    fn remove_shortcut(&mut self) -> Result<(), String>;
    /// Puts Glint, `bytes` large, in Settings > Apps.
    fn add_entry(&mut self, bytes: u64) -> Result<(), String>;
    /// Takes it out again.
    fn remove_entry(&mut self) -> Result<(), String>;
    /// Stops this install from starting with Windows.
    fn remove_startup(&mut self) -> Result<(), String>;
    /// Has a copy of the setup kept in the install folder uninstall from here on: it can
    /// delete the kept one, which cannot delete itself.
    fn hand_over(&mut self) -> Result<(), String>;
}

/// Installs `new` (name and contents, `bytes` in all) into `dir`, or updates what
/// is there, then opens Glint if `open`. If not, a service that was running runs again.
pub fn install(
    dir: &Path,
    new: &[(&str, &[u8])],
    bytes: u64,
    open: bool,
    world: &mut impl World,
) -> Result<(), String> {
    let first = !files::installed(dir);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Everything is written while Glint still runs: a full drive changes nothing.
    let mut update = Update::stage(dir, new).map_err(|e| e.to_string())?;
    let (app, service) = stop(world);
    // The app starts the service itself.
    let start = if open {
        Some(APP_EXE)
    } else {
        (service != Quit::NotRunning).then_some(SERVICE_EXE)
    };
    if service == Quit::StillEnding && start == Some(SERVICE_EXE) {
        outwait(world);
    }
    let done = put_in_place(&mut update, bytes, start, world);
    if done.is_ok() {
        update.keep();
        return Ok(());
    }
    update.undo();
    if first {
        for gone in [world.remove_shortcut(), world.remove_entry()] {
            if let Err(error) = gone {
                tracing::warn!(%error, "not taken back");
            }
        }
    }
    if service == Quit::StillEnding {
        outwait(world);
    }
    for (was, program) in [(service, SERVICE_EXE), (app, APP_EXE)] {
        if was != Quit::NotRunning
            && let Err(error) = world.start(program)
        {
            tracing::warn!(%error, program, "not started again");
        }
    }
    done
}

/// Asks the app and then the service to quit: while it is open, the app starts a service
/// that went away. An app that has not when its time is up is ended: left running, it would
/// be what opens again. A service is only where it hangs, for one that does not may be
/// writing a clip: it ends when that is done, and the app starts the new one then.
fn stop(world: &mut impl World) -> (Quit, Quit) {
    let app = match world.close_app() {
        Quit::StillEnding | Quit::Hung => world.end(APP_EXE),
        quit @ (Quit::NotRunning | Quit::Ended) => quit,
    };
    let service = match world.stop_service() {
        Quit::Hung => world.end(SERVICE_EXE),
        quit @ (Quit::NotRunning | Quit::Ended | Quit::StillEnding) => quit,
    };
    (app, service)
}

/// How often a service that still has clips to write is waited for once more: ten minutes
/// in all.
const PATIENCE: usize = 20;

/// Waits for a service that is still writing: a second one will not start beside it.
fn outwait(world: &mut impl World) {
    let mut waits = (0..PATIENCE).map(|_| world.stop_service());
    let _ = waits.find(|quit| *quit != Quit::StillEnding);
}

fn put_in_place(
    update: &mut Update,
    bytes: u64,
    start: Option<&str>,
    world: &mut impl World,
) -> Result<(), String> {
    update.swap().map_err(|e| e.to_string())?;
    world.add_shortcut()?;
    world.add_entry(bytes)?;
    start.map_or(Ok(()), |program| world.start(program))
}

/// Takes the installed programs out of `dir`, and Glint out of Windows. The user's
/// clips, settings, library and logs stay, wherever they are.
pub fn uninstall(dir: &Path, world: &mut impl World) -> Result<(), String> {
    remove_programs(dir, world)?;
    // These two are what tries again if any of this failed. The entry first: one that
    // runs a setup that is gone could never be taken away.
    world.remove_entry()?;
    files::remove_setup(dir).map_err(|e| e.to_string())
}

/// As [`uninstall`], by the setup kept in `dir`. The programs go before it is copied: on
/// a drive that is full, they are what makes room for the copy.
pub fn uninstall_itself(dir: &Path, world: &mut impl World) -> Result<(), String> {
    remove_programs(dir, world)?;
    world.hand_over()
}

/// What needs no room and can be done again: the programs and what starts them go.
fn remove_programs(dir: &Path, world: &mut impl World) -> Result<(), String> {
    stop(world);
    files::remove_programs(dir).map_err(|e| e.to_string())?;
    world.remove_startup()?;
    world.remove_shortcut()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{INSTALLED, SETUP_EXE};

    /// What was asked of Windows, and the first thing it refuses.
    struct Fake {
        app: Quit,
        service: Quit,
        /// How often the service is still writing when it is asked.
        writes: usize,
        refuses: &'static str,
        asked: Vec<String>,
        /// The install folder, and what stood in it as the setup was to be copied.
        dir: std::path::PathBuf,
        left: Vec<String>,
    }

    impl Fake {
        /// Glint open, refusing `refuses`.
        fn open(refuses: &'static str) -> Self {
            Self {
                app: Quit::Ended,
                service: Quit::Ended,
                writes: 0,
                refuses,
                asked: Vec::new(),
                dir: std::path::PathBuf::new(),
                left: Vec::new(),
            }
        }

        fn ask(&mut self, what: &str) -> Result<(), String> {
            self.asked.push(what.to_owned());
            if self.refuses == what {
                self.refuses = "";
                return Err(format!("{what} refused"));
            }
            Ok(())
        }

        fn at(&self, what: &str) -> usize {
            self.asked
                .iter()
                .position(|a| a == what)
                .unwrap_or_else(|| panic!("{what} not in {:?}", self.asked))
        }
    }

    impl World for Fake {
        fn close_app(&mut self) -> Quit {
            let _ = self.ask("close app");
            self.app
        }
        fn stop_service(&mut self) -> Quit {
            let _ = self.ask("stop service");
            if self.writes > 0 {
                self.writes -= 1;
                return Quit::StillEnding;
            }
            self.service
        }
        fn end(&mut self, program: &str) -> Quit {
            match self.ask(&format!("end {program}")) {
                Ok(()) => Quit::Ended,
                Err(_) => Quit::StillEnding,
            }
        }
        fn start(&mut self, program: &str) -> Result<(), String> {
            self.ask(&format!("start {program}"))
        }
        fn add_shortcut(&mut self) -> Result<(), String> {
            self.ask("add shortcut")
        }
        fn remove_shortcut(&mut self) -> Result<(), String> {
            self.ask("remove shortcut")
        }
        fn add_entry(&mut self, _: u64) -> Result<(), String> {
            self.ask("add entry")
        }
        fn remove_entry(&mut self) -> Result<(), String> {
            self.ask("remove entry")
        }
        fn remove_startup(&mut self) -> Result<(), String> {
            self.ask("remove startup")
        }
        fn hand_over(&mut self) -> Result<(), String> {
            self.left = files(&self.dir).into_iter().map(|(n, _)| n).collect();
            self.ask("hand over")
        }
    }

    fn everything(contents: &[u8]) -> Vec<(&'static str, &[u8])> {
        INSTALLED.iter().map(|name| (*name, contents)).collect()
    }

    fn update(dir: &Path, world: &mut Fake) -> Result<(), String> {
        install(dir, &everything(b"new"), 33, true, world)
    }

    /// A folder with Glint installed, and what else a person keeps there.
    fn old_install() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("dir");
        for (name, bytes) in everything(b"old") {
            std::fs::write(dir.path().join(name), bytes).expect("write");
        }
        std::fs::write(dir.path().join("2026-12-21_10-00-00.mp4"), b"clip").expect("write");
        std::fs::create_dir(dir.path().join("Valorant")).expect("folder");
        std::fs::write(dir.path().join("Valorant/config.toml"), b"mine").expect("write");
        dir
    }

    /// Without the window opened, which would start it, the service is what records.
    #[test]
    fn a_quiet_update_leaves_a_service_that_ran_running() {
        let dir = old_install();
        let quiet = |world: &mut Fake| install(dir.path(), &everything(b"new"), 33, false, world);
        for was in [Quit::Ended, Quit::StillEnding] {
            let mut world = Fake::open("");
            world.service = was;
            assert_eq!(quiet(&mut world), Ok(()));
            let started: Vec<_> = (world.asked.iter())
                .filter(|a| a.starts_with("start"))
                .collect();
            assert_eq!(started, ["start glint-service.exe"], "{was:?}");
        }
        let mut world = Fake::open("");
        world.service = Quit::NotRunning;
        assert_eq!(quiet(&mut world), Ok(()));
        assert!(!world.asked.iter().any(|a| a.starts_with("start")));
    }

    /// Every file under `dir`, with its contents.
    fn files(dir: &Path) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).expect("list") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                out.extend(files(&path));
            } else {
                out.push((
                    path.file_name()
                        .expect("name")
                        .to_string_lossy()
                        .into_owned(),
                    String::from_utf8(std::fs::read(&path).expect("read")).expect("text"),
                ));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn an_update_puts_every_new_file_in_place_and_leaves_nothing_beside_them() {
        let dir = old_install();
        let mut world = Fake::open("");
        assert_eq!(update(dir.path(), &mut world), Ok(()));
        let new = files(dir.path());
        assert_eq!(new.len(), INSTALLED.len() + 2, "{new:?}");
        for (name, contents) in &new {
            let want = match name.as_str() {
                "2026-12-21_10-00-00.mp4" => "clip",
                "config.toml" => "mine",
                _ => "new",
            };
            assert_eq!(contents, want, "{name}");
        }
        assert!(world.at("close app") < world.at("stop service"));
    }

    /// The new files are written before anything is stopped: one that cannot be, as
    /// on a full drive, changes nothing at all.
    #[test]
    fn an_update_without_room_for_the_new_files_changes_nothing() {
        let dir = old_install();
        // A folder where the third new file goes: it cannot be written.
        std::fs::create_dir(dir.path().join(format!("{}.new", INSTALLED[2]))).expect("folder");
        let before = files(dir.path());
        let mut world = Fake::open("");
        assert!(update(dir.path(), &mut world).is_err());
        assert_eq!(files(dir.path()), before);
        assert_eq!(world.asked, [""; 0], "Glint runs on");
    }

    /// A new file taken away as it is about to go in (by a virus scanner, say).
    #[test]
    fn an_update_that_fails_halfway_puts_every_old_file_back() {
        let dir = old_install();
        let new = everything(b"new");
        let mut staged = Update::stage(dir.path(), &new).expect("staged");
        std::fs::remove_file(dir.path().join(format!("{}.new", INSTALLED[4]))).expect("taken");
        assert!(staged.swap().is_err());
        assert_eq!(
            std::fs::read(dir.path().join(INSTALLED[0])).expect("read"),
            b"new",
            "the first were in place"
        );
        staged.undo();
        assert_eq!(files(dir.path()), files(old_install().path()));
    }

    #[test]
    fn an_update_windows_refuses_leaves_the_old_glint_whole_and_running() {
        for step in ["add shortcut", "add entry", "start glint-app.exe"] {
            let dir = old_install();
            let before = files(dir.path());
            let mut world = Fake::open(step);
            assert!(update(dir.path(), &mut world).is_err(), "{step}");
            assert_eq!(files(dir.path()), before, "{step}");
            let end = &world.asked[world.asked.len() - 2..];
            assert_eq!(
                end,
                ["start glint-service.exe", "start glint-app.exe"],
                "{step}"
            );
            assert!(!world.asked.iter().any(|a| a.starts_with("remove")));
        }
    }

    #[test]
    fn a_failed_update_starts_only_what_was_running() {
        let dir = old_install();
        let mut world = Fake::open("add shortcut");
        world.app = Quit::NotRunning;
        assert!(update(dir.path(), &mut world).is_err());
        assert_eq!(
            world.asked.last().expect("asked"),
            "start glint-service.exe"
        );
        world.service = Quit::NotRunning;
        world.refuses = "add shortcut";
        world.asked.clear();
        assert!(update(dir.path(), &mut world).is_err());
        assert!(!world.asked.iter().any(|a| a.starts_with("start")));
    }

    #[test]
    fn a_first_install_that_fails_leaves_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let mut world = Fake::open("add entry");
        world.app = Quit::NotRunning;
        world.service = Quit::NotRunning;
        assert!(update(dir.path(), &mut world).is_err());
        assert_eq!(files(dir.path()), []);
        world.at("remove shortcut");
        world.at("remove entry");
    }

    /// Clips and settings stay even where they were put in the install folder itself.
    #[test]
    fn an_uninstall_takes_only_what_was_installed() {
        let dir = old_install();
        std::fs::write(dir.path().join("glint.exe.old"), b"aside").expect("write");
        let mut world = Fake::open("");
        assert_eq!(uninstall(dir.path(), &mut world), Ok(()));
        let left: Vec<String> = files(dir.path()).into_iter().map(|(n, _)| n).collect();
        assert_eq!(left, ["2026-12-21_10-00-00.mp4", "config.toml"]);
        assert!(world.at("close app") < world.at("stop service"));
        assert_eq!(world.asked.last().expect("asked"), "remove entry");
    }

    /// Clips fill a drive, and Glint is taken off it to make room: nothing is written
    /// before its programs are gone, and a copy that has no room even then leaves what
    /// tries again.
    #[test]
    fn a_full_drive_keeps_nobody_from_uninstalling() {
        let dir = old_install();
        let mut world = Fake::open("hand over");
        world.dir = dir.path().to_path_buf();
        let own = [SETUP_EXE, "2026-12-21_10-00-00.mp4", "config.toml"];
        assert!(uninstall_itself(dir.path(), &mut world).is_err());
        let mut left = world.left.clone();
        left.sort_by_key(|name| own.iter().position(|o| o == name));
        assert_eq!(left, own, "the programs made room for the copy");
        assert!(world.at("stop service") < world.at("hand over"));
        assert!(!world.asked.iter().any(|a| a == "remove entry"));
        // Tried again, it goes on from there, and the copy takes the rest.
        assert_eq!(uninstall_itself(dir.path(), &mut world), Ok(()));
        assert_eq!(uninstall(dir.path(), &mut world), Ok(()));
        assert_eq!(world.asked.last().expect("asked"), "remove entry");
        assert!(!dir.path().join(SETUP_EXE).exists());
    }

    /// The entry in Settings > Apps, and the setup it runs, stay until the end.
    #[test]
    fn an_uninstall_that_fails_can_be_tried_again() {
        let dir = old_install();
        // The service's file will not go: a folder with something in it stands there.
        let held = dir.path().join(SERVICE_EXE);
        std::fs::remove_file(&held).expect("removed");
        std::fs::create_dir(&held).expect("folder");
        std::fs::write(held.join("x"), b"x").expect("write");
        let mut world = Fake::open("");
        assert!(uninstall(dir.path(), &mut world).is_err());
        assert!(!world.asked.iter().any(|a| a.starts_with("remove")));
        for name in INSTALLED {
            assert!(dir.path().join(name).exists(), "{name}");
        }
        std::fs::remove_dir_all(&held).expect("let go");
        for step in ["remove startup", "remove shortcut", "remove entry"] {
            world.refuses = step;
            assert!(uninstall(dir.path(), &mut world).is_err(), "{step}");
            assert!(dir.path().join(SETUP_EXE).exists(), "{step}");
        }
        assert_eq!(uninstall(dir.path(), &mut world), Ok(()));
        assert_eq!(world.asked.last().expect("asked"), "remove entry");
        assert!(!dir.path().join(SETUP_EXE).exists());
    }

    /// A Glint that has stopped answering, or still has something to do, would only be
    /// brought forward again by the new one: it is ended before the new one opens. One
    /// that quits is not.
    #[test]
    fn a_program_that_does_not_quit_is_ended_before_the_new_one_opens() {
        let dir = old_install();
        let mut world = Fake::open("");
        assert_eq!(update(dir.path(), &mut world), Ok(()));
        assert!(!world.asked.iter().any(|a| a.starts_with("end")));
        world.asked.clear();
        (world.app, world.service) = (Quit::StillEnding, Quit::Hung);
        assert_eq!(update(dir.path(), &mut world), Ok(()));
        assert_eq!(
            world.asked,
            [
                "close app",
                "end glint-app.exe",
                "stop service",
                "end glint-service.exe",
                "add shortcut",
                "add entry",
                "start glint-app.exe",
            ]
        );
        // One that cannot be ended either: the update goes on round it.
        world.refuses = "end glint-service.exe";
        world.asked.clear();
        assert_eq!(update(dir.path(), &mut world), Ok(()));
        assert_eq!(world.asked.last().expect("asked"), "start glint-app.exe");
        // An uninstall as well, before the programs go.
        world.asked.clear();
        assert_eq!(uninstall(dir.path(), &mut world), Ok(()));
        assert!(world.at("end glint-service.exe") < world.at("remove startup"));
    }

    /// A service that takes its time may have a long clip to write, to a slow drive: it is
    /// not ended, whatever else the setup does. A quiet update waits on for it, as the new
    /// one will not start beside it.
    #[test]
    fn a_service_still_writing_a_clip_is_left_to_finish() {
        let dir = old_install();
        let mut world = Fake::open("");
        world.writes = 1;
        assert_eq!(update(dir.path(), &mut world), Ok(()));
        assert_eq!(world.asked.last().expect("asked"), "start glint-app.exe");
        // It writes on for minutes.
        world.asked.clear();
        world.writes = 6;
        let quiet = install(dir.path(), &everything(b"new"), 33, false, &mut world);
        assert_eq!(quiet, Ok(()));
        assert_eq!(world.writes, 0, "it was waited for");
        assert_eq!(
            world.asked.last().expect("asked"),
            "start glint-service.exe"
        );
        // For ever: the update goes through all the same.
        world.writes = usize::MAX;
        let quiet = install(dir.path(), &everything(b"new"), 33, false, &mut world);
        assert_eq!(quiet, Ok(()));
        world.refuses = "add entry";
        assert!(update(dir.path(), &mut world).is_err());
        assert_eq!(uninstall(dir.path(), &mut world), Ok(()));
        assert!(!world.asked.iter().any(|a| a.starts_with("end")));
    }

    /// A program that will not end in time is renamed, not deleted, while it runs:
    /// an update goes through, and one that fails puts it back under its own name.
    #[cfg(windows)]
    #[test]
    fn an_update_goes_round_a_program_still_running() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let dir = old_install();
        let service = dir.path().join(SERVICE_EXE);
        let ping = std::env::var("SystemRoot").expect("Windows") + r"\System32\ping.exe";
        std::fs::copy(ping, &service).expect("copy");
        let old = std::fs::read(&service).expect("read");
        let mut running = std::process::Command::new(&service)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("runs");
        let mut world = Fake::open("add entry");
        world.service = Quit::StillEnding;
        let failed = update(dir.path(), &mut world);
        let back = std::fs::read(&service).expect("read");
        let went = update(dir.path(), &mut world);
        let new = std::fs::read(&service).expect("read");
        let aside = dir.path().join(format!("{SERVICE_EXE}.old"));
        let held = aside.exists();
        running.kill().expect("stopped");
        running.wait().expect("ended");
        assert!(failed.is_err());
        assert!(back == old, "the old one is back in its place");
        assert_eq!(went, Ok(()));
        assert_eq!(new, b"new");
        assert!(held, "the one running moved aside");
        assert_eq!(update(dir.path(), &mut world), Ok(()));
        assert!(!aside.exists(), "and goes with the next update");
    }
}
