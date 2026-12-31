//! File writes that never leave a half-written file behind, and the folder
//! listings the app and the service both read.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::schema::{Schema, version_of};

/// Writes `bytes` to `path` atomically: write a temporary file in the same directory,
/// flush it to disk, then rename it over `path`.
///
/// A crash at any point leaves either the old file or the new one, never a mix. The
/// parent directory must exist. On failure the temporary file is removed.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = temp_path(path)?;
    let result = write_and_sync(&temp, bytes).and_then(|()| rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// How long to wait before each new try at a file another program holds, ms.
const HELD: [u64; 5] = [10, 20, 40, 80, 160];

/// Renames `from` to `to`, over what is there. A scanner or a backup that reads either
/// holds it for a moment, and Windows refuses meanwhile (`ERROR_ACCESS_DENIED` and
/// `ERROR_SHARING_VIOLATION`).
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tried = fs::rename(from, to);
    for wait in HELD {
        let held = |error: &io::Error| matches!(error.raw_os_error(), Some(5 | 32));
        if !tried.as_ref().is_err_and(held) {
            break;
        }
        std::thread::sleep(Duration::from_millis(wait));
        tried = fs::rename(from, to);
    }
    tried
}

/// Writes `text`, a whole file of schema `T`, over the one at `path`, as
/// [`atomic_write`] does. One of an older version there is kept beside it first, as
/// `<stem>.v<version>.<extension>`: the Glint that wrote it cannot read the new one, and
/// would start over from its defaults. Only once: the first kept of a version stays.
pub fn rewrite<T: Schema>(path: &Path, text: &str) -> io::Result<()> {
    let old = match fs::read(path) {
        Ok(old) => old,
        Err(error) if not_there(&error) => Vec::new(),
        Err(error) => return Err(error),
    };
    let version = std::str::from_utf8(&old).ok().and_then(version_of::<T>);
    if let Some(version) = version.filter(|version| *version < T::VERSION) {
        let kept = path.with_extension(format!("v{version}.{}", T::FORMAT.extension()));
        let written = NewFile::create(&kept).and_then(|mut file| {
            file.write_all(&old)?;
            file.commit()
        });
        match written {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            Ok(()) | Err(_) => {}
        }
    }
    atomic_write(path, text.as_bytes())
}

/// "No such file" to Windows (`ERROR_FILE_NOT_FOUND`) and Unix (`ENOENT`) alike.
const NO_SUCH_FILE: i32 = 2;

/// Whether `error` says the folder answered and the file is not in it. The error's
/// kind says so of a drive or a share away for a moment too.
pub fn not_there(error: &io::Error) -> bool {
    error.raw_os_error() == Some(NO_SUCH_FILE)
}

fn write_and_sync(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// `<dir>/.<name>.<pid>.<n>.tmp`, unique per process and call so concurrent writers
/// never share a temporary file.
fn temp_path(path: &Path) -> io::Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("no file name in {}", path.display()),
        )
    })?;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let temp_name = format!(".{}.{}.{n}.tmp", name.to_string_lossy(), std::process::id());
    Ok(path.with_file_name(temp_name))
}

/// Whether `folder` takes clips: a folder made in it and a file in that, as a save
/// makes them, both gone again after. An error says why it does not.
pub fn takes_clips(folder: &Path) -> io::Result<()> {
    let made = temp_path(&folder.join("Glint"))?;
    let file = made.join("Glint.mp4");
    fs::create_dir(&made)?;
    let written = File::create_new(&file)
        .map(drop)
        .and_then(|()| fs::remove_file(&file));
    written.and(fs::remove_dir(&made))
}

