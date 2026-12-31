//! Edits to `config.toml` from the app (first run and System): one key at a time,
//! keeping everything else in the file as the user left it, written atomically. The
//! service picks the change up within a second.

use std::path::Path;

use glint_core::config::{
    Audio, Buffer, Capture, Config, Encode, Games, Hotkeys, Overlay, Save, Sound, Storage, System,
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
    /// `[look]`: the theme, dark or light, and the font.
    Look(glint_core::config::Look),
    /// `[encode]`: codec, rate control, size and rate.
    Encode(Encode),
    /// `[capture]`: window or monitor, and the cursor.
    Capture(Capture),
    /// `[webcam]`: whether the camera records, and which.
    Webcam(glint_core::config::Webcam),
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
            Section::Look(_) => "look",
            Section::Encode(_) => "encode",
            Section::Capture(_) => "capture",
            Section::Webcam(_) => "webcam",
            Section::Library(_) => "library",
        }
    }

    /// Puts the section in `config` back to what `had` has, unless it was changed again
    /// since it was this one: that change has its own answer. Whether anything shows
    /// otherwise now. What is so in the window by being chosen there, whether the next
    /// start knows it or not (Studio's sources open, the library's order, how loud a
    /// clip plays), stays.
    pub fn put_back(&self, config: &mut Config, had: &Config) -> bool {
        fn back<T: Clone + PartialEq>(this: &T, now: &mut T, had: &T) -> bool {
            let back = now == this && now != had;
            if back {
                now.clone_from(had);
            }
            back
        }
        match self {
            Section::Hotkeys(v) => back(v, &mut config.hotkeys, &had.hotkeys),
            Section::Save(v) => back(v, &mut config.save, &had.save),
            Section::Audio(v) => back(v, &mut config.audio, &had.audio),
            Section::Games(v) => back(v, &mut config.games, &had.games),
            Section::Buffer(v) => back(v, &mut config.buffer, &had.buffer),
            Section::Storage(v) => back(v, &mut config.storage, &had.storage),
            Section::System(v) => back(v, &mut config.system, &had.system),
            Section::Sound(v) => {
                let mut had = had.sound.clone();
                had.listen = v.listen;
                back(v, &mut config.sound, &had)
            }
            Section::Studio(v) => back(v, &mut config.studio, &had.studio),
            Section::Window(v) => {
                let mut had = had.window.clone();
                had.hidden.clone_from(&v.hidden);
                back(v, &mut config.window, &had)
            }
            Section::Look(v) => back(v, &mut config.look, &had.look),
            Section::Encode(v) => back(v, &mut config.encode, &had.encode),
            Section::Capture(v) => back(v, &mut config.capture, &had.capture),
            Section::Webcam(v) => back(v, &mut config.webcam, &had.webcam),
            Section::Library(_) => false,
        }
    }

    fn values(&self) -> Result<toml::Table, toml::ser::Error> {
        match self {
            Section::Hotkeys(v) => toml::Table::try_from(v),
            Section::Save(v) => toml::Table::try_from(v),
            Section::Audio(v) => toml::Table::try_from(v),
            Section::Games(v) => toml::Table::try_from(v),
            Section::Buffer(v) => toml::Table::try_from(v),
            Section::Storage(v) => toml::Table::try_from(v),
            Section::System(v) => toml::Table::try_from(v),
            Section::Sound(v) => toml::Table::try_from(v),
            Section::Studio(v) => toml::Table::try_from(v),
            Section::Window(v) => toml::Table::try_from(v),
            Section::Look(v) => toml::Table::try_from(v),
            Section::Encode(v) => toml::Table::try_from(v),
            Section::Capture(v) => toml::Table::try_from(v),
            Section::Webcam(v) => toml::Table::try_from(v),
            Section::Library(v) => toml::Table::try_from(v),
        }
    }
}

/// The settings as the app last had them. The file may have been edited by hand
/// since, and the app reads it only as it starts: a key it did not change stays as
/// the file has it.
#[derive(Clone, Debug, Default)]
pub struct Known(toml::Table);

impl Known {
    /// What the app starts with: `config`, as it read it.
    pub fn of(config: &Config) -> Self {
        Self(toml::Table::try_from(config).unwrap_or_default())
    }

    /// The settings, as a config: what the app shows once a change was not written.
    pub fn config(&self) -> Config {
        self.0.clone().try_into().unwrap_or_default()
    }

