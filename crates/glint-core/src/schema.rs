//! Versioned file schemas.
//!
//! Every schema file carries a top-level `version`. Loading reads it, runs the
//! migrations from that version up to [`Schema::VERSION`], then deserializes. A file
//! newer than this build is refused untouched, so an older Glint never overwrites
//! settings it does not understand.
//!
//! Rules for schema types:
//! - `#[serde(default)]` on every struct: a missing key takes its default, so an
//!   empty config file works.
//! - No field named `version`; the envelope owns it.
//! - No `Option` fields: a `None` vanishes from the file and hides from the shape
//!   check in [`check_fixtures`]. Use an explicit empty value instead.
//! - Changing the shape means: bump `VERSION`, append a migration, add the fixture
//!   `v<N>` and keep the old ones. [`check_fixtures`] enforces all three.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// File syntax of a schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Hand-editable settings files.
    Toml,
    /// Machine-written files such as sidecars and edit lists.
    Json,
}

impl Format {
    /// File extension without the dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Format::Toml => "toml",
            Format::Json => "json",
        }
    }
}

/// One migration step. Receives the document of version `n` without its `version`
/// key and rewrites it in place into version `n + 1`.
///
/// Steps must tolerate keys that are already in the new shape, because a file with
/// no `version` key is treated as version 1.
pub type Migration = fn(&mut Map<String, Value>) -> Result<(), String>;

/// The step for a version that only adds keys or values, each with a default that
/// means what the older file meant: nothing in the document moves.
pub fn adds_only(_doc: &mut Map<String, Value>) -> Result<(), String> {
    Ok(())
}

/// A file format with a version and migrations.
pub trait Schema: Serialize + DeserializeOwned + Default {
    /// Name used in errors and as the fixture folder name.
    const NAME: &'static str;
    /// The version this build writes.
    const VERSION: u32;
    /// File syntax.
    const FORMAT: Format;
    /// `MIGRATIONS[i]` turns version `i + 1` into version `i + 2`.
    /// Its length must be `VERSION - 1`.
    const MIGRATIONS: &'static [Migration];

    /// A value with every list and optional part filled in, so the fixture check
    /// sees the shape of their contents too. The default value leaves them empty.
    fn example() -> Self {
        Self::default()
    }
}

/// A successfully loaded document.
#[derive(Debug)]
pub struct Loaded<T> {
    /// The value, migrated to the current version.
    pub value: T,
    /// The version the file was written as.
    pub from_version: u32,
    /// Keys the current schema does not know, as dotted paths. They are dropped.
    pub unknown_keys: Vec<String>,
}

/// Why a document could not be loaded or written.
#[derive(Debug, thiserror::Error)]
pub enum SchemaError {
    /// The text is not valid TOML or JSON.
    #[error("{schema}: not valid {format:?}: {message}")]
    Syntax {
        /// Schema name.
        schema: &'static str,
        /// Expected syntax.
        format: Format,
        /// Parser message, with position where available.
        message: String,
    },
    /// The top level is not a table or object.
    #[error("{schema}: the top level must be a table")]
    NotATable {
        /// Schema name.
        schema: &'static str,
    },
    /// `version` is present but not a positive integer.
    #[error("{schema}: `version` must be a whole number from 1 up")]
    BadVersion {
        /// Schema name.
        schema: &'static str,
    },
    /// Written by a newer Glint. The file must be left untouched.
    #[error(
        "{schema}: version {found} is newer than this Glint understands ({supported}); update Glint"
    )]
    Newer {
        /// Schema name.
        schema: &'static str,
        /// Version in the file.
        found: u32,
        /// Newest version this build understands.
        supported: u32,
    },
    /// A migration step is missing. This is a bug, caught by [`check_fixtures`].
    #[error("{schema}: no migration from version {from}")]
    MissingMigration {
        /// Schema name.
        schema: &'static str,
        /// Version without a step.
        from: u32,
    },
    /// A migration step failed.
    #[error("{schema}: migrating from version {from} failed: {message}")]
    Migration {
        /// Schema name.
        schema: &'static str,
        /// Version the failing step starts from.
        from: u32,
        /// Step message.
        message: String,
    },
    /// A value has the wrong type or range.
    #[error("{schema}: {path}: {message}")]
    Value {
        /// Schema name.
        schema: &'static str,
        /// Dotted path to the value.
        path: String,
        /// What is wrong.
        message: String,
    },
    /// The value could not be written out.
    #[error("{schema}: cannot write: {message}")]
    Write {
        /// Schema name.
        schema: &'static str,
        /// Serializer message.
        message: String,
    },
}

