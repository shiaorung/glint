//! Where everything goes and what Windows is told, as plain values.

use std::path::{Path, PathBuf};

/// The window: what a person opens.
pub const APP_EXE: &str = "glint-app.exe";
/// The background service: capture, the buffer, the tray.
pub const SERVICE_EXE: &str = "glint-service.exe";
/// The command line (`glint doctor`, `glint status`).
pub const CLI_EXE: &str = "glint.exe";
/// The setup itself, kept beside them to uninstall.
pub const SETUP_EXE: &str = "glint-setup.exe";
/// The DirectX shader compiler. wgpu finds it beside the app and builds the window's
/// shaders with it in a third of the time Windows' own compiler takes, which held
/// every launch's first frame back. Without it, wgpu uses Windows' own.
pub const DXC_DLL: &str = "dxcompiler.dll";
/// FFmpeg's libraries, which decode the video Windows cannot (HEVC without the
/// Store's extension, say), each with the SHA-256 it must have: FFmpeg
/// 8.1.4-fc65253 with dav1d 1.5.5, built by `ffmpeg/build.sh` with only the
/// decoders and containers Glint reads, whose source [`FFMPEG_NOTICE`] names.
/// Without them, Windows' decoders alone read video.
pub const FFMPEG: [(&str, &str); 4] = [
    (
        "avutil-60.dll",
        "188886461278fbc5e3336231dd8f46b5f63d9aaf128ba596ea15f2e92bca3b24",
    ),
    (
        "avcodec-62.dll",
        "c485718e02824e508dd62307c79eb44522a576bcccfede2fecdb75bf7f848768",
    ),
    (
        "avformat-62.dll",
        "ca97bbec0f30b178d7530a30317c3136ba2977feca33f0e2aba270fb967ab7bd",
    ),
    (
        "swscale-9.dll",
        "87e5bbcf0a47ff86a9d8babb0302c832345389beb204f031eff4a9719b4595da",
    ),
];
/// FFmpeg's and dav1d's licenses, their sources, and how they were built.
pub const FFMPEG_NOTICE: &str = "FFmpeg.txt";
/// What the payload carries, in install order (the app last, as it starts the rest).
pub const SHIPPED: [&str; 9] = [
    FFMPEG[0].0,
    FFMPEG[1].0,
    FFMPEG[2].0,
    FFMPEG[3].0,
    FFMPEG_NOTICE,
    SERVICE_EXE,
    CLI_EXE,
    DXC_DLL,
    APP_EXE,
];
/// The icon the shortcut and Settings > Apps show, drawn by the setup.
pub const ICON: &str = "glint.ico";
/// Everything an install puts in its folder, in the order an uninstall takes it away:
/// what may still run first, so one that will not go stops it before the rest has.
/// The setup goes by itself, last of all, as it is what tries again.
pub const INSTALLED: [&str; 11] = [
    SERVICE_EXE,
    APP_EXE,
    CLI_EXE,
    FFMPEG[0].0,
    FFMPEG[1].0,
    FFMPEG[2].0,
    FFMPEG[3].0,
    FFMPEG_NOTICE,
    DXC_DLL,
    ICON,
    SETUP_EXE,
];

/// The folder under the user's programs folder (`%LOCALAPPDATA%\Programs`).
pub const FOLDER: &str = "Glint";
/// The Start menu shortcut's file name.
pub const SHORTCUT: &str = "Glint.lnk";
/// Settings > Apps reads installed programs from here (current user, no admin).
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Glint";
/// The service's hidden window, which takes WM_CLOSE to quit cleanly.
pub const SERVICE_WINDOW: &str = "GlintService";

/// What the setup was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Install or update, then open Glint unless `quiet`: then a service that was running
    /// runs again.
    Install {
        /// Do not open Glint afterwards.
        quiet: bool,
    },
    /// Remove Glint from `dir` (the usual folder when `None`).
    Uninstall {
        /// The install folder, when the copy in the temporary folder is running.
        dir: Option<PathBuf>,
    },
    /// Only check that the payload is whole (`cargo xtask package` runs this).
    Check,
}

