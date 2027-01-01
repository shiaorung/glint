//! The functional-core check: code in the core takes data and returns
//! data. A line there that reads a clock, touches files, threads, the network, the
//! environment or the OS, or logs, fails `cargo xtask check` unless its file is a
//! listed adapter or the line says why with `// edge: <reason>`.
//!
//! Test modules are exempt: scanning a file stops at its first `#[cfg(test)]`.

use std::path::{Path, PathBuf};

/// Folders and files that make up the core, relative to the workspace root.
pub(crate) const CORE: &[&str] = &[
    "crates/glint-core/src",
    "crates/glint-mux/src",
    "crates/glint-service/src/logic",
    "crates/glint-encode/src/software.rs",
    "crates/glint-encode/src/pick.rs",
    "crates/glint-encode/src/x264_plan.rs",
    "crates/glint-encode/src/ff_plan.rs",
    "crates/glint-editor/src/plan.rs",
    "crates/glint-editor/src/output.rs",
    "crates/glint-setup/src/icon.rs",
    "crates/glint-setup/src/payload.rs",
    "crates/glint-setup/src/plan.rs",
    "crates/glint-app/src/app/offer.rs",
    "crates/glint-app/src/touch.rs",
    "crates/glint-app/src/presence.rs",
    "crates/glint-app/src/coast.rs",
    "crates/glint-app/src/keyed.rs",
    "crates/glint-app/src/magnet.rs",
    "crates/glint-app/src/identities.rs",
    "crates/glint-app/src/ring.rs",
    "crates/glint-app/src/pointer.rs",
    "crates/glint-app/src/arrange.rs",
    "crates/glint-app/src/able.rs",
    "crates/glint-app/src/advice.rs",
    "crates/glint-ui/src/blend.rs",
];

/// Core files that are edge adapters by design, and what each touches.
pub(crate) const ADAPTERS: &[(&str, &str)] = &[
    (
        "crates/glint-core/src/clock.rs",
        "SystemClock: the one monotonic clock read",
    ),
    (
        "crates/glint-core/src/calendar.rs",
        "UtcWallClock: the wall clock read",
    ),
    (
        "crates/glint-core/src/fsx.rs",
        "atomic file writes and folder listings",
    ),
    ("crates/glint-core/src/logging.rs", "the rotating log file"),
    (
        "crates/glint-core/src/paths.rs",
        "per-user folders from the environment",
    ),
];

/// Each of these in a core line means I/O, time, concurrency or the OS.
pub(crate) const FORBIDDEN: &[&str] = &[
    "std::fs",
    "fs::",
    "std::thread",
    "thread::",
    "std::net",
    "std::process",
    "process::",
    "std::env",
    "env::",
    "Instant::now",
    "SystemTime::now",
    "windows::",
    "tracing::",
    "mpsc",
    "Mutex",
];

/// The marker that lets one line through, followed by its reason.
const EDGE: &str = "// edge:";

/// One offending line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Violation {
    /// File, relative to the workspace root.
    pub file: String,
    /// 1-based line number.
    pub line: usize,
    /// The forbidden text found.
    pub found: &'static str,
}

/// Offending lines in one file's text. Comment lines and everything from the first
/// `#[cfg(test)]` on are skipped. A line passes when it ends in `// edge: <reason>`
/// or the line above is that comment (where rustfmt keeps it).
pub(crate) fn scan(file: &str, text: &str) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut excused = false;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#[cfg(test)]") {
            break;
        }
        let marker = line.find(EDGE).map(|at| line[at + EDGE.len()..].trim());
        if marker == Some("") {
            out.push(Violation {
                file: file.to_owned(),
                line: index + 1,
                found: "an `// edge:` marker with no reason",
            });
        }
        if trimmed.starts_with("//") {
            excused = marker.is_some();
            continue;
        }
        let pass = std::mem::take(&mut excused) || marker.is_some();
        if pass {
            continue;
        }
        if let Some(found) = FORBIDDEN.iter().find(|f| line.contains(*f)) {
            out.push(Violation {
                file: file.to_owned(),
                line: index + 1,
                found,
            });
        }
    }
    out
}

/// Every `.rs` file in the core, minus the adapters.
fn core_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack: Vec<PathBuf> = CORE.iter().map(|c| root.join(c)).collect();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                stack.extend(entries.flatten().map(|e| e.path()));
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
    files.retain(|f| !ADAPTERS.iter().any(|(a, _)| f.ends_with(a)));
    files.sort();
    files
}

/// Scans the whole core under `root`. `Err` lists what could not be read.
pub(crate) fn check(root: &Path) -> Result<Vec<Violation>, String> {
    let mut violations = Vec::new();
    let files = core_files(root);
    if files.is_empty() {
        return Err(format!("no core files under {}", root.display()));
    }
    for file in files {
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let name = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        violations.extend(scan(&name, &text));
    }
    Ok(violations)
}

#[cfg(test)]
mod tests {
    use super::{ADAPTERS, CORE, check, scan};
    use std::path::Path;

    #[test]
    fn io_in_the_core_is_caught_and_marked_or_commented_lines_pass() {
        let text = "\
use std::fs::File;
// std::thread in a comment is fine
let t = std::time::Instant::now(); // edge: the clock adapter
let u = Instant::now(); // edge:
// edge: the line below reads a file
let v = std::fs::read(p);
let w = std::fs::read(q);
#[cfg(test)]
mod tests { use std::fs; }
";
        let found: Vec<(usize, &str)> = scan("f.rs", text)
            .into_iter()
            .map(|v| (v.line, v.found))
            .collect();
        assert_eq!(
            found,
            [
                (1, "std::fs"),
                (4, "an `// edge:` marker with no reason"),
                (7, "std::fs")
            ],
            "the marker above covers one line only"
        );
    }

    #[test]
    fn the_workspace_core_is_pure_and_every_listed_path_exists() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for path in CORE.iter().chain(ADAPTERS.iter().map(|(p, _)| p)) {
            assert!(root.join(path).exists(), "{path} is listed but missing");
        }
        let violations = check(&root).unwrap();
        assert!(violations.is_empty(), "{violations:#?}");
    }
}
