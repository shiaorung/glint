//! Where Glint keeps its own files.

use std::path::PathBuf;

/// Glint's per-user data folder: `%LOCALAPPDATA%\Glint` on Windows.
///
/// Elsewhere (tests and tools on other systems) it falls back to
/// `$XDG_DATA_HOME/glint`, then `$HOME/.local/share/glint`, then `./glint`.
pub fn data_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("Glint");
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("glint");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".local/share/glint");
    }
    PathBuf::from("glint")
}

/// An error where Windows is one of its N editions, which come without its media
/// libraries: asked before the first call into one, which would end the program.
pub fn media_foundation() -> Result<(), String> {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let system = PathBuf::from(windows).join("System32");
    let missing = ["mf.dll", "mfplat.dll", "mfreadwrite.dll"]
        .into_iter()
        .find(|dll| !system.join(dll).exists());
    missing.map_or(Ok(()), |dll| Err(format!("Windows has no {dll}")))
}

/// Rotated log files: `<data_dir>\logs`.
pub fn log_dir() -> PathBuf {
    data_dir().join("logs")
}

/// The settings file: `<data_dir>\config.toml`.
pub fn config_file() -> PathBuf {
    data_dir().join("config.toml")
}

/// The library index cache: `<data_dir>\library.json`. Rebuilt from the
/// sidecars whenever it is missing or stale.
pub fn library_file() -> PathBuf {
    data_dir().join("library.json")
}

/// Per-game profiles: `<data_dir>\profiles.toml`.
pub fn profiles_file() -> PathBuf {
    data_dir().join("profiles.toml")
}

/// Share presets: `<data_dir>\presets.toml`. The service writes the seed
/// when it is missing, so there is a file to edit; the app reads it.
pub fn presets_file() -> PathBuf {
    data_dir().join("presets.toml")
}

/// What the update check remembers: `<data_dir>\update.json`.
pub fn update_file() -> PathBuf {
    data_dir().join("update.json")
}

/// Where a newer Glint's setup is put to be run: `<data_dir>\update`.
pub fn update_dir() -> PathBuf {
    data_dir().join("update")
}

/// Reference frames, one PNG per game: `<data_dir>\reference`.
pub fn reference_dir() -> PathBuf {
    data_dir().join("reference")
}

/// A game's reference frame in `dir`: its exe's file name, lowercased, plus `.png`.
/// Anything that is not a plain file name gives `None`.
pub fn reference_file(dir: &std::path::Path, exe: &str) -> Option<PathBuf> {
    let plain = !exe.is_empty()
        && !exe.starts_with('.')
        && !exe.contains(['/', '\\', ':'])
        && !exe.chars().any(char::is_control);
    plain.then(|| dir.join(format!("{}.png", exe.to_lowercase())))
}

#[cfg(test)]
mod tests {
    use super::reference_file;
    use std::path::Path;

    #[test]
    fn reference_files_are_named_by_exe_and_stay_in_their_folder() {
        let dir = Path::new("ref");
        assert_eq!(
            reference_file(dir, "Game.EXE"),
            Some(dir.join("game.exe.png"))
        );
        assert_eq!(reference_file(dir, "..\\evil.exe"), None);
        assert_eq!(reference_file(dir, "a/b.exe"), None);
        assert_eq!(reference_file(dir, ""), None);
    }
}
