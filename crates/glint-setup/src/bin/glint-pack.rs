//! `glint-pack`: `cargo xtask package`'s helper, never shipped.
//!
//! - `glint-pack pack <payload>`: packs the shipped programs found beside it (the
//!   release folder) into one block and compresses it to `<payload>`.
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

#[cfg(windows)]
fn pack(here: &std::path::Path, out: &std::path::Path) -> Result<String, String> {
    use glint_setup::payload::{File, pack};
    use glint_setup::plan::{DXC_DLL, SHIPPED};
    let mut files = Vec::new();
    for name in SHIPPED {
        let path = if name == DXC_DLL {
            dxc()?
        } else {
            here.join(name)
        };
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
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
