//! Dev tool (Windows): moves a throwaway file to the Recycle
//! Bin through the service's own path (IFileOperation with the guard that refuses
//! deleting for good), and checks it left the disk. Not shipped.
//!
//! `recycle <folder>` writes `glint-recycle-check.txt` there and recycles it.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let Some(folder) = std::env::args().nth(1).map(std::path::PathBuf::from) else {
        println!("usage: recycle <folder>");
        return std::process::ExitCode::from(2);
    };
    let file = folder.join("glint-recycle-check.txt");
    if let Err(error) = std::fs::write(&file, b"A throwaway file from Glint's Recycle Bin check.") {
        println!("cannot write: {error}");
        return std::process::ExitCode::from(1);
    }
    let result = glint_service::win::recycle::recycle(std::slice::from_ref(&file));
    println!("recycle: {result:?}; still on disk: {}", file.exists());
    std::process::ExitCode::SUCCESS
}

#[cfg(not(windows))]
fn main() {}
