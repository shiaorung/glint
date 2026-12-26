//! Single-clip export: an edit list applied to a clip and written
//! as a new file in `Exports`. The clip is only ever read.
//!
//! - [`plan`], pure: what the export does, from the clip's index and the edit list
//!   (passthrough, smart render or full render; which samples are copied, which
//!   re-encoded; how each audio track is made), and its waveform peaks.
//! - [`export`]: runs a plan through a [`export::Backend`] and writes the file.
//! - [`output`], pure: an export's name and sidecar.
//! - [`soft`]: the software backend, on any OS, and synthetic clips for tests.
//! - `win` (Windows): the hardware backend.

pub mod export;
pub mod film;
pub mod output;
mod place;
pub mod plan;
pub mod soft;
#[cfg(windows)]
pub mod win;

pub use export::{Backend, ExportError, Exported, Source, export, export_to};
pub use plan::{Mode, Plan, PlanError, Render, Step, plan, render};
