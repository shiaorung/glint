//! Glint's per-user installer, as data: the payload's layout, where each
//! thing goes and what Windows is told about it. The Windows calls are in [`win`];
//! [`install`] puts them in order.
//!
//! - Installs for the current user only, without admin rights, into
//!   `%LOCALAPPDATA%\Programs\Glint`, with a Start menu shortcut and an entry in
//!   Settings > Apps that uninstalls.
//! - Uninstalling removes what was installed and keeps the user's clips, settings,
//!   library and logs (`%LOCALAPPDATA%\Glint`), so a reinstall picks up where it was.

pub mod files;
pub mod icon;
pub mod imports;
pub mod install;
pub mod payload;
pub mod plan;
#[cfg(windows)]
pub mod win;