/// Parses, migrates and deserializes a document of schema `T`.
pub fn load<T: Schema>(text: &str) -> Result<Loaded<T>, SchemaError> {
    let mut doc = parse_table::<T>(text)?;
    let from_version = take_version::<T>(&mut doc)?;
    if from_version > T::VERSION {
        return Err(SchemaError::Newer {
            schema: T::NAME,
            found: from_version,
            supported: T::VERSION,
        });
    }
    for from in from_version..T::VERSION {
        let step = usize::try_from(from - 1)
            .ok()
            .and_then(|index| T::MIGRATIONS.get(index))
            .ok_or(SchemaError::MissingMigration {
                schema: T::NAME,
                from,
            })?;
        step(&mut doc).map_err(|message| SchemaError::Migration {
            schema: T::NAME,
            from,
            message,
        })?;
    }

    let mut doc = Value::Object(doc);
    bound_floats(&mut doc);
    let mut unknown_keys = Vec::new();
    let mut record = |path: serde_ignored::Path<'_>| unknown_keys.push(path.to_string());
    let ignored = serde_ignored::Deserializer::new(doc, &mut record);
    let value = serde_path_to_error::deserialize(ignored).map_err(|error| SchemaError::Value {
        schema: T::NAME,
        path: error.path().to_string(),
        message: error.into_inner().to_string(),
    })?;
    Ok(Loaded {
        value,
        from_version,
        unknown_keys,
    })
}

