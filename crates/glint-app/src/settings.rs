//! Edits to `config.toml` from the app (first run and System): one key at a time,
//! keeping everything else in the file as the user left it, written atomically. The
//! service picks the change up within a second.

use std::path::Path;

use glint_core::config::{
    Audio, Buffer, Capture, Config, Corner, Encode, Games, Hotkeys, Overlay, Save, Sound, Storage,
    System,
};
use glint_core::fsx::atomic_write;
use glint_core::schema::Schema;

/// A whole section of the config, as the System tab changed it.
#[derive(Clone, Debug, PartialEq)]
pub enum Section {
    /// `[hotkeys]`.
    Hotkeys(Hotkeys),
    /// `[save]`: the two save lengths.
    Save(Save),
    /// `[audio]`, with its tracks.
    Audio(Audio),
    /// `[games]`: the allow and ignore lists.
    Games(Games),
    /// `[buffer]`.
    Buffer(Buffer),
    /// `[storage]`.
    Storage(Storage),
    /// `[system]`.
    System(System),
    /// `[sound]`.
    Sound(Sound),
    /// `[studio]`.
    Studio(glint_core::config::Studio),
    /// `[window]`.
    Window(glint_core::config::Window),
    /// `[encode]`: codec, rate control, size and rate.
    Encode(Encode),
    /// `[capture]`: window or monitor, and the cursor.
    Capture(Capture),
    /// `[library]`: the Clips tab's arrangement.
    Library(glint_core::config::Library),
}

impl Section {
    /// Its table's name in the file.
    pub fn table(&self) -> &'static str {
        match self {
            Section::Hotkeys(_) => "hotkeys",
            Section::Save(_) => "save",
            Section::Audio(_) => "audio",
            Section::Games(_) => "games",
            Section::Buffer(_) => "buffer",
            Section::Storage(_) => "storage",
            Section::System(_) => "system",
            Section::Sound(_) => "sound",
            Section::Studio(_) => "studio",
            Section::Window(_) => "window",
            Section::Encode(_) => "encode",
            Section::Capture(_) => "capture",
            Section::Library(_) => "library",
        }
    }

    fn text(&self) -> Result<String, toml::ser::Error> {
        match self {
            Section::Hotkeys(v) => toml::to_string(v),
            Section::Save(v) => toml::to_string(v),
            Section::Audio(v) => toml::to_string(v),
            Section::Games(v) => toml::to_string(v),
            Section::Buffer(v) => toml::to_string(v),
            Section::Storage(v) => toml::to_string(v),
            Section::System(v) => toml::to_string(v),
            Section::Sound(v) => toml::to_string(v),
            Section::Studio(v) => toml::to_string(v),
            Section::Window(v) => toml::to_string(v),
            Section::Encode(v) => toml::to_string(v),
            Section::Capture(v) => toml::to_string(v),
            Section::Library(v) => toml::to_string(v),
        }
    }
}

/// Writes every key of `section` (its sub-tables whole), keeping the rest of the
/// file as the user left it, in one atomic write.
pub fn set_section(path: &Path, section: &Section) -> Result<(), String> {
    let text = section.text().map_err(|e| e.to_string())?;
    let mut parsed: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    tidy_all(parsed.as_item_mut());
    let values = parsed
        .as_table()
        .iter()
        .map(|(key, item)| (key, item.clone()))
        .collect();
    set_values(path, section.table(), values)
}

/// Every float in `item` as [`tidy`] writes it: a gain of 1.2 stays `1.2`, not the
/// f32's `1.2000000476837158`.
fn tidy_all(item: &mut toml_edit::Item) {
    match item {
        toml_edit::Item::Value(value) => tidy_value(value),
        toml_edit::Item::Table(table) => table.iter_mut().for_each(|(_, i)| tidy_all(i)),
        toml_edit::Item::ArrayOfTables(tables) => {
            for table in tables.iter_mut() {
                table.iter_mut().for_each(|(_, i)| tidy_all(i));
            }
        }
        toml_edit::Item::None => {}
    }
}

