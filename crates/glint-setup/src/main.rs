//! `glint-setup`: installs Glint for the current user, or uninstalls it.
//!
//! It has no window. Installing puts the programs in place, adds the Start menu
//! shortcut and the Settings > Apps entry, then opens Glint, whose first run is the
//! welcome. A failure is told in one message box and logged.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use glint_setup::plan::{self, Mode};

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

/// How long a running Glint gets to quit.
#[cfg(windows)]
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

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

#[cfg(windows)]
fn install(quiet: bool) -> Result<(), String> {
    use glint_setup::{files, win};
    let carried = carried()?;
    let dir = plan::install_dir(&win::user_programs(true)?);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    files::clear_leftovers(&dir);

    // A running Glint is asked to quit first, as its own Quit would.
    if !win::stop_service(plan::SERVICE_WINDOW, QUIT_WAIT) {
        tracing::warn!("the service did not quit; its file moves aside");
    }
    if !win::close_windows_of(&dir.join(plan::APP_EXE), QUIT_WAIT) {
        tracing::warn!("the app did not close; its file moves aside");
    }

    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let setup = std::fs::read(&me).map_err(|e| e.to_string())?;
    let mut size = setup.len() as u64;
    for file in &carried {
        files::put(&dir, &file.name, &file.bytes).map_err(|e| format!("{}: {e}", file.name))?;
        size += file.bytes.len() as u64;
        tracing::info!(name = %file.name, bytes = file.bytes.len(), "installed");
    }
    if !same_file(&me, &dir.join(plan::SETUP_EXE)) {
        files::put(&dir, plan::SETUP_EXE, &setup).map_err(|e| e.to_string())?;
    }
    let icon = glint_setup::icon::glint_ico();
    files::put(&dir, plan::ICON, &icon).map_err(|e| e.to_string())?;
    size += icon.len() as u64;

    let app = dir.join(plan::APP_EXE);
    win::shortcut(
        &win::start_menu()?.join(plan::SHORTCUT),
        &app,
        &dir,
        &dir.join(plan::ICON),
    )?;
    win::write_values(
        plan::UNINSTALL_KEY,
        &plan::uninstall_values(&dir, env!("CARGO_PKG_VERSION"), size),
    )?;
    tracing::info!(dir = %dir.display(), bytes = size, "installed");
    if !quiet {
        std::process::Command::new(&app)
            .current_dir(&dir)
            .spawn()
            .map_err(|e| format!("open Glint: {e}"))?;
    }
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
    use glint_setup::{files, win};
    let dir = match dir {
        Some(dir) => dir,
        None => plan::install_dir(&win::user_programs(false)?),
    };
    // The kept setup cannot remove itself: a copy in the temporary folder does it.
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if me.parent().is_some_and(|p| same_file(p, &dir)) {
        let copy = std::env::temp_dir().join(format!("glint-uninstall-{}.exe", std::process::id()));
        std::fs::copy(&me, &copy).map_err(|e| e.to_string())?;
        std::process::Command::new(&copy)
            .args(["--uninstall", "--dir"])
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    if !win::stop_service(plan::SERVICE_WINDOW, QUIT_WAIT) {
        tracing::warn!("the service did not quit");
    }
    let _ = win::close_windows_of(&dir.join(plan::APP_EXE), QUIT_WAIT);
    // Starting with Windows goes if it starts this install's service.
    if win::read_text(RUN_KEY, RUN_VALUE).is_some_and(|c| plan::runs_from(&c, &dir)) {
        win::delete_value(RUN_KEY, RUN_VALUE)?;
        win::delete_value(APPROVED_KEY, RUN_VALUE)?;
    }
    let lnk = win::start_menu()?.join(plan::SHORTCUT);
    if lnk.exists() {
        std::fs::remove_file(&lnk).map_err(|e| e.to_string())?;
    }
    win::delete_key(plan::UNINSTALL_KEY)?;

    // The programs go; the user's clips, settings, library and logs stay.
    files::clear_leftovers(&dir);
    for name in plan::INSTALLED {
        remove_patiently(&dir.join(name))?;
    }
    files::clear_leftovers(&dir);
    let _ = std::fs::remove_dir(&dir);
    tracing::info!(dir = %dir.display(), "uninstalled");
    Ok(())
}

/// Removes `path`, waiting a little while the program that ran from it (the kept
/// setup that started this copy) finishes ending.
#[cfg(windows)]
fn remove_patiently(path: &Path) -> Result<(), String> {
    for _ in 0..50 {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
}