/// Takes a number past the largest 32-bit float as that largest one. A 32-bit
/// field would read it as infinite and write it back as `inf`, a file that
/// never loads again.
fn bound_floats(value: &mut Value) {
    match value {
        Value::Number(n) => {
            let largest = f64::from(f32::MAX);
            if let Some(v) = n.as_f64().filter(|v| n.is_f64() && v.abs() > largest)
                && let Some(bounded) = serde_json::Number::from_f64(largest.copysign(v))
            {
                *n = bounded;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(bound_floats),
        Value::Object(map) => map.values_mut().for_each(bound_floats),
        Value::Null | Value::Bool(_) | Value::String(_) => {}
    }
}

#[derive(Serialize)]
struct Envelope<'a, T> {
    version: u32,
    #[serde(flatten)]
    body: &'a T,
}

/// Serializes `value` with the current `version` as the first key.
pub fn to_text<T: Schema>(value: &T) -> Result<String, SchemaError> {
    let envelope = Envelope {
        version: T::VERSION,
        body: value,
    };
    let write_error = |message: String| SchemaError::Write {
        schema: T::NAME,
        message,
    };
    match T::FORMAT {
        Format::Toml => toml::to_string(&envelope).map_err(|error| write_error(error.to_string())),
        Format::Json => serde_json::to_string_pretty(&envelope)
            .map(|mut text| {
                text.push('\n');
                text
            })
            .map_err(|error| write_error(error.to_string())),
    }
}

fn parse_table<T: Schema>(text: &str) -> Result<Map<String, Value>, SchemaError> {
    let syntax = |message: String| SchemaError::Syntax {
        schema: T::NAME,
        format: T::FORMAT,
        message,
    };
    let value: Value = match T::FORMAT {
        Format::Toml => toml::from_str(text).map_err(|error| syntax(error.to_string()))?,
        Format::Json => serde_json::from_str(text).map_err(|error| syntax(error.to_string()))?,
    };
    if let Value::Object(map) = value {
        Ok(map)
    } else {
        Err(SchemaError::NotATable { schema: T::NAME })
    }
}

fn take_version<T: Schema>(doc: &mut Map<String, Value>) -> Result<u32, SchemaError> {
    match doc.remove("version") {
        None => Ok(1),
        Some(value) => value
            .as_u64()
            .and_then(|version| u32::try_from(version).ok())
            .filter(|version| *version >= 1)
            .ok_or(SchemaError::BadVersion { schema: T::NAME }),
    }
}

/// The version `text` was written as, if it is a document of schema `T` at all: an
/// empty one is not.
pub(crate) fn version_of<T: Schema>(text: &str) -> Option<u32> {
    let mut doc = parse_table::<T>(text).ok().filter(|doc| !doc.is_empty())?;
    take_version::<T>(&mut doc).ok()
}

/// Every key path in a document with the kind of value at it, for example
/// `sound.master_volume: number`. Array elements appear under `path[]`. The
/// `version` key is left out. Values are ignored: only the shape matters.
pub fn shape<T: Schema>(text: &str) -> Result<BTreeSet<String>, SchemaError> {
    let mut doc = parse_table::<T>(text)?;
    doc.remove("version");
    let mut out = BTreeSet::new();
    collect_shape("", &Value::Object(doc), &mut out);
    Ok(out)
}

fn collect_shape(path: &str, value: &Value, out: &mut BTreeSet<String>) {
    let join = |key: &str| {
        if path.is_empty() {
            key.to_owned()
        } else {
            format!("{path}.{key}")
        }
    };
    match value {
        Value::Object(map) => {
            if !path.is_empty() {
                out.insert(format!("{path}: table"));
            }
            for (key, child) in map {
                collect_shape(&join(key), child, out);
            }
        }
        Value::Array(items) => {
            out.insert(format!("{path}: array"));
            for item in items {
                collect_shape(&format!("{path}[]"), item, out);
            }
        }
        Value::String(_) => {
            out.insert(format!("{path}: string"));
        }
        Value::Number(_) => {
            out.insert(format!("{path}: number"));
        }
        Value::Bool(_) => {
            out.insert(format!("{path}: bool"));
        }
        Value::Null => {
            out.insert(format!("{path}: null"));
        }
    }
}

/// What [`check_fixtures`] verified.
#[derive(Debug)]
pub struct FixtureReport {
    /// Fixture files loaded, oldest first.
    pub files: Vec<String>,
}

/// Verifies the fixture folder of schema `T` (`<dir>/v1.<ext>` … `v<VERSION>.<ext>`):
///
/// 1. there is one migration per version step;
/// 2. every version from 1 to `VERSION` has a fixture;
/// 3. each fixture loads, reports its own version and has no unknown keys;
/// 4. the newest fixture has exactly the shape the code writes today, for
///    [`Schema::example`] (lists and optional parts filled in).
///
/// Rule 4 is what makes a schema change without a version bump fail the build.
pub fn check_fixtures<T: Schema>(dir: &Path) -> Result<FixtureReport, String> {
    let steps = usize::try_from(T::VERSION.saturating_sub(1)).unwrap_or(usize::MAX);
    if T::MIGRATIONS.len() != steps {
        return Err(format!(
            "{}: VERSION is {} so there must be {steps} migrations, found {}",
            T::NAME,
            T::VERSION,
            T::MIGRATIONS.len()
        ));
    }

    let mut files = Vec::new();
    let mut newest_text = String::new();
    for version in 1..=T::VERSION {
        let path = dir.join(format!("v{version}.{}", T::FORMAT.extension()));
        // edge: fixture files for tests
        let text = std::fs::read_to_string(&path).map_err(|error| {
            format!(
                "{}: fixture {} is required: {error}",
                T::NAME,
                path.display()
            )
        })?;
        let loaded = load::<T>(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        if loaded.from_version != version {
            return Err(format!(
                "{}: declares version {}, expected {version}",
                path.display(),
                loaded.from_version
            ));
        }
        if !loaded.unknown_keys.is_empty() {
            return Err(format!(
                "{}: keys lost after migration: {:?}. Add a migration step that moves them.",
                path.display(),
                loaded.unknown_keys
            ));
        }
        files.push(path.display().to_string());
        newest_text = text;
    }

    let written = to_text(&T::example()).map_err(|error| error.to_string())?;
    let expected = shape::<T>(&written).map_err(|error| error.to_string())?;
    let actual = shape::<T>(&newest_text).map_err(|error| error.to_string())?;
    if expected != actual {
        let missing: Vec<_> = expected.difference(&actual).collect();
        let extra: Vec<_> = actual.difference(&expected).collect();
        return Err(format!(
            "{name}: the code's shape differs from fixture v{version}.\n  \
             in code, not in fixture: {missing:?}\n  \
             in fixture, not in code: {extra:?}\n\
             If the schema changed: bump {name} VERSION, add a migration, add fixture \
             v{next}. If only the fixture is stale, fix the fixture.",
            name = T::NAME,
            version = T::VERSION,
            next = T::VERSION + 1,
        ));
    }
    Ok(FixtureReport { files })
}

#[cfg(test)]
mod tests {
    //! A three-version demo schema exercises every path of the machinery.

    use super::{Format, Migration, Schema, SchemaError, check_fixtures, load, shape, to_text};
    use serde::{Deserialize, Serialize};
    use serde_json::{Map, Value, json};

    /// v1: `{ volume = 0.5 }`
    /// v2: `volume` renamed to `gain`.
    /// v3: `gain` moved under `[sound]`, `muted` added.
    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Demo {
        sound: DemoSound,
    }

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct DemoSound {
        gain: f64,
        muted: bool,
    }

    fn v1_to_v2(doc: &mut Map<String, Value>) -> Result<(), String> {
        if let Some(volume) = doc.remove("volume") {
            doc.insert("gain".into(), volume);
        }
        Ok(())
    }

    fn v2_to_v3(doc: &mut Map<String, Value>) -> Result<(), String> {
        if let Some(gain) = doc.remove("gain") {
            let sound = doc
                .entry("sound")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or("`sound` must be a table")?;
            sound.insert("gain".into(), gain);
        }
        Ok(())
    }

    impl Schema for Demo {
        const NAME: &'static str = "demo";
        const VERSION: u32 = 3;
        const FORMAT: Format = Format::Toml;
        const MIGRATIONS: &'static [Migration] = &[v1_to_v2, v2_to_v3];
    }

    /// A file with a 32-bit float.
    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Narrow {
        x: f32,
    }

    impl Schema for Narrow {
        const NAME: &'static str = "narrow";
        const VERSION: u32 = 1;
        const FORMAT: Format = Format::Toml;
        const MIGRATIONS: &'static [Migration] = &[];
    }

    #[test]
    fn a_number_too_large_for_its_field_saves_a_file_that_loads_again() {
        for (text, x) in [
            ("x = 1e308", f32::MAX),
            ("x = -1e300", -f32::MAX),
            ("x = 0.5", 0.5),
        ] {
            let loaded = load::<Narrow>(text).expect("loads").value;
            assert_eq!(loaded.x, x, "{text}");
            let saved = to_text(&loaded).expect("saves");
            assert_eq!(load::<Narrow>(&saved).expect("loads again").value, loaded);
        }
    }

    #[test]
    fn migrates_every_old_version() {
        for text in ["version = 1\nvolume = 0.25", "version = 2\ngain = 0.25"] {
            let loaded = load::<Demo>(text).unwrap();
            assert_eq!(loaded.value.sound.gain, 0.25, "{text}");
            assert!(loaded.unknown_keys.is_empty());
        }
    }

    #[test]
    fn missing_version_means_one_and_empty_means_default() {
        let loaded = load::<Demo>("volume = 0.75").unwrap();
        assert_eq!(loaded.from_version, 1);
        assert_eq!(loaded.value.sound.gain, 0.75);
        assert_eq!(load::<Demo>("").unwrap().value, Demo::default());
    }

    #[test]
    fn newer_files_are_refused() {
        let error = load::<Demo>("version = 4").unwrap_err();
        assert!(matches!(
            error,
            SchemaError::Newer {
                found: 4,
                supported: 3,
                ..
            }
        ));
    }

    #[test]
    fn bad_versions_and_values_say_where() {
        assert!(matches!(
            load::<Demo>("version = 0"),
            Err(SchemaError::BadVersion { .. })
        ));
        assert!(matches!(
            load::<Demo>("version = \"3\""),
            Err(SchemaError::BadVersion { .. })
        ));
        match load::<Demo>("version = 3\n[sound]\ngain = \"loud\"") {
            Err(SchemaError::Value { path, .. }) => assert_eq!(path, "sound.gain"),
            other => panic!("expected a value error, got {other:?}"),
        }
    }

    #[test]
    fn unknown_keys_are_reported_not_fatal() {
        let loaded = load::<Demo>("version = 3\ncolour = 1\n[sound]\ngian = 2").unwrap();
        assert_eq!(loaded.unknown_keys, ["colour", "sound.gian"]);
    }

    #[test]
    fn writes_version_first_and_round_trips() {
        let demo = Demo {
            sound: DemoSound {
                gain: 0.5,
                muted: true,
            },
        };
        let text = to_text(&demo).unwrap();
        assert!(text.starts_with("version = 3\n"), "{text}");
        assert_eq!(load::<Demo>(&text).unwrap().value, demo);
    }

    #[test]
    fn shape_ignores_values() {
        let a = shape::<Demo>("version = 3\n[sound]\ngain = 1.0\nmuted = true").unwrap();
        let b = shape::<Demo>("[sound]\ngain = 0.1\nmuted = false").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn fixture_check_catches_an_unbumped_change() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("v1.toml"), "version = 1\nvolume = 0.5\n").unwrap();
        std::fs::write(dir.path().join("v2.toml"), "version = 2\ngain = 0.5\n").unwrap();
        // v3 written before `muted` existed: the code's shape no longer matches.
        std::fs::write(
            dir.path().join("v3.toml"),
            "version = 3\n[sound]\ngain = 0.5\n",
        )
        .unwrap();
        let error = check_fixtures::<Demo>(dir.path()).unwrap_err();
        assert!(error.contains("sound.muted: bool"), "{error}");

        std::fs::write(
            dir.path().join("v3.toml"),
            "version = 3\n[sound]\ngain = 0.5\nmuted = false\n",
        )
        .unwrap();
        let report = check_fixtures::<Demo>(dir.path()).unwrap();
        assert_eq!(report.files.len(), 3);
    }

    #[test]
    fn fixture_check_requires_every_version() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("v1.toml"), "version = 1\n").unwrap();
        let error = check_fixtures::<Demo>(dir.path()).unwrap_err();
        assert!(error.contains("v2.toml is required"), "{error}");
    }
}