/// Whether `name` is a temporary file of [`atomic_write`] or [`NewFile`] made by a
/// process other than `own_pid`: once that process is gone, a write that never
/// finished.
pub fn left_by_another(name: &str, own_pid: u32) -> bool {
    let Some(inner) = name.strip_prefix('.').and_then(|n| n.strip_suffix(".tmp")) else {
        return false;
    };
    let mut parts = inner.rsplitn(3, '.');
    let (Some(n), Some(pid), Some(target)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !target.is_empty()
        && n.parse::<u64>().is_ok()
        && pid.parse::<u32>().is_ok_and(|pid| pid != own_pid)
}

/// A new file written in place of nothing: streamed into a temporary file beside the
/// target, flushed, then moved to the target name only if that name is still free.
/// Nothing ever overwrites an existing file this way, so a clip can never replace
/// another clip. Dropping it without [`NewFile::commit`] deletes the temporary file.
pub struct NewFile {
    target: PathBuf,
    temp: PathBuf,
    writer: Option<BufWriter<File>>,
}

impl NewFile {
    /// Starts writing what will become `target`. The parent directory must exist.
    pub fn create(target: &Path) -> io::Result<Self> {
        let temp = temp_path(target)?;
        let file = File::create_new(&temp)?;
        Ok(Self {
            target: target.to_path_buf(),
            temp,
            writer: Some(BufWriter::with_capacity(1 << 20, file)),
        })
    }

    /// The name the file will get.
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Flushes to disk and gives the file its name. Fails with
    /// [`io::ErrorKind::AlreadyExists`] if something took the name meanwhile; the
    /// temporary file is removed on any failure.
    pub fn commit(mut self) -> io::Result<()> {
        let result = self.finish();
        if result.is_err() {
            let _ = fs::remove_file(&self.temp);
        }
        result
    }

    fn finish(&mut self) -> io::Result<()> {
        let writer = self
            .writer
            .take()
            .ok_or_else(|| io::Error::other("already committed"))?;
        let file = writer.into_inner().map_err(|error| error.into_error())?;
        file.sync_all()?;
        drop(file);
        move_no_clobber(&self.temp, &self.target)
    }
}

impl Write for NewFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.writer.as_mut() {
            Some(writer) => writer.write(buf),
            None => Err(io::Error::other("already committed")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.writer.as_mut() {
            Some(writer) => writer.flush(),
            None => Ok(()),
        }
    }
}

impl Drop for NewFile {
    fn drop(&mut self) {
        if self.writer.take().is_some() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

/// Renames `from` to `to` unless `to` exists. A hard link is atomic and refuses an
/// existing name on NTFS and Unix file systems; where links are unsupported (FAT32,
/// exFAT) it falls back to a check then a rename, which is safe because only the
/// service writes clip names.
fn move_no_clobber(from: &Path, to: &Path) -> io::Result<()> {
    match fs::hard_link(from, to) {
        Ok(()) => {
            // The file has its name: it is written. A temporary name that cannot
            // go yet (a scanner holding it) is swept when the service next starts.
            if let Err(error) = fs::remove_file(from) {
                tracing::warn!(%error, temp = %from.display(), "a temporary name stays");
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(error),
        Err(_) => {
            if fs::symlink_metadata(to).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists", to.display()),
                ));
            }
            rename(from, to)
        }
    }
}

/// The pictures a slideshow's folder holds, in the order they show, as paths. One on
/// a share that is off may wait out the network.
pub fn slides_in(folder: &str) -> io::Result<Vec<String>> {
    let names = fs::read_dir(folder)?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let slides = crate::scene::slides_of(names).into_iter();
    Ok(slides
        .map(|name| Path::new(folder).join(name).to_string_lossy().into_owned())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{
        NewFile, atomic_write, left_by_another, move_no_clobber, slides_in, takes_clips, temp_path,
    };
    use std::fs;
    use std::io::{ErrorKind, Write};

    /// A backup reads the file, and lets nobody replace it, as it is written.
    #[cfg(windows)]
    #[test]
    fn a_file_another_program_holds_for_a_moment_is_written() {
        use std::os::windows::fs::OpenOptionsExt;
        const READ: u32 = 1;
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("settings.toml");
        fs::write(&path, b"old").expect("written");
        let hold = || {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(READ)
                .open(&path)
        };
        let held = hold().expect("held");
        let reader = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(held);
        });
        atomic_write(&path, b"new").expect("written once it is let go");
        reader.join().expect("joined");
        assert_eq!(fs::read(&path).expect("read"), b"new");
        // Held for good, it says so, and the old one stands.
        let held = hold().expect("held");
        atomic_write(&path, b"newer").expect_err("refused");
        drop(held);
        assert_eq!(fs::read(&path).expect("read"), b"new");
        assert_eq!(fs::read_dir(dir.path()).expect("read").count(), 1);
    }

    #[test]
    fn a_folder_is_tried_and_left_as_it_was() {
        let dir = tempfile::tempdir().expect("dir");
        takes_clips(dir.path()).expect("it takes them");
        assert_eq!(fs::read_dir(dir.path()).expect("read").count(), 0);
        takes_clips(&dir.path().join("away")).expect_err("not there");
        let file = dir.path().join("a file");
        fs::write(&file, b"x").expect("written");
        takes_clips(&file).expect_err("not a folder");
        assert_eq!(fs::read(&file).expect("read"), b"x");
    }

    #[test]
    fn a_temporary_file_is_known_by_its_maker() {
        let own = std::process::id();
        let temp = temp_path(std::path::Path::new("C:/Clips/Game/a.mp4")).expect("a name");
        let name = temp
            .file_name()
            .expect("named")
            .to_string_lossy()
            .into_owned();
        assert!(!left_by_another(&name, own), "{name}: this process's");
        assert!(
            left_by_another(&name, own.wrapping_add(1)),
            "{name}: another's"
        );
        assert!(left_by_another(
            ".a.b.mp4.12.3.tmp",
            own.wrapping_add(1).max(13)
        ));
        for not_temp in [
            "a.mp4",
            ".a.mp4",
            ".a.mp4.tmp",
            "..12.3.tmp",
            ".a.mp4.x.3.tmp",
            "a.mp4.12.3.tmp",
        ] {
            assert!(
                !left_by_another(not_temp, own.wrapping_add(1)),
                "{not_temp}"
            );
        }
    }

    #[test]
    fn writes_and_replaces_without_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        atomic_write(&path, b"first").unwrap();
        atomic_write(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let entries: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(entries.len(), 1, "temporary files must not be left behind");
    }

    /// Once the file has its name it is written, whatever becomes of the
    /// temporary name: here it is held open as a virus scanner holds a new file,
    /// reading and writing shared, deleting not.
    #[cfg(windows)]
    #[test]
    fn a_file_that_has_its_name_is_moved_though_its_temporary_name_stays() {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ_WRITE: u32 = 1 | 2;
        let dir = tempfile::tempdir().unwrap();
        let temp = dir.path().join(".clip.mp4.1.0.tmp");
        let target = dir.path().join("clip.mp4");
        fs::write(&temp, b"clip").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ_WRITE)
            .open(&temp)
            .unwrap();
        let moved = move_no_clobber(&temp, &target);
        drop(held);
        assert!(moved.is_ok(), "{moved:?}");
        assert_eq!(fs::read(&target).unwrap(), b"clip");
    }

    #[test]
    fn failure_leaves_the_original_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing-dir").join("file");
        assert!(atomic_write(&path, b"x").is_err());
        assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
    }

    #[test]
    fn new_file_commits_once_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("clip.mp4");
        let mut file = NewFile::create(&target).unwrap();
        file.write_all(b"clip one").unwrap();
        assert!(!target.exists(), "the name appears only on commit");
        file.commit().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"clip one");

        let mut second = NewFile::create(&target).unwrap();
        second.write_all(b"clip two").unwrap();
        assert_eq!(
            second.commit().unwrap_err().kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(
            fs::read(&target).unwrap(),
            b"clip one",
            "the original is untouched"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "no temp left");
    }

    #[test]
    fn dropped_new_file_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = NewFile::create(&dir.path().join("clip.mp4")).unwrap();
        file.write_all(b"partial").unwrap();
        drop(file);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_slideshow_shows_its_folder_s_pictures_by_name() {
        let dir = tempfile::tempdir().expect("a folder");
        for name in ["b.PNG", "a.jpg", "notes.txt"] {
            fs::write(dir.path().join(name), b"x").expect("written");
        }
        fs::create_dir(dir.path().join("c.png")).expect("a folder named like a picture");
        let folder = dir.path().to_string_lossy().into_owned();
        let shown: Vec<String> = slides_in(&folder)
            .expect("listed")
            .iter()
            .map(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .expect("named")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(shown, ["a.jpg", "b.PNG"]);
        assert!(slides_in(&dir.path().join("gone").to_string_lossy()).is_err());
    }
}