    /// Writes the keys of `section` that changed, and those the file lacks, keeping
    /// the rest of the file as the user left it, in one atomic write.
    pub fn set_section(&mut self, path: &Path, section: &Section) -> Result<(), String> {
        let values = section.values().map_err(|e| e.to_string())?;
        self.write(path, section.table(), values)
    }

    /// Writes `[overlay]` as [`Known::set_section`] does a section.
    pub fn set_overlay(&mut self, path: &Path, overlay: &Overlay) -> Result<(), String> {
        let values = toml::Table::try_from(overlay).map_err(|e| e.to_string())?;
        self.write(path, "overlay", values)
    }

    /// Sets `table.key` to the string `value`, as [`set`] does.
    pub fn set(&mut self, path: &Path, table: &str, key: &str, value: &str) -> Result<(), String> {
        set(path, table, key, value)?;
        let slot = self
            .0
            .entry(table)
            .or_insert_with(|| toml::Table::new().into());
        if let Some(known) = slot.as_table_mut() {
            known.insert(key.into(), value.into());
        }
        Ok(())
    }

    fn write(&mut self, path: &Path, table: &str, now: toml::Table) -> Result<(), String> {
        let last = self.0.get(table).and_then(toml::Value::as_table);
        change(path, table, |file, read| {
            let now = last.map_or_else(|| now.clone(), |last| relisted(read, last, &now));
            let text = toml::to_string(&now).map_err(|e| e.to_string())?;
            let mut items: toml_edit::DocumentMut = text
                .parse()
                .map_err(|e: toml_edit::TomlError| e.to_string())?;
            tidy_all(items.as_item_mut());
            merge(file, last, &now, items.as_table().clone());
            Ok(())
        })?;
        self.0.insert(table.into(), now.into());
        Ok(())
    }
}

/// `now`, with each list the app changed since `last` made of the one in `file`: what
/// was added to that by hand stays, and what was taken out of it stays out.
fn relisted(file: &toml::Table, last: &toml::Table, now: &toml::Table) -> toml::Table {
    use toml::Value::{Array, Table};
    let mut out = now.clone();
    for (key, now) in &mut out {
        match (file.get(key), last.get(key), now) {
            (Some(Table(file)), Some(Table(last)), Table(now)) => *now = relisted(file, last, now),
            (Some(Array(file)), Some(Array(last)), Array(now)) if last != now && file != last => {
                *now = list(file, last, now);
            }
            _ => {}
        }
    }
    out
}

/// The list `file` with what the app changed in it, from `last` to `now`.
fn list(file: &[toml::Value], last: &[toml::Value], now: &[toml::Value]) -> Vec<toml::Value> {
    fn find<'a>(list: &'a [toml::Value], entry: &toml::Value) -> Option<&'a toml::Value> {
        list.iter().find(|other| same_entry(other, entry))
    }
    let mut out = Vec::new();
    for entry in file {
        match (find(last, entry), find(now, entry)) {
            (Some(_), None) => {} // the app took it out
            (last, Some(now)) => out.push(changed_entry(entry, last, now)),
            (None, None) => out.push(entry.clone()),
        }
    }
    // The app's new ones. One only the file lacks was taken out by hand.
    let added =
        |entry: &&toml::Value| find(file, entry).is_none() && find(last, entry) != Some(entry);
    out.extend(now.iter().filter(added).cloned());
    out
}

/// Whether `a` and `b` are one entry of a list: apps go by their program.
fn same_entry(a: &toml::Value, b: &toml::Value) -> bool {
    let name = |v: &toml::Value| {
        let name = v.get("exe").unwrap_or(v).as_str();
        name.map(|name| name.trim().to_ascii_lowercase())
    };
    name(a).map_or_else(|| a == b, |a| Some(a) == name(b))
}

/// The entry `file` of a list with the settings the app changed, from `last` to `now`.
fn changed_entry(file: &toml::Value, last: Option<&toml::Value>, now: &toml::Value) -> toml::Value {
    let mut out = file.clone();
    if let (Some(out), Some(file), Some(now)) =
        (out.as_table_mut(), file.as_table(), now.as_table())
    {
        let none = toml::Table::new();
        let last = last.and_then(toml::Value::as_table).unwrap_or(&none);
        let changed = relisted(file, last, now);
        out.extend(
            changed
                .into_iter()
                .filter(|(key, value)| last.get(key) != Some(value)),
        );
    }
    out
}

