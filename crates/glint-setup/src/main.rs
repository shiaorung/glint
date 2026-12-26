//! `glint-setup`: installs Glint for the current user, or uninstalls it.
//!
//! It has no window. Installing puts the programs in place, adds the Start menu
//! shortcut and the Settings > Apps entry, then opens Glint, whose first run is the
//! welcome. A failure is told in one message box and logged.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[cfg(windows)]
use glint_setup::install::{Quit, World};
use glint_setup::plan::{self, Mode};
#[cfg(windows)]
use glint_setup::win;

/// The payload `cargo xtask package` built in (empty in any other build).
#[cfg(windows)]
static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));

fn main() -> ExitCode {
    let _log = glint_core::logging::init("glint-setup", &glint_core::paths::log_dir()).ok();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match plan::mode(&args) {
        Ok(mode) => mode,
        Err(usage) => {
            tracing::warn!(%usage, "bad arguments");
            return ExitCode::from(2);
        }
    };
    tracing::info!(?mode, version = env!("CARGO_PKG_VERSION"), "setup");
    run(&mode)
}

#[cfg(windows)]
fn run(mode: &Mode) -> ExitCode {
    let failure = match mode {
        Mode::Install { .. } => glint_ui::strings::SETUP_FAILED,
        Mode::Uninstall { .. } => glint_ui::strings::UNINSTALL_FAILED,
        Mode::Check => {
            return match carried() {
                Ok(files) => {
                    for f in &files {
                        tracing::info!(name = %f.name, bytes = f.bytes.len(), "carried");
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    tracing::error!(%error, "payload");
                    ExitCode::FAILURE
                }
            };
        }
    };
    // The copy that uninstalls waits for the kept setup that started it.
    let wait = match mode {
        Mode::Uninstall { dir: Some(_) } => CLAIM_WAIT,
        Mode::Install { .. } | Mode::Uninstall { dir: None } | Mode::Check => {
            std::time::Duration::ZERO
        }
    };
    let Some(_claim) = win::Claim::take(SETUP_MUTEX, wait) else {
        tracing::warn!("another setup is at work");
        return ExitCode::SUCCESS;
    };
    // Retry runs the whole step again: each part of it is safe to repeat.
    loop {
        let done = match mode {
            Mode::Install { quiet } => install(*quiet),
            Mode::Uninstall { dir } => uninstall(dir.clone()),
            Mode::Check => unreachable!("answered above"),
        };
        match done {
            Ok(()) => return ExitCode::SUCCESS,
            Err(error) => {
                tracing::error!(%error, "setup failed");
                if !glint_setup::win::ask_retry(failure) {
                    return ExitCode::FAILURE;
                }
            }
        }
    }
}

#[cfg(not(windows))]
fn run(_mode: &Mode) -> ExitCode {
    tracing::warn!("Glint installs on Windows only");
    ExitCode::FAILURE
}

/// Held by the setup at work, one in the session.
#[cfg(windows)]
const SETUP_MUTEX: &str = r"Local\Glint.Setup";

/// How long the copy that uninstalls waits for the setup that started it to end.
#[cfg(windows)]
const CLAIM_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long each of a running Glint's programs gets to quit: as long as the app itself
/// waits for the last edits to be written.
#[cfg(windows)]
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The programs this setup carries, checked whole.
#[cfg(windows)]
fn carried() -> Result<Vec<glint_setup::payload::File>, String> {
    let block = glint_setup::win::decompress(PAYLOAD)?;
    let files = glint_setup::payload::unpack(&block).map_err(|e| e.to_string())?;
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    if names != plan::SHIPPED {
        return Err(format!("carries {names:?}"));
    }
    Ok(files)
}

/// This user's Windows, with Glint in `dir`.
#[cfg(windows)]
struct Here {
    dir: PathBuf,
}

#[cfg(windows)]
impl World for Here {
    fn close_app(&mut self) -> Quit {
        let quit = win::close_app(&self.dir, QUIT_WAIT);
        if quit == Quit::StillEnding {
            tracing::warn!("the app did not close");
        }
        quit
    }

    fn stop_service(&mut self) -> Quit {
        let quit = win::stop_service(&self.dir, plan::SERVICE_WINDOW, QUIT_WAIT);
        if matches!(quit, Quit::StillEnding | Quit::Hung) {
            tracing::warn!(?quit, "the service did not quit");
        }
        quit
    }

    fn end(&mut self, program: &str) -> Quit {
        let quit = win::end(&self.dir, program);
        tracing::warn!(program, ?quit, "ended, as it did not quit");
        quit
    }

    fn start(&mut self, program: &str) -> Result<(), String> {
        std::process::Command::new(self.dir.join(program))
            .current_dir(&self.dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("open {program}: {e}"))
    }

    fn add_shortcut(&mut self) -> Result<(), String> {
        win::shortcut(
            &win::start_menu()?.join(plan::SHORTCUT),
            &self.dir.join(plan::APP_EXE),
            &self.dir,
            &self.dir.join(plan::ICON),
        )
    }

    fn remove_shortcut(&mut self) -> Result<(), String> {
        let lnk = win::start_menu()?.join(plan::SHORTCUT);
        if lnk.exists() {
            std::fs::remove_file(&lnk).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn add_entry(&mut self, bytes: u64) -> Result<(), String> {
        win::write_values(
            plan::UNINSTALL_KEY,
            &plan::uninstall_values(&self.dir, env!("CARGO_PKG_VERSION"), bytes),
        )
    }

    fn remove_entry(&mut self) -> Result<(), String> {
        win::delete_key(plan::UNINSTALL_KEY)
    }

    fn hand_over(&mut self) -> Result<(), String> {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let copy = std::env::temp_dir().join(format!("glint-uninstall-{}.exe", std::process::id()));
        std::fs::copy(&me, &copy).map_err(|e| format!("copy the setup: {e}"))?;
        std::process::Command::new(&copy)
            .args(["--uninstall", "--dir"])
            .arg(&self.dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("start the setup's copy: {e}"))
    }

    fn remove_startup(&mut self) -> Result<(), String> {
        // Only if it starts this install's service.
        if win::read_text(RUN_KEY, RUN_VALUE).is_some_and(|c| plan::runs_from(&c, &self.dir)) {
            win::delete_value(RUN_KEY, RUN_VALUE)?;
            win::delete_value(APPROVED_KEY, RUN_VALUE)?;
        }
        Ok(())
    }
}

#[cfg(windows)]
fn install(quiet: bool) -> Result<(), String> {
    let carried = carried()?;
    let dir = plan::install_dir(&win::user_programs(true)?);
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let setup = std::fs::read(&me).map_err(|e| e.to_string())?;
    let icon = glint_setup::icon::glint_ico();
    let mut files: Vec<(&str, &[u8])> = carried
        .iter()
        .map(|f| (f.name.as_str(), f.bytes.as_slice()))
        .collect();
    files.extend([(plan::ICON, icon.as_slice()), (plan::SETUP_EXE, &setup)]);
    let size = files.iter().map(|(_, bytes)| bytes.len() as u64).sum();
    if same_file(&me, &dir.join(plan::SETUP_EXE)) {
        files.pop(); // the kept setup is running: it is in place already
    }
    let mut here = Here { dir: dir.clone() };
    glint_setup::install::install(&dir, &files, size, !quiet, &mut here)?;
    tracing::info!(dir = %dir.display(), bytes = size, "installed");
    Ok(())
}

#[cfg(windows)]
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The Run entry's value name and keys (start with Windows, set by the app).
#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "Glint";

#[cfg(windows)]
fn uninstall(dir: Option<PathBuf>) -> Result<(), String> {
    let dir = match dir {
        Some(dir) => dir,
        None => plan::install_dir(&win::user_programs(false)?),
    };
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut here = Here { dir: dir.clone() };
    if me.parent().is_some_and(|p| same_file(p, &dir)) {
        glint_setup::install::uninstall_itself(&dir, &mut here)?;
        tracing::info!(dir = %dir.display(), "a copy uninstalls the rest");
        return Ok(());
    }
    glint_setup::install::uninstall(&dir, &mut here)?;
    tracing::info!(dir = %dir.display(), "uninstalled");
    Ok(())
}
