//! Sound cues, synthesized from tokens. No audio files ship; tuning
//! a cue is a text change in `design/tokens.toml`.

pub mod checks;
pub mod synth;
pub mod wav;

pub use checks::{CueReport, Report, check_all};
pub use synth::{Rendered, render, render_all};
