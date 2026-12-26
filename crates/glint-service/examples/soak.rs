//! Dev tool (Windows): the whole service on this machine's own hardware, driven at
//! random for as long as asked, with every clip and export it writes checked. Not
//! shipped.
//!
//! `soak <seconds> <folder> [seed]` records a window of its own, past the edge of every
//! display, through every encoder, codec, rate and size, changing the scene, saving,
//! exporting, pausing and resuming as it goes, with Studio's previews and meters asked
//! for all the while. Each picture of the window carries its number, so those recorded
//! and those shown are known. It uses no display, no mic, no tray, no hotkeys, no
//! overlay and no pipe, so a Glint already running is left alone.
//! `LOCALAPPDATA` must point into the folder: nothing of the user's is read or written.
#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
#[path = "soak/run.rs"]
mod run;
#[cfg(windows)]
#[path = "soak/screen.rs"]
mod screen;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    run::main()
}

#[cfg(not(windows))]
fn main() {}
