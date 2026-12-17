//! Glint's developer task runner, invoked as `cargo xtask <command>`.
//!
//! Exit codes are part of the interface, so a script can tell a stub from a failure:
//! 0 ok, 1 a step failed, 2 usage error, 3 not implemented yet.

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "xtask reports to the developer's terminal; that output is its interface, not logging"
)]

mod commands;
mod crates;
mod lean;
mod purity;
mod run;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run::finish(commands::dispatch(&args))
}
