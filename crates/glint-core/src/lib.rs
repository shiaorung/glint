//! Shared types for every Glint crate: config, tokens, ids, scene model, edit list,
//! IPC messages, ring buffer, target-size math and timeline math.
//!
//! No platform code. Builds and tests on any OS.

pub mod audio;
pub mod audio_ring;
pub mod calendar;
pub mod clock;
pub mod config;
pub mod edits;
pub mod events;
pub mod fsx;
pub mod games;
pub mod hotkey;
pub mod identity;
pub mod ipc;
pub mod layout;
pub mod library;
pub mod logging;
pub mod media;
pub mod mixer;
pub mod paths;
pub mod peaks;
pub mod presets;
pub mod profiles;
pub mod retime;
pub mod ring;
pub mod ruler;
pub mod scene;
pub mod schema;
pub mod share;
pub mod sidecar;
pub mod signals;
pub mod srgb;
pub mod studio;
pub mod tokens;
pub mod update;
