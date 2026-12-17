//! Which workspace crates must build on any OS.
//!
//! Every directory in `crates/` must appear in exactly one list; a test enforces it,
//! so a new crate cannot skip the portability check by accident.

/// Crates that must build on any OS: Windows-only code sits behind a trait
/// with its implementation under `cfg(windows)` (platform seam).
pub(crate) const PORTABLE: &[&str] = &[
    "glint-core",
    "glint-capture",
    "glint-audio",
    "glint-encode",
    "glint-mux",
    "glint-compose",
    "glint-player",
    "glint-editor",
    "glint-share",
    "glint-ui",
    "glint-overlay",
    // The service and CLI binaries run on Windows, but their logic (control loop,
    // pipeline, saver, IPC, self-test) is portable and checked here too.
    "glint-service",
    "glint-cli",
    // The installer's payload layout and plan are portable; its Windows calls sit
    // behind cfg(windows).
    "glint-setup",
];

/// Binaries that only ship on Windows. Built on the host only.
pub(crate) const WINDOWS_ONLY: &[&str] = &["glint-app"];

/// A target without Windows, used to prove the portable crates do not depend on it.
pub(crate) const PORTABLE_TARGET: &str = "x86_64-unknown-linux-gnu";

#[cfg(test)]
mod tests {
    use super::{PORTABLE, WINDOWS_ONLY};
    use std::collections::BTreeSet;
    use std::path::Path;

    #[test]
    fn every_crate_is_classified_exactly_once() {
        let crates_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates");
        let on_disk: BTreeSet<String> = std::fs::read_dir(crates_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.join("Cargo.toml").is_file())
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();

        let mut classified = BTreeSet::new();
        for name in PORTABLE.iter().chain(WINDOWS_ONLY) {
            assert!(
                classified.insert((*name).to_owned()),
                "{name} is listed twice"
            );
        }

        assert_eq!(
            on_disk, classified,
            "add new crates to PORTABLE or WINDOWS_ONLY in xtask/src/crates.rs"
        );
    }
}
