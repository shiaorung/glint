//! Tokens the lab can edit live, and the write-back to `design/tokens.toml`.
//! Edits keep the file's comments and layout (toml_edit), are validated before they
//! are written, and are written atomically.

use std::path::Path;

use glint_core::fsx::atomic_write;
use glint_core::tokens::Tokens;
use toml_edit::{DocumentMut, Item, Value};

/// Dotted path and step size.
pub(crate) const PARAMS: &[(&str, f64)] = &[
    ("rhythm.bpm", 5.0),
    ("springs.snappy.stiffness", 50.0),
    ("springs.snappy.damping", 2.0),
    ("springs.smooth.stiffness", 20.0),
    ("springs.smooth.damping", 1.0),
    ("springs.gentle.stiffness", 10.0),
    ("springs.gentle.damping", 0.5),
    ("motion.glint_pass.width", 0.02),
    ("motion.glint_pass.intensity", 0.05),
    ("motion.glint_pass.angle_deg", 2.0),
    ("motion.catch.ack_beats", 0.0625),
    ("motion.catch.catch_beats", 0.125),
    ("glass.surface.card.blur", 2.0),
    ("glass.surface.card.alpha", 0.02),
    ("glass.grain", 0.005),
];

/// The current value at `path`.
pub(crate) fn read(tokens: &Tokens, path: &str) -> Option<f64> {
    Some(match path {
        "rhythm.bpm" => tokens.rhythm.bpm,
        "springs.snappy.stiffness" => tokens.springs.snappy.stiffness,
        "springs.snappy.damping" => tokens.springs.snappy.damping,
        "springs.smooth.stiffness" => tokens.springs.smooth.stiffness,
        "springs.smooth.damping" => tokens.springs.smooth.damping,
        "springs.gentle.stiffness" => tokens.springs.gentle.stiffness,
        "springs.gentle.damping" => tokens.springs.gentle.damping,
        "motion.glint_pass.width" => tokens.motion.glint_pass.width,
        "motion.glint_pass.intensity" => tokens.motion.glint_pass.intensity,
        "motion.glint_pass.angle_deg" => tokens.motion.glint_pass.angle_deg,
        "motion.catch.ack_beats" => tokens.motion.catch.ack_beats,
        "motion.catch.catch_beats" => tokens.motion.catch.catch_beats,
        "glass.surface.card.blur" => tokens.glass.surface.card.blur,
        "glass.surface.card.alpha" => tokens.glass.surface.card.alpha,
        "glass.grain" => tokens.glass.grain,
        _ => return None,
    })
}

/// Adds `delta` to the number at `path` in `file`. Returns the new tokens, or a
/// short reason when the edit is invalid (the file is then left untouched).
pub(crate) fn write_param(file: &Path, path: &str, delta: f64) -> Result<Tokens, String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let mut item: &mut Item = doc.as_item_mut();
    for key in path.split('.') {
        item = item
            .get_mut(key)
            .ok_or_else(|| format!("{path} not found"))?;
    }
    let value = item
        .as_value_mut()
        .ok_or_else(|| format!("{path} is not a value"))?;
    let decor = value.decor().clone();
    let next = match value {
        Value::Integer(i) => {
            let v = *i.value() as f64 + delta;
            if v.fract() == 0.0 {
                Value::from(v as i64)
            } else {
                Value::from(v)
            }
        }
        Value::Float(f) => Value::from(round(*f.value() + delta)),
        Value::String(_)
        | Value::Boolean(_)
        | Value::Datetime(_)
        | Value::Array(_)
        | Value::InlineTable(_) => return Err(format!("{path} is not a number")),
    };
    *value = next;
    *value.decor_mut() = decor;
    let new_text = doc.to_string();
    let tokens = Tokens::parse(&new_text).map_err(|e| match e {
        glint_core::tokens::TokenError::Invalid(problems) => {
            format!("refused: {}", problems.first().cloned().unwrap_or_default())
        }
        other @ (glint_core::tokens::TokenError::Parse(_)
        | glint_core::tokens::TokenError::Read { .. }) => format!("refused: {other}"),
    })?;
    atomic_write(file, new_text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(tokens)
}

/// Keeps written numbers short: steps are decimal, float sums are not.
fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

#[cfg(test)]
mod tests {
    use super::{PARAMS, read, write_param};
    use glint_core::tokens::Tokens;

    #[test]
    fn every_param_is_readable() {
        let tokens = Tokens::builtin();
        for (path, _) in PARAMS {
            assert!(read(&tokens, path).is_some(), "{path}");
        }
    }

    #[test]
    fn writes_keep_comments_and_refuse_invalid_values() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tokens.toml");
        std::fs::write(
            &file,
            std::fs::read_to_string(Tokens::source_path()).unwrap(),
        )
        .unwrap();
        let tokens = write_param(&file, "rhythm.bpm", 5.0).unwrap();
        assert_eq!(tokens.rhythm.bpm, 125.0);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("bpm = 125             # one beat = 500 ms"),
            "{text}"
        );
        // Too little damping overshoots the constant-tier cap: refused, file untouched.
        let error = write_param(&file, "springs.snappy.damping", -40.0).unwrap_err();
        assert!(error.starts_with("refused"), "{error}");
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("damping = 66.0")
        );
    }
}
