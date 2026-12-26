//! Tracing setup shared by every Glint binary: a daily-rotated file per process in
//! [`crate::paths::log_dir`], plus stderr in debug builds.
//!
//! The filter comes from `GLINT_LOG`, default `info`: comma-separated `target=level`
//! pairs and a bare default level, as `RUST_LOG` without span or field filters, so no
//! regular expressions are built in.

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{Builder, Rotation};
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Rotated files kept per process before the oldest is deleted.
pub const KEEP_FILES: usize = 7;

/// Keeps the background log writer alive. Hold it until the process exits, or the
/// last lines may be lost.
#[must_use = "dropping the guard stops log writing"]
pub struct LogGuard {
    _worker: WorkerGuard,
}

/// Why logging could not start.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    /// The log folder could not be created or opened.
    #[error("cannot open log folder {path}: {source}")]
    Folder {
        /// The folder.
        path: String,
        /// The cause.
        source: std::io::Error,
    },
    /// A global subscriber was already installed in this process.
    #[error("logging was already initialised")]
    AlreadyInitialised,
}

/// Logs each panic before it unwinds, then lets it go on as before. A Glint program
/// has no console: without this one that ended, or a thread of it that did, left
/// nothing to tell why.
fn log_panics() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        tracing::error!(
            why = panic.payload_as_str(),
            thread = std::thread::current().name(),
            at = panic.location().map(ToString::to_string),
            "panicked"
        );
        before(panic);
    }));
}

/// Starts logging for the process `app` (for example `glint-service`) into `dir`,
/// its panics too.
pub fn init(app: &str, dir: &Path) -> Result<LogGuard, LogError> {
    let folder_error = |source| LogError::Folder {
        path: dir.display().to_string(),
        source,
    };
    std::fs::create_dir_all(dir).map_err(folder_error)?;
    let appender = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix(app)
        .filename_suffix("log")
        .max_log_files(KEEP_FILES)
        .build(dir)
        .map_err(|error| folder_error(std::io::Error::other(error)))?;
    let (writer, worker) = tracing_appender::non_blocking(appender);

    let filter = std::env::var("GLINT_LOG")
        .ok()
        .and_then(|value| value.parse::<Targets>().ok())
        .unwrap_or_else(|| Targets::new().with_default(LevelFilter::INFO));
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer);
    let stderr_layer = cfg!(debug_assertions)
        .then(|| tracing_subscriber::fmt::layer().with_writer(std::io::stderr));

    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .try_init()
        .map_err(|_| LogError::AlreadyInitialised)?;
    log_panics();
    Ok(LogGuard { _worker: worker })
}

#[cfg(test)]
mod tests {
    use super::init;

    /// One test, since a process starts its log once.
    #[test]
    fn writes_a_rotated_file_and_a_panic_s_last_words() {
        let dir = tempfile::tempdir().unwrap();
        let guard = init("glint-test", dir.path()).unwrap();
        tracing::info!(answer = 42, "hello from the test");
        let worker = std::thread::Builder::new()
            .name("glint-worker".into())
            .spawn(|| panic!("the {} went", "GPU"))
            .unwrap();
        assert!(worker.join().is_err());
        drop(guard);
        let file = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.to_string_lossy().contains("glint-test"))
            .expect("a log file");
        let text = std::fs::read_to_string(file).unwrap();
        assert!(text.contains("hello from the test"), "{text}");
        let panic = text
            .lines()
            .find(|line| line.contains("ERROR"))
            .unwrap_or_else(|| panic!("no word of the panic: {text}"));
        for said in ["the GPU went", "glint-worker", "logging.rs:"] {
            assert!(panic.contains(said), "{said}: {panic}");
        }
    }
}