/// The arguments: none, `--quiet`, `--check`, `--uninstall`, or
/// `--uninstall --dir <folder>`.
pub fn mode(args: &[String]) -> Result<Mode, String> {
    match args {
        [] => Ok(Mode::Install { quiet: false }),
        [q] if q == "--quiet" => Ok(Mode::Install { quiet: true }),
        [c] if c == "--check" => Ok(Mode::Check),
        [u] if u == "--uninstall" => Ok(Mode::Uninstall { dir: None }),
        [u, d, dir] if u == "--uninstall" && d == "--dir" => Ok(Mode::Uninstall {
            dir: Some(PathBuf::from(dir)),
        }),
        _ => Err("usage: glint-setup [--quiet | --check | --uninstall [--dir <folder>]]".into()),
    }
}

/// The install folder in the user's programs folder.
pub fn install_dir(programs: &Path) -> PathBuf {
    programs.join(FOLDER)
}

/// What Settings > Apps runs to uninstall: the kept setup, quoted.
pub fn uninstall_command(dir: &Path) -> String {
    format!("\"{}\" --uninstall", dir.join(SETUP_EXE).display())
}

/// A registry value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// REG_SZ.
    Text(String),
    /// REG_DWORD.
    Number(u32),
}

/// The uninstall entry's values: its name, version, folder, size and commands.
pub fn uninstall_values(dir: &Path, version: &str, bytes: u64) -> Vec<(&'static str, Value)> {
    let text = |s: String| Value::Text(s);
    vec![
        ("DisplayName", text(glint_ui::strings::APP_NAME.to_owned())),
        ("DisplayVersion", text(version.to_owned())),
        ("DisplayIcon", text(dir.join(ICON).display().to_string())),
        ("InstallLocation", text(dir.display().to_string())),
        ("UninstallString", text(uninstall_command(dir))),
        ("QuietUninstallString", text(uninstall_command(dir))),
        ("NoModify", Value::Number(1)),
        ("NoRepair", Value::Number(1)),
        (
            "EstimatedSize",
            Value::Number(u32::try_from(bytes.div_ceil(1024)).unwrap_or(u32::MAX)),
        ),
    ]
}

/// The name a replaced file moves aside to while it runs (a running program can be
/// renamed but not deleted): `<name>.old`, then `<name>.old1`, and on.
pub fn aside(name: &str, n: u32) -> String {
    if n == 0 {
        format!("{name}.old")
    } else {
        format!("{name}.old{n}")
    }
}

/// Of the names in the install folder, those an earlier install left behind: files
/// moved aside, and new copies never put in place.
pub fn leftovers<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let ours = |stem: &str| INSTALLED.contains(&stem);
    names
        .into_iter()
        .filter(|name| {
            if let Some(stem) = name.strip_suffix(".new") {
                return ours(stem);
            }
            name.rsplit_once(".old")
                .is_some_and(|(stem, n)| ours(stem) && n.chars().all(|c| c.is_ascii_digit()))
        })
        .map(str::to_owned)
        .collect()
}

/// Whether the program at `image` is `program` as installed in `dir`, also one an update
/// moved aside while it ran.
pub fn runs_as(image: &Path, dir: &Path, program: &str) -> bool {
    let lower = |path: &Path| path.display().to_string().to_lowercase();
    let (image, program) = (lower(image), lower(&dir.join(program)));
    image.strip_prefix(&program).is_some_and(|rest| {
        let aside = rest.strip_prefix(".old");
        rest.is_empty() || aside.is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
    })
}

