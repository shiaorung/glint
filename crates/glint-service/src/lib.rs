//! The Glint service: owns capture, encode, the replay buffer and
//! every clip write. The library holds the portable parts (control loop, pipeline,
//! saver, IPC server, self-test); `main.rs` and [`win`] add Windows: tray, hotkeys,
//! foreground detection, the named pipe, Graphics Capture and AMF.

pub mod audio;
pub mod exporter;
pub mod images;
pub mod ipc_server;
pub mod library;
pub mod logic;
pub mod memory_pipe;
pub mod pipeline;
pub mod saver;
pub mod selftest;
pub mod service;
pub mod synthetic;
mod timers;
pub mod webcam;
pub mod worker;

#[cfg(windows)]
pub mod win;
