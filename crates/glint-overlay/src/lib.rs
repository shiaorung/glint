//! The overlay: a transparent, click-through, non-activating window
//! over the game that confirms what Glint is doing. No injection, no game hooks. And
//! the tray's menu, drawn the same way.
//!
//! - [`board`]: what shows when, pure: events in, scenes out, and when it is idle.
//! - [`preview`]: the board settled with a sample, as System's overlay page shows it.
//! - `window` (Windows): the layered window and its thread. It draws on the CPU only
//!   while something shows; idle, it is hidden and blocks with no timer.
//! - [`tray`]: the tray's menu, pure: the hand and the keys in, a choice and scenes
//!   out. `tray_window` (Windows) shows it on the service's shell thread.

pub mod board;
#[cfg(windows)]
mod layered;
#[cfg(any(windows, test))]
mod pace;
pub mod preview;
pub mod tray;
#[cfg(windows)]
pub mod tray_window;
#[cfg(windows)]
pub mod window;

#[cfg(test)]
mod tests;
