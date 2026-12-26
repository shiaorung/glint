//! Putting files in place so that a setup which fails partway changes nothing: every
//! new file is written whole beside its place and flushed; then each old file moves
//! aside and the new one takes its place; and only when all of them have are the old
//! ones deleted. Windows lets a running program be renamed, not deleted, so one still
//! ending is no trouble; what it leaves aside is cleared at the next install or
//! uninstall.

use std::io::{Error, ErrorKind, Result, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::plan::{INSTALLED, SETUP_EXE, aside, leftovers};

/// How often a file another program holds (a virus scanner reading a new one, a
/// program that is still ending) is asked for again, a tenth of a second apart.
const TRIES: u32 = if cfg!(test) { 3 } else { 50 };

/// New files on their way into the install folder.
#[derive(Debug)]
pub struct Update {
    dir: PathBuf,
    /// The files written beside their places.
    staged: Vec<String>,
    /// Those in place, in order, each with where the file before it went.
    swapped: Vec<(String, Option<PathBuf>)>,
}

impl Update {
    /// Writes `files` (name and contents) whole, each beside its place in `dir`. On
    /// an error nothing of them stays.
    pub fn stage(dir: &Path, files: &[(&str, &[u8])]) -> Result<Self> {
        let mut update = Self {
            dir: dir.to_path_buf(),
            staged: Vec::new(),
            swapped: Vec::new(),
        };
        for (name, bytes) in files {
            update.staged.push((*name).to_owned());
            if let Err(error) = write(&update.fresh(name), bytes) {
                update.undo();
                return Err(named(name, &error));
            }
        }
        Ok(update)
    }

    fn fresh(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.new"))
    }

    /// Puts every staged file in its place, the file before it aside. After an error,
    /// [`Update::undo`] puts back what moved.
    pub fn swap(&mut self) -> Result<()> {
        for name in self.staged.clone() {
            let target = self.dir.join(&name);
            let before = if target.exists() {
                let away = self.free_aside(&name)?;
                patiently(|| std::fs::rename(&target, &away)).map_err(|e| named(&name, &e))?;
                Some(away)
            } else {
                None
            };
            self.swapped.push((name.clone(), before));
            patiently(|| std::fs::rename(self.fresh(&name), &target))
                .map_err(|e| named(&name, &e))?;
        }
        Ok(())
    }

    fn free_aside(&self, name: &str) -> Result<PathBuf> {
        (0..=100)
            .map(|n| self.dir.join(aside(name, n)))
            .find(|away| !away.exists())
            .ok_or_else(|| Error::other(format!("{name}: too many old copies")))
    }

    /// Puts every old file back and removes the new ones.
    pub fn undo(self) {
        for (name, before) in self.swapped.iter().rev() {
            let target = self.dir.join(name);
            let back = match before {
                Some(away) => patiently(|| std::fs::rename(away, &target)),
                None => patiently(|| remove(&target)),
            };
            if let Err(error) = back {
                tracing::error!(%error, %name, "not put back");
            }
        }
        for name in &self.staged {
            if let Err(error) = patiently(|| remove(&self.fresh(name))) {
                tracing::warn!(%error, %name, "a new copy stays");
            }
        }
    }

    /// The new files stay: the old ones go, as far as they can (a program still
    /// ending keeps its own until the next time).
    pub fn keep(self) {
        clear_leftovers(&self.dir);
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// `error`, saying which file it is about.
fn named(name: &str, error: &Error) -> Error {
    Error::new(error.kind(), format!("{name}: {error}"))
}

/// Removes `path`; one that is not there is gone already.
fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Does `what`, again and again for a little while if it fails.
fn patiently(what: impl Fn() -> Result<()>) -> Result<()> {
    for _ in 1..TRIES {
        if what().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    what()
}

/// Whether `dir` holds any of what an install puts there.
pub fn installed(dir: &Path) -> bool {
    INSTALLED.iter().any(|name| dir.join(name).exists())
}

/// Removes everything an install put in `dir` but the setup, and nothing else. It
/// stops at the first file that will not go.
pub fn remove_programs(dir: &Path) -> Result<()> {
    clear_leftovers(dir);
    for name in INSTALLED.iter().filter(|name| **name != SETUP_EXE) {
        patiently(|| remove(&dir.join(name))).map_err(|e| named(name, &e))?;
    }
    Ok(())
}

/// Removes the setup an install kept in `dir`, then the folder if that leaves it
/// empty.
pub fn remove_setup(dir: &Path) -> Result<()> {
    patiently(|| remove(&dir.join(SETUP_EXE))).map_err(|e| named(SETUP_EXE, &e))?;
    clear_leftovers(dir);
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

/// Removes what earlier installs left behind in `dir`, as far as it can (a copy
/// still running stays until the next time).
fn clear_leftovers(dir: &Path) {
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
