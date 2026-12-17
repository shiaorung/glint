//! Putting files in place without leaving a half-written one: each is written beside
//! its place, flushed, then renamed over it. A program still running from the old
//! file is moved aside first (Windows lets a running program be renamed, not
//! deleted); what is left aside is cleared at the next install or uninstall.

use std::io::Write;
use std::path::Path;

use crate::plan::{aside, leftovers};

/// Writes `bytes` to `dir/name` atomically, moving a file in use aside.
pub fn put(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let target = dir.join(name);
    let fresh = dir.join(format!("{name}.new"));
    {
        let mut file = std::fs::File::create(&fresh)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if target.exists() && std::fs::remove_file(&target).is_err() {
        let mut n = 0;
        loop {
            let away = dir.join(aside(name, n));
            if !away.exists() {
                std::fs::rename(&target, &away)?;
                break;
            }
            n += 1;
            if n > 100 {
                return Err(std::io::Error::other("too many old copies"));
            }
        }
    }
    std::fs::rename(&fresh, &target)
}

/// Removes what earlier installs left behind in `dir`, as far as it can (a copy
/// still running stays until the next time).
pub fn clear_leftovers(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for name in leftovers(names.iter().map(String::as_str)) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_put_in_place_and_replaced_whole() {
        let dir = tempfile::tempdir().expect("dir");
        put(dir.path(), "glint.exe", b"one").expect("put");
        put(dir.path(), "glint.exe", b"two").expect("put again");
        assert_eq!(
            std::fs::read(dir.path().join("glint.exe")).expect("read"),
            b"two"
        );
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("list")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["glint.exe"], "nothing left beside it");
    }

    #[test]
    fn leftovers_are_cleared_and_other_files_stay() {
        let dir = tempfile::tempdir().expect("dir");
        for name in ["glint.exe.old", "glint-app.exe.new", "notes.txt"] {
            std::fs::write(dir.path().join(name), b"x").expect("write");
        }
        clear_leftovers(dir.path());
        assert!(dir.path().join("notes.txt").exists());
        assert!(!dir.path().join("glint.exe.old").exists());
        assert!(!dir.path().join("glint-app.exe.new").exists());
    }
}
