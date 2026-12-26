//! `glint-pack`: `cargo xtask package`'s helper, never shipped.
//!
//! - `glint-pack pack <payload>`: packs the shipped programs found beside it (the
//!   release folder), the shader compiler and FFmpeg's pinned libraries into one
//!   block and compresses it to `<payload>`.
//! - `glint-pack finish <setup>`: copies the setup built beside it (now carrying the
//!   payload) to `<setup>`.
//! - `glint-pack icon <file>`: writes the icon the setup installs, to look at.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(done) => {
            // A dev tool's report goes to its terminal, as cargo's does.
            #[expect(clippy::print_stdout, reason = "the tool's one line of output")]
            {
                println!("{done}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            #[expect(clippy::print_stderr, reason = "the tool's one line of output")]
            {
                eprintln!("glint-pack: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<String, String> {
    let here = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .map(std::path::Path::to_path_buf)
        .ok_or("no folder")?;
    match args {
        [cmd, out] if cmd == "pack" => pack(&here, std::path::Path::new(out)),
        [cmd, out] if cmd == "finish" => {
            let setup = here.join(format!("glint-setup{}", std::env::consts::EXE_SUFFIX));
            let bytes = std::fs::read(&setup).map_err(|e| format!("{}: {e}", setup.display()))?;
            starts_anywhere("glint-setup", &bytes)?;
            std::fs::copy(&setup, out).map_err(|e| format!("{}: {e}", setup.display()))?;
            Ok(out.clone())
        }
        [cmd, out] if cmd == "icon" => {
            let icon = glint_setup::icon::glint_ico();
            glint_core::fsx::atomic_write(std::path::Path::new(out), &icon)
                .map_err(|e| e.to_string())?;
            Ok(format!("{out}: {} bytes", icon.len()))
        }
        _ => Err("usage: glint-pack pack <payload> | finish <setup> | icon <file>".into()),
    }
}

/// Refuses a program or library that a freshly installed Windows cannot start.
fn starts_anywhere(name: &str, bytes: &[u8]) -> Result<(), String> {
    let needs = glint_setup::imports::at_start(bytes).ok_or(format!("{name}: no program"))?;
    match needs
        .iter()
        .find(|dll| glint_setup::imports::is_missing_somewhere(dll))
    {
        Some(dll) => Err(format!(
            "{name} needs {dll} to start, which not every Windows has"
        )),
        None => Ok(()),
    }
}

#[cfg(windows)]
fn pack(here: &std::path::Path, out: &std::path::Path) -> Result<String, String> {
    use glint_setup::payload::{File, pack};
    use glint_setup::plan::{DXC_DLL, FFMPEG, FFMPEG_NOTICE, SHIPPED};
    let mut files = Vec::new();
    for name in SHIPPED {
        let bytes = if name == FFMPEG_NOTICE {
            NOTICE.to_vec()
        } else {
            let pinned = FFMPEG
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, hash)| *hash);
            let path = match pinned {
                Some(_) => ffmpeg()?.join(name),
                None if name == DXC_DLL => dxc()?,
                None => here.join(name),
            };
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            starts_anywhere(name, &bytes)?;
            if let Some(hash) = pinned {
                let got = glint_setup::win::sha256(&bytes)?;
                if got != hash {
                    return Err(format!(
                        "{} is not the pinned build: SHA-256 {got}, not {hash}",
                        path.display()
                    ));
                }
            }
            bytes
        };
        files.push(File {
            name: name.to_owned(),
            bytes,
        });
    }
    let block = pack(&files);
    let small = glint_setup::win::compress(&block)?;
    // What the setup will see: it must come back exactly.
    let back = glint_setup::win::decompress(&small)?;
    if glint_setup::payload::unpack(&back).as_ref() != Ok(&files) {
        return Err("the packed payload does not unpack to the programs".into());
    }
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    glint_core::fsx::atomic_write(out, &small).map_err(|e| e.to_string())?;
    Ok(format!(
        "{}: {} programs, {} MB packed to {} MB",
        out.display(),
        files.len(),
        block.len() / 1_000_000,
        small.len() / 1_000_000
    ))
}

/// FFmpeg's license and the source it names, shipped beside its libraries.
#[cfg(windows)]
const NOTICE: &[u8] = include_bytes!("../../ffmpeg/FFmpeg.txt");

/// The folder of FFmpeg's libraries to ship: `GLINT_FFMPEG`, the `bin` folder
/// `ffmpeg/build.sh` made.
#[cfg(windows)]
fn ffmpeg() -> Result<std::path::PathBuf, String> {
    std::env::var_os("GLINT_FFMPEG")
        .map(Into::into)
        .ok_or_else(|| {
            "set GLINT_FFMPEG to the bin folder crates/glint-setup/ffmpeg/build.sh made".to_owned()
        })
}

/// The shader compiler to ship: `GLINT_DXC`, else the Windows SDK's
/// redistributable copy, which Microsoft lets programs carry.
#[cfg(windows)]
fn dxc() -> Result<std::path::PathBuf, String> {
    if let Some(path) = std::env::var_os("GLINT_DXC") {
        return Ok(path.into());
    }
    let kits = std::env::var_os("ProgramFiles(x86)")
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
        .join(r"Windows Kits\10\Redist\D3D\x64\dxcompiler.dll");
    if kits.is_file() {
        Ok(kits)
    } else {
        Err(format!(
            "{} not found: install the Windows SDK, or set GLINT_DXC to dxcompiler.dll",
            kits.display()
        ))
    }
}

#[cfg(not(windows))]
fn pack(_here: &std::path::Path, _out: &std::path::Path) -> Result<String, String> {
    Err("the payload is packed on Windows".into())
}