fn tidy_value(value: &mut toml_edit::Value) {
    match value {
        toml_edit::Value::Float(f) => {
            let v = *f.value();
            let text = format!("{v:.2}");
            *value = toml_edit::Value::from(text.parse::<f64>().unwrap_or(v));
        }
        toml_edit::Value::Array(array) => array.iter_mut().for_each(tidy_value),
        toml_edit::Value::InlineTable(table) => {
            table.iter_mut().for_each(|(_, v)| tidy_value(v));
        }
        _ => {}
    }
}

/// Sets `table.key` to the string `value` in the config at `path`. A missing file
/// becomes one with just that key (and the version), and the rest default.
pub fn set(path: &Path, table: &str, key: &str, value: &str) -> Result<(), String> {
    set_values(path, table, vec![(key, toml_edit::value(value))])
}

/// A number as the file shows it: two decimals at most, so 0.3 is written `0.3`.
fn tidy(v: f32) -> toml_edit::Item {
    let text = format!("{v:.2}");
    toml_edit::value(text.parse::<f64>().unwrap_or(f64::from(v)))
}

/// Writes every key of `[overlay]` from `overlay`, keeping the rest
/// of the file as it is.
pub fn set_overlay(path: &Path, overlay: &Overlay) -> Result<(), String> {
    let corner = match overlay.corner {
        Corner::TopLeft => "top_left",
        Corner::TopRight => "top_right",
        Corner::BottomLeft => "bottom_left",
        Corner::BottomRight => "bottom_right",
    };
    let hidden: toml_edit::Array = overlay.hidden.iter().map(String::as_str).collect();
    set_values(
        path,
        "overlay",
        vec![
            ("enabled", toml_edit::value(overlay.enabled)),
            ("corner", toml_edit::value(corner)),
            ("size", tidy(overlay.size)),
            ("seconds", tidy(overlay.seconds)),
            ("opacity", tidy(overlay.opacity)),
            ("hidden", toml_edit::value(hidden)),
            ("hud", toml_edit::value(overlay.hud)),
            ("orbit", toml_edit::value(overlay.orbit)),
            ("convergence", toml_edit::value(overlay.convergence)),
            ("interact", toml_edit::value(overlay.interact.as_str())),
        ],
    )
}

/// Puts `value` in `slot`, keeping the spacing and comment round the value it
/// replaces, so a note written after it stays.
fn put(slot: &mut toml_edit::Item, value: toml_edit::Item) {
    let decor = slot.as_value().map(|v| v.decor().clone());
    *slot = value;
    if let (Some(decor), Some(v)) = (decor, slot.as_value_mut()) {
        *v.decor_mut() = decor;
    }
}

/// Sets each `table.key` to its item in one atomic write.
fn set_values(
    path: &Path,
    table: &str,
    values: Vec<(&str, toml_edit::Item)>,
) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.to_string()),
    };
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    if doc.get("version").is_none() {
        doc["version"] = toml_edit::value(i64::from(Config::VERSION));
    }
    if !doc.contains_table(table) {
        doc[table] = toml_edit::table();
    }
    for (key, value) in values {
        put(&mut doc[table][key], value);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    atomic_write(path, doc.to_string().as_bytes()).map_err(|e| e.to_string())
}

