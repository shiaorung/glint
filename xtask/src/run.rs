//! Running cargo and reporting outcomes with the documented exit codes.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// What an xtask command ended with. Each variant has one exit code.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Everything passed. Exit 0.
    Success,
    /// At least one step failed; details were already printed. Exit 1.
    Failed,
    /// The arguments were wrong. Exit 2.
    Usage(String),
    /// The command exists but its work lands in a later phase. Exit 3.
    NotImplemented {
        command: &'static str,
        arrives: &'static str,
    },
    /// A child process already reported; pass its exit code through.
    Forward(u8),
}

/// Prints what the outcome needs and converts it to the process exit code.
pub(crate) fn finish(outcome: Outcome) -> ExitCode {
    match outcome {
        Outcome::Success => ExitCode::SUCCESS,
        Outcome::Failed => ExitCode::from(1),
        Outcome::Usage(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
        Outcome::NotImplemented { command, arrives } => {
            eprintln!("xtask {command}: NOT IMPLEMENTED. Arrives in {arrives}.");
            ExitCode::from(3)
        }
        Outcome::Forward(code) => ExitCode::from(code),
    }
}

/// The workspace root, which every cargo invocation runs from.
pub(crate) fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Runs cargo with `args` from the workspace root, echoing the command so it can be
/// rerun by hand. Returns the exit code, or `None` if cargo could not start or was killed.
pub(crate) fn cargo(args: &[&str]) -> Option<i32> {
    cargo_env(args, &[])
}

/// [`cargo`] with environment variables set for that one run.
pub(crate) fn cargo_env(args: &[&str], env: &[(&str, &OsStr)]) -> Option<i32> {
    let vars: Vec<String> = env
        .iter()
        .map(|(k, v)| format!("{k}={} ", v.to_string_lossy()))
        .collect();
    println!("$ {}cargo {}", vars.concat(), args.join(" "));
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    match Command::new(cargo)
        .args(args)
        .envs(env.iter().copied())
        .current_dir(workspace_root())
        .status()
    {
        Ok(status) => status.code(),
        Err(error) => {
            eprintln!("could not start cargo: {error}");
            None
        }
    }
}

/// Whether the active toolchain has the standard library for `target`.
pub(crate) fn target_installed(target: &str) -> bool {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| OsString::from("rustc"));
    let Ok(output) = Command::new(rustc)
        .args(["--print", "sysroot"])
        .current_dir(workspace_root())
        .output()
    else {
        return false;
    };
    let sysroot = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Path::new(&sysroot)
        .join("lib")
        .join("rustlib")
        .join(target)
        .is_dir()
}

/// Whether an executable named `name` is on `PATH`.
pub(crate) fn on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let exts: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    std::env::split_paths(&path).any(|dir| {
        exts.iter()
            .any(|ext| dir.join(format!("{name}{ext}")).is_file())
    })
}
