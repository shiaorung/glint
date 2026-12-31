//! Where a clip goes:
//! `<root>\Clips\<Game>\YYYY-MM-DD_HH-MM-SS.mp4` with `<stem>.glint.json` beside it,
//! and when written, `<stem>.webcam.mp4`, `<stem>.peaks`, `<stem>.thumb.png` and
//! `<stem>.edit.json`.

use std::path::{Path, PathBuf};

use crate::calendar::CivilTime;

/// Longest game folder name, in characters. Keeps full paths far from `MAX_PATH`.
pub const MAX_FOLDER_CHARS: usize = 64;

/// File names for one clip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipPaths {
    /// The video.
    pub video: PathBuf,
    /// Its sidecar metadata.
    pub sidecar: PathBuf,
    /// The raw camera recording.
    pub webcam: PathBuf,
    /// Waveform peaks for every audio track.
    pub peaks: PathBuf,
    /// The thumbnail.
    pub thumbnail: PathBuf,
    /// Its edit list.
    pub edits: PathBuf,
}

impl ClipPaths {
    /// The names belonging to the clip whose video is `video`.
    pub fn for_video(video: &Path) -> Self {
        let folder = video.parent().unwrap_or(Path::new(""));
        let stem = video
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::beside(video.to_path_buf(), folder, &stem)
    }

    /// `video`'s names, for the clip named `stem` in `folder`.
    fn beside(video: PathBuf, folder: &Path, stem: &str) -> Self {
        Self {
            video,
            sidecar: folder.join(format!("{stem}.glint.json")),
            webcam: folder.join(format!("{stem}.webcam.mp4")),
            peaks: folder.join(format!("{stem}.peaks")),
            thumbnail: folder.join(format!("{stem}.thumb.png")),
            edits: folder.join(crate::edits::file_name(stem)),
        }
    }

    /// Every name the clip may use, the video first, in the order of
    /// [`crate::library::companions`]. A clip or an export takes a stem only when
    /// all are free, so it never adopts a file an earlier clip of that name left
    /// behind.
    pub fn all(&self) -> [&Path; 6] {
        [
            &self.video,
            &self.sidecar,
            &self.webcam,
            &self.peaks,
            &self.thumbnail,
            &self.edits,
        ]
    }
}

/// The default clip root under the user's Videos folder.
pub fn default_root(videos: &Path) -> PathBuf {
    videos.join("Glint")
}

/// The folder for clips of `game` under `root`.
pub fn game_folder(root: &Path, game: &str) -> PathBuf {
    root.join("Clips").join(folder_name(game))
}

/// Paths for a clip taken at `time` in `folder`. `attempt` 0 is the plain name;
/// later attempts add `_2`, `_3`, ... for clips saved within the same second.
pub fn clip_paths(folder: &Path, time: &CivilTime, attempt: u32) -> ClipPaths {
    let stem = stem(time, attempt);
    ClipPaths::beside(folder.join(format!("{stem}.mp4")), folder, &stem)
}

/// Where a game's pictures go: `Screenshots\<game>` under the root.
pub fn screenshot_folder(root: &Path, game: &str) -> PathBuf {
    root.join("Screenshots").join(folder_name(game))
}

/// The picture taken at `time`, named as a clip is.
pub fn screenshot_path(folder: &Path, time: &CivilTime, attempt: u32) -> PathBuf {
    folder.join(format!("{}.png", stem(time, attempt)))
}

fn stem(time: &CivilTime, attempt: u32) -> String {
    let mut stem = time.file_stem();
    if attempt > 0 {
        stem.push_str(&format!("_{}", attempt + 1));
    }
    stem
}

/// A game name made safe as one folder name on Windows: no reserved characters or
/// device names, no trailing dots or spaces, at most [`MAX_FOLDER_CHARS`]. Never
/// empty: a name with nothing usable becomes `_`.
pub fn folder_name(game: &str) -> String {
    let mut out = String::new();
    let mut last_space = true;
    for c in game.chars() {
        let bad =
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*');
        let c = if bad || c.is_whitespace() { ' ' } else { c };
        if c == ' ' {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    let mut out: String = out.chars().take(MAX_FOLDER_CHARS).collect();
    while out.ends_with([' ', '.']) {
        out.pop();
    }
    let device = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((device.starts_with("COM") || device.starts_with("LPT"))
            && device.len() == 4
            && device.as_bytes()[3].is_ascii_digit());
    if reserved {
        out.push('_');
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{ClipPaths, clip_paths, folder_name, game_folder};
    use crate::calendar::CivilTime;
    use std::path::Path;

    #[test]
    fn folder_names_are_safe_and_stable() {
        assert_eq!(folder_name("Aniimo"), "Aniimo");
        assert_eq!(
            folder_name("Call of Duty®: Modern Warfare"),
            "Call of Duty® Modern Warfare"
        );
        assert_eq!(folder_name("  a/b\\c  "), "a b c");
        assert_eq!(folder_name("Game..."), "Game");
        assert_eq!(folder_name("con"), "con_");
        assert_eq!(folder_name("COM1.exe"), "COM1.exe_");
        assert_eq!(folder_name("Compass"), "Compass");
        assert_eq!(folder_name("???"), "_");
        assert_eq!(folder_name(&"x".repeat(200)).chars().count(), 64);
    }

    #[test]
    fn a_video_names_the_rest_of_its_clip() {
        let folder = Path::new("C:/Glint/Clips/Roblox");
        let time = CivilTime {
            year: 2026,
            month: 3,
            day: 4,
            hour: 5,
            minute: 6,
            second: 7,
        };
        let paths = clip_paths(folder, &time, 1);
        assert_eq!(ClipPaths::for_video(&paths.video), paths);
    }

    /// the names a clip takes are the files the library counts as its
    /// own and sends to the Recycle Bin together, the edit list among them.
    #[test]
    fn a_clip_s_names_are_its_companions() {
        let root = Path::new("C:/Glint");
        let id = "Clips/VALORANT/2026-12-07_23-48-53.mp4";
        let video = crate::library::path_of(root, id).expect("a clip id");
        let names: Vec<_> = crate::library::companions(id)
            .iter()
            .map(|c| crate::library::path_of(root, c).expect("a companion"))
            .collect();
        let paths = ClipPaths::for_video(&video);
        assert_eq!(paths.all().map(Path::to_path_buf).to_vec(), names);
        assert!(paths.edits.ends_with("2026-12-07_23-48-53.edit.json"));
    }

    #[test]
    fn clip_paths_follow_the_spec_layout() {
        let folder = game_folder(Path::new("V"), "Aniimo");
        let t = CivilTime::from_unix(1_795_183_402, 0);
        let first = clip_paths(&folder, &t, 0);
        assert_eq!(
            first.video,
            Path::new("V/Clips/Aniimo/2026-11-20_14-03-22.mp4")
        );
        assert_eq!(
            first.sidecar,
            Path::new("V/Clips/Aniimo/2026-11-20_14-03-22.glint.json")
        );
        assert!(
            clip_paths(&folder, &t, 1)
                .video
                .ends_with("2026-11-20_14-03-22_2.mp4")
        );
    }
}