/// Whether the Run entry `command` starts this install's service, so uninstalling
/// takes it away (another install's entry is left alone).
pub fn runs_from(command: &str, dir: &Path) -> bool {
    let service = dir.join(SERVICE_EXE).display().to_string().to_lowercase();
    command.trim().trim_matches('"').to_lowercase() == service
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn arguments_choose_what_to_do() {
        assert_eq!(mode(&args(&[])), Ok(Mode::Install { quiet: false }));
        assert_eq!(mode(&args(&["--quiet"])), Ok(Mode::Install { quiet: true }));
        assert_eq!(
            mode(&args(&["--uninstall"])),
            Ok(Mode::Uninstall { dir: None })
        );
        assert_eq!(
            mode(&args(&["--uninstall", "--dir", r"C:\G"])),
            Ok(Mode::Uninstall {
                dir: Some(PathBuf::from(r"C:\G"))
            })
        );
        assert_eq!(mode(&args(&["--check"])), Ok(Mode::Check));
        assert!(mode(&args(&["--dir", "x"])).is_err());
    }

    #[test]
    fn settings_apps_is_told_the_name_version_folder_and_how_to_uninstall() {
        let dir = Path::new(r"C:\Users\a b\AppData\Local\Programs\Glint");
        let values = uninstall_values(dir, "0.9.0", 31 * 1024 * 1024 + 1);
        let get = |k: &str| values.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
        assert_eq!(get("DisplayName"), Some(Value::Text("Glint".into())));
        assert_eq!(get("DisplayVersion"), Some(Value::Text("0.9.0".into())));
        assert_eq!(
            get("UninstallString"),
            Some(Value::Text(format!(
                "\"{}\" --uninstall",
                dir.join("glint-setup.exe").display()
            )))
        );
        assert_eq!(get("EstimatedSize"), Some(Value::Number(31 * 1024 + 1)));
    }

    #[test]
    fn only_our_own_leftovers_are_cleared() {
        let names = [
            "glint-app.exe",
            "glint-app.exe.old",
            "glint-service.exe.old3",
            "glint.exe.new",
            "glint-setup.exe.old",
            "notes.txt.old",
            "glint-app.exe.older",
            "mine.exe.new",
        ];
        assert_eq!(
            leftovers(names),
            [
                "glint-app.exe.old",
                "glint-service.exe.old3",
                "glint.exe.new",
                "glint-setup.exe.old"
            ]
        );
        assert_eq!(aside("glint.exe", 0), "glint.exe.old");
        assert_eq!(aside("glint.exe", 2), "glint.exe.old2");
    }

    /// What may be ended, so nothing but Glint's own, wherever it stands and whatever it
    /// is named.
    #[test]
    fn only_the_installed_program_counts_as_ours() {
        let dir = Path::new(r"C:\Users\me\AppData\Local\Programs\Glint");
        let ours = |image: &str| runs_as(Path::new(image), dir, APP_EXE);
        assert!(ours(
            r"C:\Users\me\AppData\Local\Programs\Glint\glint-app.exe"
        ));
        assert!(ours(
            r"c:\users\me\appdata\local\programs\glint\GLINT-APP.EXE"
        ));
        for n in [0, 1, 12] {
            assert!(ours(&dir.join(aside(APP_EXE, n)).display().to_string()));
        }
        for other in [
            r"C:\dev\glint\target\release\glint-app.exe",
            r"C:\Users\me\AppData\Local\Programs\Glint\sub\glint-app.exe",
            r"C:\Users\me\AppData\Local\Programs\Glint\glint-service.exe",
            r"C:\Users\me\AppData\Local\Programs\Glint\glint-app.exe.older",
            r"C:\Users\me\AppData\Local\Programs\Glint\game.exe",
            r"C:\Users\me\AppData\Local\Programs\Glint2\glint-app.exe",
            "glint-app.exe",
            "",
        ] {
            assert!(!ours(other), "{other}");
        }
    }

    #[test]
    fn the_run_entry_is_ours_only_when_it_starts_this_service() {
        let dir = Path::new(r"C:\P\Glint");
        assert!(runs_from(r#""C:\P\Glint\glint-service.exe""#, dir));
        assert!(runs_from(r#""c:\p\glint\GLINT-SERVICE.EXE""#, dir));
        assert!(!runs_from(
            r#""D:\src\glint\target\release\glint-service.exe""#,
            dir
        ));
    }
}
