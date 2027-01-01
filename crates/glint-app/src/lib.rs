//! The Glint window's logic and look, apart from
//! its shell (`main.rs`), so tests and snapshots can drive and draw every screen
//! without a window or a service.
//!
//! - [`app`]: state and decisions, pure; [`able`]: which controls can act now.
//! - [`studio`]: Studio's editing, pure.
//! - [`editor`]: the clip editor's state, pure.
//! - [`typed`]: what the text fields do with what is typed, pure.
//! - [`system`]: the System tab's settings as values, pure.
//! - [`view`]: layout and the scene, pure.
//! - [`link`]: the line to the service (a thread).
//! - [`cache`], [`settings`]: the files the app keeps and edits; [`writer`]: the
//!   thread that writes them.
//! - [`closing`]: how long its process outlives a closed window, pure.
//! - [`place`]: where the window goes on the displays there are, pure.
//! - [`platform`]: what the app asks of Windows.
//! - [`identities`]: each library game's display name and icon, pure;
//!   [`identify`]: the shell that resolves them.
#![expect(
    clippy::cognitive_complexity,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    reason = "the app's views predate the lean lints; they meet them as each view is rewritten, the Clips page first"
)]

pub mod able;
pub mod about;
pub mod advice;
pub mod app;
pub mod arrange;
pub mod cache;
pub mod chrome;
pub mod clips;
pub mod clips_view;
pub mod closing;
pub mod coast;
pub mod context;
pub mod editor;
mod editor_view;
pub mod field;
pub mod glow;
pub mod identify;
pub mod identities;
pub mod island;
pub mod keyed;
pub mod link;
pub mod liquid;
pub mod magnet;
pub mod offer;
pub mod opening;
pub mod pacing;
pub mod palette;
pub mod palette_view;
pub mod place;
pub mod platform;
pub mod pointer;
pub mod presence;
pub mod present;
pub mod reveal;
pub mod ring;
pub mod scrub;
pub mod settings;
pub mod studio;
pub mod studio_view;
pub mod system;
pub mod system_view;
pub mod theatre;
pub mod tooltip;
pub mod touch;
pub mod tour;
pub mod typed;
#[cfg(windows)]
pub mod updating;
pub mod view;
pub mod widgets;
pub mod worn;
pub mod writer;
