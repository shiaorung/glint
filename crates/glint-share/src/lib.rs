//! Sharing a finished render: on the clipboard as a file, shown in
//! Explorer, and sent to a Discord webhook when one is set. Also the plain
//! HTTPS the update check and an update use, and the seal an update is taken by.
//!
//! The bytes each of these hands Windows are made here, pure, and tested on any
//! OS; the calls themselves are in [`win`]. Presets and the target-size ladder are
//! `glint_core::presets` and `glint_core::share`; the render is `glint-editor`'s.

pub mod clipboard;
pub mod http;
#[cfg(windows)]
pub mod seal;
pub mod webhook;
#[cfg(windows)]
pub mod win;

/// Why a share step failed.
#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    /// Windows refused; carries what it said.
    #[error("{0}")]
    Windows(String),
    /// The address is not one Glint sends to.
    #[error("not an https address Glint sends to")]
    BadUrl,
    /// The server answered with this status.
    #[error("the server answered {0}")]
    Status(u16),
}
