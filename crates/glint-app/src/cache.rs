//! The window's first paint comes from here: the service's last state and
//! profiles, and whether first run is done. A cache: if it is missing or unreadable
//! the app starts fresh and asks the service, losing nothing.

use std::path::{Path, PathBuf};

use glint_core::fsx::atomic_write;
use glint_core::ipc::Status;
use glint_core::profiles::Profiles;
use serde::{Deserialize, Serialize};

/// Bumped when the layout changes; an older cache is ignored.
///
/// 2: the status gained the library's revision (protocol 5), and the tab shown is
/// kept.
const VERSION: u32 = 2;

/// What the app keeps between runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cache {
    /// The service's last status.
    pub status: Option<Status>,
    /// Its profiles.
    pub profiles: Option<Profiles>,
    /// First run was finished.
    pub first_run_done: bool,
    /// The tab last shown, shown first again.
    pub tab: crate::app::Tab,
}

/// Where the cache lives.
pub fn path() -> PathBuf {
    glint_core::paths::data_dir().join("app-cache.bin")
}

/// The cache, if there is a readable one.
pub fn read(path: &Path) -> Option<Cache> {
    let bytes = std::fs::read(path).ok()?;
    let (version, rest) = bytes.split_first_chunk::<4>()?;
    (u32::from_le_bytes(*version) == VERSION)
        .then(|| postcard::from_bytes(rest).ok())
        .flatten()
}

/// Writes the cache atomically.
pub fn write(path: &Path, cache: &Cache) -> std::io::Result<()> {
    let body = postcard::to_allocvec(cache).map_err(std::io::Error::other)?;
    let mut bytes = VERSION.to_le_bytes().to_vec();
    bytes.extend_from_slice(&body);
    atomic_write(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cache_round_trips_and_a_bad_one_is_ignored() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("cache.bin");
        assert_eq!(read(&file), None);
        let cache = Cache {
            status: Some(Status::default()),
            profiles: Some(Profiles::default()),
            first_run_done: true,
            tab: crate::app::Tab::Clips,
        };
        write(&file, &cache).expect("written");
        assert_eq!(read(&file), Some(cache));
        std::fs::write(&file, b"junk").expect("written");
        assert_eq!(read(&file), None);
    }
}
