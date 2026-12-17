//! Schema fixtures. `cargo xtask check` runs this target as its
//! `schemas` step. Each versioned schema gets one test here.

use std::path::PathBuf;

use glint_core::config::Config;
use glint_core::edits::EditList;
use glint_core::presets::Presets;
use glint_core::profiles::Profiles;
use glint_core::schema::{Schema, check_fixtures};
use glint_core::sidecar::Sidecar;

fn fixtures<T: Schema>() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/schemas")
        .join(T::NAME)
}

#[test]
fn config() {
    let report = check_fixtures::<Config>(&fixtures::<Config>()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(report.files.len(), Config::VERSION as usize);
}

#[test]
fn sidecar() {
    let report =
        check_fixtures::<Sidecar>(&fixtures::<Sidecar>()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(report.files.len(), Sidecar::VERSION as usize);
}

#[test]
fn edits() {
    let report =
        check_fixtures::<EditList>(&fixtures::<EditList>()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(report.files.len(), EditList::VERSION as usize);
}

#[test]
fn profiles() {
    let report =
        check_fixtures::<Profiles>(&fixtures::<Profiles>()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(report.files.len(), Profiles::VERSION as usize);
}

#[test]
fn presets() {
    let report =
        check_fixtures::<Presets>(&fixtures::<Presets>()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(report.files.len(), Presets::VERSION as usize);
}