/// Sets the preset `name`'s size cap in `presets.toml` to `size_mb`, one of the caps
/// it offers. Only that preset's `size_mb` is written, in place: the
/// file's comments, its version and every other value stay as they are. A
/// missing file becomes the seed first. A file that cannot be used, or that lists no
/// such preset, is left alone.
pub fn set_cap(path: &Path, name: &str, size_mb: f64) -> Result<(), String> {
    use glint_core::presets::Presets;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            glint_core::schema::to_text(&Presets::default()).map_err(|e| e.to_string())?
        }
        Err(error) => return Err(error.to_string()),
    };
    let mut presets = glint_core::schema::load::<Presets>(&text)
        .map_err(|e| e.to_string())?
        .value;
    if let Some(problem) = presets.problem() {
        return Err(format!("presets.toml not used: {problem}"));
    }
    presets.set_cap(name, size_mb)?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let table = doc
        .get_mut("preset")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .and_then(|tables| {
            tables
                .iter_mut()
                .find(|t| t.get("name").and_then(toml_edit::Item::as_str) == Some(name))
        })
        .ok_or_else(|| format!("presets.toml lists no preset named {name}"))?;
    put(&mut table["size_mb"], toml_edit::value(size_mb));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    atomic_write(path, doc.to_string().as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::schema::load;

    #[test]
    fn a_cap_is_kept_in_place_and_the_rest_of_the_presets_stay() {
        use glint_core::presets::Presets;
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("presets.toml");
        // A v2 file with a comment in it: migrated to read, edited in place.
        let v2 = include_str!("../../../fixtures/schemas/presets/v2.toml");
        let text = format!(
            "# my presets
{v2}"
        );
        std::fs::write(&path, &text).expect("write");
        set_cap(&path, "Discord", 50.0).expect("kept");
        let after = std::fs::read_to_string(&path).expect("read");
        assert!(
            after.starts_with(
                "# my presets
version = 2
"
            ),
            "{after}"
        );
        assert_eq!(after.matches("size_mb = 50.0").count(), 1);
        let loaded = load::<Presets>(&after).expect("loads").value;
        // A note after the value stays.
        std::fs::write(
            &path,
            after.replacen("size_mb = 50.0", "size_mb = 50.0 # nitro", 1),
        )
        .expect("write");
        set_cap(&path, "Discord", 500.0).expect("kept");
        let noted = std::fs::read_to_string(&path).expect("read");
        assert!(noted.contains("size_mb = 500.0 # nitro"), "{noted}");
        set_cap(&path, "Discord", 50.0).expect("kept");
        let after = std::fs::read_to_string(&path).expect("read");
        assert!(after.contains("size_mb = 50.0 # nitro"), "{after}");
        assert_eq!(loaded.presets[0].size_mb, 50.0);
        assert_eq!(loaded.presets[2].size_mb, 512.0, "X's stays");
        // A cap not offered, or a place not listed, changes nothing.
        assert!(set_cap(&path, "Discord", 25.0).is_err());
        assert!(set_cap(&path, "Nowhere", 10.0).is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("read"), after);
        // A file that cannot be used is left alone.
        std::fs::write(
            &path,
            "version = 3
[ladder]
attempts = 0
",
        )
        .expect("write");
        assert!(set_cap(&path, "Discord", 50.0).is_err());
        assert!(
            std::fs::read_to_string(&path)
                .expect("read")
                .contains("attempts = 0")
        );
        // A missing file becomes the seed with the cap.
        let fresh = dir.path().join("fresh.toml");
        set_cap(&fresh, "Discord", 500.0).expect("seeded");
        let loaded = load::<Presets>(&std::fs::read_to_string(&fresh).expect("read"))
            .expect("loads")
            .value;
        assert_eq!(loaded.presets[0].size_mb, 500.0);
    }

    #[test]
    fn a_key_changes_and_the_rest_of_the_file_stays() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "version = 3\n\n# my comment\n[hotkeys]\nsave = \"Alt+F10\" # mine\nmarker = \"Alt+F9\"\n",
        )
        .expect("written");
        set(&path, "hotkeys", "save", "Ctrl+Shift+S").expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# my comment"));
        let config = load::<Config>(&text).expect("loads").value;
        assert_eq!(config.hotkeys.save, "Ctrl+Shift+S");
        assert_eq!(config.hotkeys.marker, "Alt+F9");
        assert!(text.contains("save = \"Ctrl+Shift+S\" # mine"), "{text}");
    }

    #[test]
    fn the_overlay_is_written_whole_and_tidy_and_the_rest_stays() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "version = 5\n\n# mine\n[hotkeys]\nsave = \"Alt+F10\"\n",
        )
        .expect("written");
        let overlay = Overlay {
            corner: Corner::TopLeft,
            size: 1.35,
            seconds: 4.5,
            opacity: 0.3,
            hidden: vec!["dropped".into(), "mic".into()],
            hud: true,
            interact: "Ctrl+Shift".into(),
            ..Overlay::default()
        };
        set_overlay(&path, &overlay).expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# mine"));
        assert!(text.contains("opacity = 0.3\n"), "{text}");
        let config = load::<Config>(&text).expect("loads").value;
        assert_eq!(config.overlay, overlay);
        assert_eq!(config.hotkeys.save, "Alt+F10");
    }

    #[test]
    fn a_section_is_written_whole_tidy_and_the_rest_of_the_file_stays() {
        use glint_core::config::{AppTrack, Audio};
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "version = 7

# mine
[hotkeys]
save = \"Alt+F10\"

             [audio]
bitrate_kbps = 128
[audio.game]
gain = 2.0

             [[audio.apps]]
exe = \"Old.exe\"
",
        )
        .expect("written");
        let mut audio = Audio::default();
        audio.game.gain = 1.2;
        audio.mic.enabled = false;
        audio.apps.push(AppTrack {
            exe: "Discord.exe".into(),
            gain: 0.7,
            ..AppTrack::default()
        });
        set_section(&path, &Section::Audio(audio.clone())).expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# mine"), "{text}");
        assert!(
            text.contains(
                "gain = 1.2
"
            ),
            "{text}"
        );
        assert!(!text.contains("Old.exe"), "{text}");
        let config = load::<Config>(&text).expect("loads").value;
        assert_eq!(config.audio, audio);
        assert_eq!(config.hotkeys.save, "Alt+F10");

        // A section the file lacks is added; an emptied list is written empty.
        let mut games = Games::default();
        games.allow.push("Game.exe".into());
        set_section(&path, &Section::Games(games)).expect("set");
        set_section(&path, &Section::Games(Games::default())).expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        let config = load::<Config>(&text).expect("loads").value;
        assert!(config.games.allow.is_empty(), "{text}");
        assert_eq!(config.audio, audio);
    }

    #[test]
    fn the_window_section_round_trips_and_the_rest_stays() {
        use glint_core::config::{Arrangement, Panel, Window};
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "version = 9

# mine
[hotkeys]
save = \"Alt+F10\"
",
        )
        .expect("written");
        let window = Window {
            arrangement: Arrangement::Docks,
            hidden: vec![Panel::Sources],
            ..Window::default()
        };
        set_section(&path, &Section::Window(window.clone())).expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# mine"), "{text}");
        assert!(text.contains("arrangement = \"docks\""), "{text}");
        let config = load::<Config>(&text).expect("loads").value;
        assert_eq!(config.window, window);
        assert_eq!(config.hotkeys.save, "Alt+F10");
    }

    #[test]
    fn the_encode_and_capture_sections_round_trip() {
        use glint_core::config::{Capture, CaptureMode, Encode};
        use glint_core::media::{Codec, RateControl};
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "version = 10

# mine
[encode]
qp = 30
",
        )
        .expect("written");
        let encode = Encode {
            codec: Codec::Av1,
            rate_control: RateControl::Vbr,
            bitrate_kbps: 25_000,
            fps: 144,
            height: 1440,
            ..Encode::default()
        };
        let capture = Capture {
            mode: CaptureMode::Monitor,
            cursor: false,
            desktop: true,
        };
        set_section(&path, &Section::Encode(encode.clone())).expect("set");
        set_section(&path, &Section::Capture(capture.clone())).expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# mine"), "{text}");
        let config = load::<Config>(&text).expect("loads").value;
        assert_eq!(config.encode, encode);
        assert_eq!(config.capture, capture);
    }

    #[test]
    fn a_missing_file_gets_the_key_and_the_version() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        set(&path, "clips", "folder", "D:\\Clips").expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        let loaded = load::<Config>(&text).expect("loads");
        assert_eq!(loaded.from_version, Config::VERSION);
        assert_eq!(loaded.value.clips.folder, "D:\\Clips");
    }
}
