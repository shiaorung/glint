//! The Glint daemon: tray icon, hotkeys, game detection, capture, encode,
//! the replay buffer and every clip write. No window needed to clip.
//!
//! Threads: this one runs the shell window (tray, hotkeys, a 1 Hz foreground and
//! config poll); `control` runs the service loop; plus the pipeline, saver, cue and
//! pipe threads it starts. Quitting writes every clip already asked for first.

// A tray daemon: release builds start with no console window, so starting the
// service (by the app or by hand) never opens a terminal. Logs go to the log file.
// Debug builds keep the console, for development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    windows_main::run()
}

#[cfg(not(windows))]
fn main() {
    unimplemented!("the Glint service runs on Windows only; see glint doctor --self-test");
}

#[cfg(windows)]
mod windows_main {
    use std::path::PathBuf;
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use glint_audio::wasapi::WasapiPlayer;
    use glint_core::clock::{Clock, SystemClock};
    use glint_core::config::Config;
    use glint_core::fsx::atomic_write;
    use glint_core::paths;
    use glint_core::profiles::Profiles;
    use glint_core::schema::{load, to_text};
    use glint_core::tokens::Tokens;
    use glint_service::ipc_server;
    use glint_service::service::{Deps, Event, Service};
    use glint_service::win::{detect, instance::Instance, pipe, platform, shell, time};
    use glint_service::worker::caught;

    pub(crate) fn run() -> ExitCode {
        detect::see_physical_pixels();
        let _log = match glint_core::logging::init("glint-service", &paths::log_dir()) {
            Ok(guard) => Some(guard),
            Err(error) => {
                eprintln_error(&format!("logging: {error}"));
                None
            }
        };
        let Some(_instance) = Instance::claim() else {
            tracing::info!("another Glint service is running in this session");
            return ExitCode::SUCCESS;
        };
        tracing::info!(version = env!("CARGO_PKG_VERSION"), "service starting");

        let (config, config_file) = open_config(paths::config_file());
        seed_presets(&paths::presets_file());
        let (profiles, profiles_file) = open_profiles(paths::profiles_file());
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let tokens = Tokens::builtin();
        let cues = Arc::new(WasapiPlayer::start(
            Arc::clone(&clock),
            config.sound.master_volume.get(),
            Box::new(move |rate| glint_ui::sfx::render_all(&tokens, rate)),
        ));

        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(shell::Shared::default());
        let hwnd = match shell::create(
            tx.clone(),
            Arc::clone(&clock),
            Arc::clone(&shared),
            config_file,
            profiles_file,
        ) {
            Ok(hwnd) => hwnd,
            Err(error) => {
                tracing::error!(%error, "shell window");
                return ExitCode::FAILURE;
            }
        };
        let window = hwnd.0 as isize;
        let closing = Arc::clone(&shared);
        let platform =
            platform::WindowsPlatform::new(hwnd, Arc::clone(&shared), Arc::clone(&clock));
        let deps = Deps {
            clock,
            wall: Arc::new(time::LocalWallClock),
            cues,
        };
        let control_tx = tx.clone();
        let control = std::thread::Builder::new()
            .name("glint-control".into())
            .spawn(move || {
                let ended = caught(|| {
                    let mut service = Service::new(config, platform, deps, control_tx);
                    // Before any window is judged, so the first capture has its profile.
                    if let Some(profiles) = profiles {
                        service.handle(Event::Profiles(profiles));
                    }
                    service.run(&rx);
                });
                // Without its loop the service would hold its place and do nothing;
                // gone, the app starts another.
                if ended.is_err() {
                    shell::close(window, &closing);
                }
            });
        if let Err(error) = &control {
            tracing::error!(%error, "control thread not started");
            shell::close(window, &shared);
        }

        let stop = Arc::new(AtomicBool::new(false));
        let pipe_name = pipe::name(None);
        let server = pipe_name
            .as_ref()
            .map_err(ToString::to_string)
            .and_then(|name| pipe::PipeListener::new(name).map_err(|e| e.to_string()))
            .and_then(|listener| {
                ipc_server::start(listener, tx.clone(), Arc::clone(&stop))
                    .map_err(|e| e.to_string())
            });
        if let Err(error) = &server {
            tracing::error!(%error, "CLI pipe unavailable; hotkeys still work");
        }

        shell::run();

        // The shell closes only after the control loop finished its last write.
        if let Ok(control) = control {
            let _ = control.join();
        }
        stop.store(true, Ordering::SeqCst);
        if let Ok(name) = &pipe_name {
            let _ = pipe::connect(name, Duration::from_millis(200));
        }
        if let Ok(server) = server {
            let _ = server.join();
        }
        tracing::info!("service exited");
        ExitCode::SUCCESS
    }

    /// Writes the seed presets when there is no `presets.toml`, so there is a file to
    /// edit. One that is there is never touched.
    fn seed_presets(path: &std::path::Path) {
        if path.exists() {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match to_text(&glint_core::presets::Presets::default()) {
            Ok(text) => {
                if let Err(error) = atomic_write(path, text.as_bytes()) {
                    tracing::warn!(%error, "could not write the seed presets.toml");
                }
            }
            Err(error) => tracing::warn!(%error, "seed presets not serialized"),
        }
    }

    /// The config, and its file to poll. One that could not be used is read again at
    /// the first poll, which tells why, or finds it let go by who held it.
    fn open_config(path: PathBuf) -> (Config, shell::SettingsFile) {
        let taken = shell::modified(&path);
        let config = load_config(&path);
        let taken = taken.filter(|_| config.is_some());
        let file = shell::SettingsFile::new(path, taken, false);
        (config.unwrap_or_default(), file)
    }

    /// The profiles, if there are any, and their file to poll, as [`open_config`]
    /// does the config.
    fn open_profiles(
        path: PathBuf,
    ) -> (Option<Result<Box<Profiles>, String>>, shell::SettingsFile) {
        let taken = shell::modified(&path);
        let profiles = shell::read_profiles(&path);
        let taken = taken.filter(|_| matches!(profiles, Some(Ok(_))));
        (profiles, shell::SettingsFile::new(path, taken, true))
    }

    /// The config file, created with every default on first run. A file that cannot
    /// be used is left untouched: `None`, and the defaults run instead.
    fn load_config(path: &std::path::Path) -> Option<Config> {
        match std::fs::read_to_string(path) {
            Ok(text) => match load::<Config>(&text) {
                Ok(loaded) => {
                    if !loaded.unknown_keys.is_empty() {
                        tracing::warn!(keys = ?loaded.unknown_keys, "unknown config keys ignored");
                    }
                    Some(loaded.value)
                }
                Err(error) => {
                    tracing::error!(%error, "config.toml not used; running with defaults");
                    None
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let config = Config::default();
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                match to_text(&config) {
                    Ok(text) => {
                        if let Err(error) = atomic_write(path, text.as_bytes()) {
                            tracing::warn!(%error, "could not write a default config.toml");
                        }
                    }
                    Err(error) => tracing::warn!(%error, "default config not serialized"),
                }
                Some(config)
            }
            Err(error) => {
                tracing::error!(%error, "config.toml unreadable; running with defaults");
                None
            }
        }
    }

    fn eprintln_error(message: &str) {
        #[expect(clippy::print_stderr, reason = "logging is not up yet")]
        {
            eprintln!("glint-service: {message}");
        }
    }
}
