//! The window's first paint comes from here: the service's last state and
//! profiles, and how far the welcome has come. A cache: if it is missing or unreadable
//! the app starts fresh and asks the service, losing nothing.

use std::path::{Path, PathBuf};

use glint_core::fsx::atomic_write;
use glint_core::ipc::Status;
use glint_core::profiles::Profiles;
use serde::{Deserialize, Serialize};

use crate::app::FirstRun;

/// Bumped when the layout changes; an older cache is ignored. The status and
/// profiles are the service's, laid out as the protocol says, so the protocol is
/// stamped beside it.
///
/// 2: the status gained the library's revision (protocol 5), and the tab shown is
/// kept.
/// 3: the protocol is stamped.
/// 4: where the window was left.
/// 5: up to when clips were reviewed.
const VERSION: u32 = 5;

/// How far the welcome has come. It takes the one byte that said before whether it was
/// done, no (0) or yes (1), and those mean what they did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Welcome {
    /// At the save keys.
    #[default]
    Keys,
    /// Finished.
    Done,
    /// At the clips folder.
    Folder,
    /// At starting with Windows.
    Startup,
    /// At what Glint does, before them.
    Hello,
    /// At the questions, or what is recommended from them: the answers are not kept.
    Ask,
    /// At the guide, after them.
    Guide,
}

impl Welcome {
    /// It stands at `step`, or is over.
    pub fn at(step: Option<FirstRun>) -> Self {
        match step {
            Some(FirstRun::Hotkey) => Self::Keys,
            Some(FirstRun::Folder) => Self::Folder,
            Some(FirstRun::Startup) => Self::Startup,
            Some(FirstRun::Hello) => Self::Hello,
            Some(FirstRun::Ask | FirstRun::Advice) => Self::Ask,
            Some(FirstRun::Guide) => Self::Guide,
            None => Self::Done,
        }
    }

    /// The step the app opens on, if any, `kept` being what the cache says. Without a
    /// cache (there is none, or an older Glint's) a config file says that the welcome
    /// was finished, or Glint set up by hand.
    pub fn step(kept: Option<Self>, configured: bool) -> Option<FirstRun> {
        match kept {
            Some(Self::Keys) => Some(FirstRun::Hotkey),
            Some(Self::Folder) => Some(FirstRun::Folder),
            Some(Self::Startup) => Some(FirstRun::Startup),
            Some(Self::Hello) => Some(FirstRun::Hello),
            Some(Self::Ask) => Some(FirstRun::Ask),
            Some(Self::Guide) => Some(FirstRun::Guide),
            Some(Self::Done) => None,
            None => (!configured).then_some(FirstRun::Hello),
        }
    }
}

/// What the app keeps between runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cache {
    /// The service's last status.
    pub status: Option<Status>,
    /// Its profiles.
    pub profiles: Option<Profiles>,
    /// The welcome, gone on with where it was left until it is finished.
    pub welcome: Welcome,
    /// The tab last shown, shown first again.
    pub tab: crate::app::Tab,
    /// Where the window was left, to open there again.
    pub left: Option<crate::place::Left>,
    /// Clips saved after this were not under review yet, ms since 1970 UTC.
    pub reviewed_ms: Option<i64>,
}

/// Where the cache lives.
pub fn path() -> PathBuf {
    glint_core::paths::data_dir().join("app-cache.bin")
}

/// The cache, if there is a readable one.
pub fn read(path: &Path) -> Option<Cache> {
    let bytes = std::fs::read(path).ok()?;
    let (stamp, rest) = bytes.split_first_chunk::<8>()?;
    (*stamp == stamp_now())
        .then(|| postcard::from_bytes(rest).ok())
        .flatten()
}

/// Writes the cache atomically.
pub fn write(path: &Path, cache: &Cache) -> std::io::Result<()> {
    let body = postcard::to_allocvec(cache).map_err(std::io::Error::other)?;
    let mut bytes = stamp_now().to_vec();
    bytes.extend_from_slice(&body);
    atomic_write(path, &bytes)
}

/// This layout's version and the protocol, in that order.
fn stamp_now() -> [u8; 8] {
    let mut stamp = [0; 8];
    stamp[..4].copy_from_slice(&VERSION.to_le_bytes());
    stamp[4..].copy_from_slice(&glint_core::ipc::PROTOCOL.to_le_bytes());
    stamp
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
            welcome: Welcome::Done,
            tab: crate::app::Tab::Clips,
            left: Some(crate::place::Left {
                at: [-1800.0, 60.0],
                size: [1200.0, 700.0],
                maximized: true,
            }),
            reviewed_ms: Some(1_790_000_000_000),
        };
        write(&file, &cache).expect("written");
        assert_eq!(read(&file), Some(cache));
        std::fs::write(&file, b"junk").expect("written");
        assert_eq!(read(&file), None);
    }

    /// Closed halfway, the welcome comes back where it was left, though the service has
    /// written the config meanwhile; finished, or with no cache to say and a config
    /// there, it never does.
    #[test]
    fn a_welcome_closed_halfway_comes_back_until_it_is_finished() {
        use FirstRun::{Advice, Ask, Folder, Guide, Hello, Hotkey, Startup};
        let steps = [Hello, Ask, Hotkey, Folder, Startup, Guide].map(Some);
        for step in steps.into_iter().chain([None]) {
            for configured in [false, true] {
                let kept = Some(Welcome::at(step));
                assert_eq!(Welcome::step(kept, configured), step, "{configured}");
            }
        }
        let asked = Welcome::step(Some(Welcome::at(Some(Advice))), true);
        assert_eq!(asked, Some(Ask), "the answers are asked for again");
        assert_eq!(Welcome::step(None, false), Some(Hello), "a first start");
        assert_eq!(Welcome::step(None, true), None, "an update");
    }

    /// A cache that only said whether the welcome was done is still read, and says it.
    #[test]
    fn a_cache_with_a_yes_or_no_for_the_welcome_is_read() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("cache.bin");
        for (done, welcome) in [(false, Welcome::Keys), (true, Welcome::Done)] {
            let before = (
                None::<Status>,
                Some(Profiles::default()),
                done,
                crate::app::Tab::Clips,
                None::<crate::place::Left>,
                None::<i64>,
            );
            let mut bytes = stamp_now().to_vec();
            bytes.extend(postcard::to_allocvec(&before).expect("encoded"));
            std::fs::write(&file, &bytes).expect("written");
            let cache = read(&file).expect("read");
            assert_eq!(cache.welcome, welcome);
            assert_eq!(cache.tab, crate::app::Tab::Clips);
        }
    }

    /// A cache from an older Glint, whose status and profiles may be laid out
    /// otherwise, is ignored, not read as something else.
    #[test]
    fn a_cache_from_another_protocol_is_ignored() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("cache.bin");
        let cache = Cache {
            welcome: Welcome::Done,
            ..Cache::default()
        };
        // Each Glint up to protocol 36 wrote its cache stamped 2, whatever its
        // protocol.
        let body = postcard::to_allocvec(&cache).expect("encoded");
        let bytes: Vec<u8> = 2u32.to_le_bytes().iter().chain(&body).copied().collect();
        std::fs::write(&file, &bytes).expect("written");
        assert_eq!(read(&file), None);
        // And one stamped with this layout under another protocol.
        let mut other = stamp_now();
        other[4] ^= 1;
        let bytes: Vec<u8> = other.iter().chain(&body).copied().collect();
        std::fs::write(&file, &bytes).expect("written");
        assert_eq!(read(&file), None);
    }
}