/// Puts each value of `now` that differs from `last`, or that `file` lacks, in
/// `file`, taking it from `items`; a table's values one by one.
fn merge(
    file: &mut dyn toml_edit::TableLike,
    last: Option<&toml::Table>,
    now: &toml::Table,
    mut items: toml_edit::Table,
) {
    for (key, value) in now {
        let Some(item) = items.remove(key) else {
            continue;
        };
        let was = last.and_then(|table| table.get(key));
        let slot = file.entry(key).or_insert(toml_edit::Item::None);
        if slot.is_none() {
            *slot = item;
        } else if let Some(now) = value.as_table()
            && let Some(file) = slot.as_table_like_mut()
        {
            let last = was.and_then(toml::Value::as_table);
            merge(file, last, now, item.into_table().unwrap_or_default());
        } else if was != Some(value) {
            put(slot, item);
        }
    }
}

/// Every float in `item` with two decimals at most: a gain of 1.2 stays `1.2`, not
/// the f32's `1.2000000476837158`.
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
fn set(path: &Path, table: &str, key: &str, value: &str) -> Result<(), String> {
    change(path, table, |file, _| {
        let slot = file.entry(key).or_insert(toml_edit::Item::None);
        put(slot, toml_edit::value(value));
        Ok(())
    })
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

/// Has `edit` change the table `table`, given what it holds as the app reads it (an
/// older file's lists as they are now), in one atomic
/// write. A file Glint cannot read (a newer Glint's, or one with a mistake in it) is
/// left as it is: the app fell back to the defaults for it, which are not the user's.
fn change(
    path: &Path,
    table: &str,
    edit: impl FnOnce(&mut dyn toml_edit::TableLike, &toml::Table) -> Result<(), String>,
) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.to_string()),
    };
    let read = if text.trim().is_empty() {
        toml::Table::new()
    } else {
        let loaded = glint_core::schema::load::<Config>(&text).map_err(|e| e.to_string())?;
        toml::Table::try_from(loaded.value.sanitized()).map_err(|e| e.to_string())?
    };
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    if doc.get("version").is_none() {
        doc["version"] = toml_edit::value(i64::from(Config::VERSION));
    }
    // A table written inline becomes a table of its own, its keys kept.
    if let Some(item) = doc.get_mut(table)
        && item.is_inline_table()
        && let Ok(kept) = std::mem::take(item).into_table()
    {
        *item = toml_edit::Item::Table(kept);
    }
    if !doc.contains_table(table) {
        doc[table] = toml_edit::table();
    }
    let read = read.get(table).and_then(toml::Value::as_table).cloned();
    if let Some(file) = doc[table].as_table_like_mut() {
        edit(file, &read.unwrap_or_default())?;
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

    /// What the app goes back to is what it knows: the settings whole, and with them
    /// what a refused write did not change.
    #[test]
    fn what_is_known_is_the_settings_as_last_written() {
        let mut config = Config::default();
        config.clips.folder = "D:/Clips".into();
        config.sound.master_volume = glint_core::config::Volume::new(0.35);
        config.games.allow = vec!["a.exe".into(), "b.exe".into()];
        config.audio.apps.push(glint_core::config::AppTrack {
            exe: "Discord.exe".into(),
            ..Default::default()
        });
        let mut known = Known::of(&config);
        assert_eq!(known.config(), config);
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        let mut capture = config.capture.clone();
        capture.cursor = !capture.cursor;
        let section = Section::Capture(capture.clone());
        std::fs::write(&path, "version = 4000\n").expect("a later Glint's");
        assert!(known.set_section(&path, &section).is_err());
        assert_eq!(known.config(), config);
        std::fs::remove_file(&path).expect("gone");
        known.set_section(&path, &section).expect("kept");
        config.capture = capture;
        assert_eq!(known.config(), config);
    }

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
        use glint_core::config::Corner;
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
        Known::default().set_overlay(&path, &overlay).expect("set");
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
        Known::default()
            .set_section(&path, &Section::Audio(audio.clone()))
            .expect("set");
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
        Known::default()
            .set_section(&path, &Section::Games(games))
            .expect("set");
        Known::default()
            .set_section(&path, &Section::Games(Games::default()))
            .expect("set");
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
        Known::default()
            .set_section(&path, &Section::Window(window.clone()))
            .expect("set");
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
        Known::default()
            .set_section(&path, &Section::Encode(encode.clone()))
            .expect("set");
        Known::default()
            .set_section(&path, &Section::Capture(capture.clone()))
            .expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("# mine"), "{text}");
        let config = load::<Config>(&text).expect("loads").value;
        assert_eq!(config.encode, encode);
        assert_eq!(config.capture, capture);
    }

    /// The file is edited by hand while the app runs: what the app changes later
    /// leaves those edits be, beside it in the same table too, and what the app
    /// changed is still written when it goes back to what it was.
    #[test]
    fn a_hand_edit_outlives_the_app_s_next_change() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        let edited = |from: &str, to: &str| {
            let text = std::fs::read_to_string(&path).expect("read");
            assert!(text.contains(from), "{text}");
            std::fs::write(&path, text.replacen(from, to, 1)).expect("written");
        };
        let read = || {
            let text = std::fs::read_to_string(&path).expect("read");
            load::<Config>(&text).expect("loads").value
        };
        let start = Config::default();
        std::fs::write(&path, glint_core::schema::to_text(&start).expect("text")).expect("seeded");
        let mut known = Known::of(&start);

        edited("bitrate_kbps = 160", "bitrate_kbps = 192");
        let mut audio = start.audio.clone();
        audio.mic.muted = true;
        known
            .set_section(&path, &Section::Audio(audio.clone()))
            .expect("set");
        let config = read();
        assert!(config.audio.mic.muted);
        assert_eq!(config.audio.bitrate_kbps, 192, "the hand edit stays");

        // In the very table the app writes to, and an edit of the overlay's.
        edited("muted = true\nmono = false", "muted = true\nmono = true");
        edited("opacity = 1.0", "opacity = 0.5");
        audio.mic.muted = false;
        known
            .set_section(&path, &Section::Audio(audio))
            .expect("set");
        let mut overlay = start.overlay.clone();
        overlay.hud = !overlay.hud;
        known.set_overlay(&path, &overlay).expect("set");
        let config = read();
        assert!(!config.audio.mic.muted, "put back by the app");
        assert!(config.audio.mic.mono);
        assert_eq!(config.audio.bitrate_kbps, 192);
        assert_eq!(config.overlay.opacity, 0.5);
        assert_eq!(config.overlay.hud, overlay.hud);

        // A key set on its own is known too.
        known.set(&path, "hotkeys", "save", "Ctrl+S").expect("set");
        known
            .set_section(&path, &Section::Hotkeys(start.hotkeys.clone()))
            .expect("set");
        assert_eq!(read().hotkeys, start.hotkeys);
    }

    /// A list the app changes keeps what was added to it by hand, and what was taken
    /// out by hand stays out.
    #[test]
    fn a_list_edited_by_hand_keeps_its_entries() {
        use glint_core::config::AppTrack;
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        let by_hand = |edit: &dyn Fn(&mut Config)| {
            let text = std::fs::read_to_string(&path).expect("read");
            let mut config = load::<Config>(&text).expect("loads").value;
            edit(&mut config);
            let text = glint_core::schema::to_text(&config).expect("text");
            std::fs::write(&path, text).expect("written");
        };
        let read = || {
            let text = std::fs::read_to_string(&path).expect("read");
            load::<Config>(&text).expect("loads").value
        };
        let app = |exe: &str| AppTrack {
            exe: exe.into(),
            ..AppTrack::default()
        };
        let mut start = Config::default();
        start.games.allow = vec!["old.exe".into()];
        start.overlay.hidden = vec!["mic".into()];
        start.audio.apps = vec![app("Discord.exe"), app("Spotify.exe")];
        std::fs::write(&path, glint_core::schema::to_text(&start).expect("text")).expect("seeded");
        let mut known = Known::of(&start);
        let Config {
            mut games,
            mut overlay,
            mut audio,
            ..
        } = start;

        by_hand(&|c| c.games.allow.push("foo.exe".into()));
        games.allow.push("bar.exe".into());
        let section = Section::Games(games.clone());
        known.set_section(&path, &section).expect("set");
        assert_eq!(read().games.allow, ["old.exe", "foo.exe", "bar.exe"]);
        by_hand(&|c| c.games.allow.retain(|e| e != "bar.exe"));
        games.allow = vec!["bar.exe".into(), "new.exe".into()];
        let section = Section::Games(games);
        known.set_section(&path, &section).expect("set");
        assert_eq!(read().games.allow, ["foo.exe", "new.exe"]);

        by_hand(&|c| c.overlay.hidden.push("dropped".into()));
        overlay.hidden = vec!["saved".into()];
        known.set_overlay(&path, &overlay).expect("set");
        assert_eq!(read().overlay.hidden, ["dropped", "saved"]);

        // The listed apps are told apart by their programs, and one's settings are
        // each its own.
        by_hand(&|c| {
            c.audio.apps[0].exe = "discord.exe".into();
            c.audio.apps[0].muted = true;
            c.audio.apps.push(app("Teams.exe"));
        });
        audio.apps[0].gain = 0.5;
        let section = Section::Audio(audio.clone());
        known.set_section(&path, &section).expect("set");
        let apps = read().audio.apps;
        let listed = |apps: &[AppTrack]| -> Vec<String> {
            apps.iter().map(|a| a.exe.to_ascii_lowercase()).collect()
        };
        assert_eq!(listed(&apps), ["discord.exe", "spotify.exe", "teams.exe"]);
        assert_eq!((apps[0].gain, apps[0].muted), (0.5, true));
        audio.apps.remove(0);
        let section = Section::Audio(audio);
        known.set_section(&path, &section).expect("set");
        assert_eq!(listed(&read().audio.apps), ["spotify.exe", "teams.exe"]);
    }

    /// A file first written by an older Glint keeps that version, and its lists are read
    /// as they are now: a list the app changes is the one it read, not the one written.
    #[test]
    fn a_list_in_an_older_file_is_changed_as_it_is_read() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        let read = || {
            let text = std::fs::read_to_string(&path).expect("read");
            load::<Config>(&text).expect("loads").value.sanitized()
        };
        let old = "version = 11\n[window]\nhidden = [\"layers\", \"mixer\"]\n";
        std::fs::write(&path, old).expect("written");
        let mut window = read().window;
        assert_eq!(window.hidden.len(), 1, "the two are one panel now");
        window.hidden.clear();
        let section = Section::Window(window);
        Known::of(&read())
            .set_section(&path, &section)
            .expect("set");
        assert!(read().window.hidden.is_empty(), "it stays open");

        let app = |exe: &str| format!("[[audio.apps]]\nexe = \"{exe}\"\n");
        let old = ["a.exe", "b.exe", "c.exe"].map(app).concat();
        std::fs::write(&path, format!("version = 10\n{old}")).expect("written");
        let tracks =
            || -> Vec<Vec<u8>> { read().audio.apps.into_iter().map(|a| a.tracks).collect() };
        let before = tracks();
        assert_ne!(before[1], before[0], "a track each");
        let mut audio = read().audio;
        audio.apps.remove(0);
        let section = Section::Audio(audio);
        Known::of(&read())
            .set_section(&path, &section)
            .expect("set");
        assert_eq!(tracks(), before[1..], "the others stay on theirs");
    }

    #[test]
    fn a_table_written_inline_keeps_its_other_keys() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "version = 3\nhotkeys = { save = \"Alt+F10\", marker = \"Alt+F7\" }\n",
        )
        .expect("written");
        set(&path, "hotkeys", "save", "Ctrl+Shift+S").expect("set");
        let text = std::fs::read_to_string(&path).expect("read");
        let config = load::<Config>(&text).expect("loads").value;
        assert_eq!(config.hotkeys.save, "Ctrl+Shift+S");
        assert_eq!(config.hotkeys.marker, "Alt+F7", "{text}");
    }

    #[test]
    fn a_file_glint_cannot_read_is_left_as_it_is() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("config.toml");
        // A newer Glint's file, and one with a typo: the app falls back to the
        // defaults for both, which must not be written over the user's own.
        let newer = format!(
            "version = {}\n[audio]\nbitrate_kbps = 96\n",
            Config::VERSION + 1
        );
        let typo = "version = 3\n[audio]\nbitrate_kbps = \"high\"\n";
        for text in [newer.as_str(), typo] {
            std::fs::write(&path, text).expect("written");
            let audio = Section::Audio(Config::default().audio);
            assert!(
                Known::default().set_section(&path, &audio).is_err(),
                "{text}"
            );
            assert!(
                Known::default()
                    .set_overlay(&path, &Overlay::default())
                    .is_err()
            );
            assert!(set(&path, "hotkeys", "save", "Alt+F10").is_err());
            assert_eq!(std::fs::read_to_string(&path).expect("read"), text);
        }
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
