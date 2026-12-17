//! `glint-lab`: Glint's development bench. Debug tooling only, never shipped.
//!
//! With no subcommand it opens the motion lab (keys are listed in `lab.rs`).
//!
//! Subcommands (run through `cargo xtask`):
//! - `bench [seconds]`: the glass demo's frame times, borderless fullscreen.
//! - `autoplay`: replay the demo and every signature motion once in a window, then exit.
//! - `sfx <out-dir> [--tokens <file>]`: render every cue to WAV and run the sound checks.
//! - `sheet <name|all> <dir> [--tokens <file>]`: film motions into PNG + JSON goldens.
//! - `shot <motion> <t-ms> <out.png> [WxH]`: one real GPU frame, offscreen.
//! - `identity <dir>`: the mark SVG and the accent proposal sheet.
//!
//! Exit codes match `cargo xtask`: 0 ok, 1 a check failed, 2 usage error.

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a dev tool reporting to its terminal; that output is its interface"
)]

mod bench;
mod identity;
mod lab;
mod params;
mod sfx;
mod sheets;
mod shot;

use std::path::PathBuf;
use std::process::ExitCode;

use glint_core::tokens::Tokens;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (tokens_path, rest) = split_tokens_flag(&args);
    let tokens = match tokens_path {
        Some(path) => match Tokens::load(&path) {
            Ok(tokens) => tokens,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(1);
            }
        },
        None => Tokens::builtin(),
    };
    match rest.as_slice() {
        [cmd] if cmd == "autoplay" => match lab::run(tokens, lab::Start::Autoplay) {
            Ok((_, report)) => {
                for line in report {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(1)
            }
        },
        [] => match lab::run(tokens, lab::Start::Lab) {
            Ok(_) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(1)
            }
        },
        [cmd, rest @ ..] if cmd == "bench" => {
            let seconds = rest.first().and_then(|s| s.parse().ok()).unwrap_or(10.0);
            match lab::run(
                tokens,
                lab::Start::Bench(std::time::Duration::from_secs_f64(seconds)),
            ) {
                Ok((Some(report), _)) => {
                    println!("{}", report.summary());
                    ExitCode::SUCCESS
                }
                Ok((None, _)) => {
                    eprintln!("bench closed before it finished");
                    ExitCode::from(1)
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::from(1)
                }
            }
        }
        [cmd, out] if cmd == "sfx" => sfx::run(&tokens, &PathBuf::from(out)),
        [cmd, dir] if cmd == "identity" => identity::run(&tokens, &PathBuf::from(dir)),
        [cmd, which, dir] if cmd == "sheet" => sheets::run(&tokens, which, &PathBuf::from(dir)),
        [cmd, name, t, out] if cmd == "shot" => {
            shot::run(&tokens, name, t, &PathBuf::from(out), None)
        }
        [cmd, name, t, out, size] if cmd == "shot" => {
            shot::run(&tokens, name, t, &PathBuf::from(out), Some(size))
        }
        _ => {
            eprintln!("usage: glint-lab sfx <out-dir> | sheet <name|all> <dir>  [--tokens <file>]");
            ExitCode::from(2)
        }
    }
}

/// Pulls `--tokens <file>` out of the arguments.
fn split_tokens_flag(args: &[String]) -> (Option<PathBuf>, Vec<String>) {
    let mut tokens = None;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--tokens" {
            tokens = iter.next().map(PathBuf::from);
        } else {
            rest.push(arg.clone());
        }
    }
    (tokens, rest)
}
