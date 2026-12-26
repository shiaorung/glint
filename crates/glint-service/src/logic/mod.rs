//! The functional core of the service. Everything here takes data and
//! returns data: no clock reads, no files, no threads, no devices, no logging. Time and
//! facts about the world arrive inside inputs; everything to be done leaves as
//! effects. The imperative shell (`crate::service` and the platform code) gathers
//! inputs, performs effects, and owns every resource.
//!
//! `cargo xtask check` enforces this: a forbidden import in this folder fails the
//! build's purity step.

pub mod exports;
pub mod fallback;
pub mod gpu;
pub mod library;
pub mod machine;
pub mod markers;
pub mod news;
pub mod preview;
pub mod watch;
