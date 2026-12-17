//! The shell's side of game identity: it reads what installed each
//! game (the Steam and Epic manifests, Windows' Uninstall rows and game list), finds
//! the executable, reads its version strings and its icon, and lets
//! [`glint_core::identity`] choose the name. On a worker thread, one batch at a
//! time; never a frame's work.
//!
//! Each game is looked up once: the answers are kept in `<data_dir>\games`, a names
//! file with a version (rebuilt when it differs) and one PNG per icon, every file
//! written atomically. Only reads elsewhere: no clip, folder or setting is touched.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![cfg_attr(
    windows,
    expect(unsafe_code, reason = "FFI module: each block states its invariant")
)]

use std::path::{Path, PathBuf};

use glint_core::identity::{self, Evidence, Found, Install, Resolved, Version};
use glint_ui::scene::Picture;
use serde::{Deserialize, Serialize};

use crate::identities::{Identity, Pair};

/// Bumped when what is kept changes; an older names file is rebuilt. 2: a game in
/// an engine's folder is named by its executable, so the answers kept
/// with the engine's name are asked again.
const VERSION: u32 = 2;

/// The icon's side, px: a 28 px heading at 225 %.
pub const ICON_PX: u32 = 64;

/// How many folder entries one game's search reads at most, over every install it
/// looks in: a game found nowhere costs this once.
const SEARCH_BUDGET: usize = 100_000;

/// Where the answers are kept.
pub fn dir() -> PathBuf {
    glint_core::paths::data_dir().join("games")
}

/// The names file.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Names {
    version: u32,
    games: Vec<Kept>,
}

/// One game as kept.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Kept {
    game: String,
    exe: String,
    name: String,
    evidence: Evidence,
    /// Its icon's file in the folder, if it has one.
    icon: Option<String>,
}

/// What this machine says about its installed programs, read once per batch.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// Steam's and Epic's games and Windows' Uninstall rows.
    pub installs: Vec<Install>,
    /// Windows' game list: full paths of the executables it knows as games.
    pub listed: Vec<String>,
}

/// One game looked up.
#[derive(Clone, Debug)]
pub struct Looked {
    /// Its name and why.
    pub resolved: Resolved,
    /// Where its executable was found, and its version strings.
    pub found: Found,
    /// Its icon, when one was found.
    pub icon: Option<Icon>,
}

/// An icon's pixels: premultiplied BGRA rows, and the file it came from.
#[derive(Clone, Debug)]
pub struct Icon {
    /// Width, px.
    pub width: u32,
    /// Height, px.
    pub height: u32,
    /// The pixels.
    pub bgra: Vec<u8>,
    /// The file it was read from.
    pub from: String,
}

/// One batch at a time: a second waits, then finds the first's answers kept.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Resolves `pairs` on a worker thread, handing each to `send` as it is known.
pub fn spawn(pairs: Vec<Pair>, mut send: impl FnMut(Identity) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("glint-games".into())
        .spawn(move || {
            let _one = ONE_AT_A_TIME
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            identify(&dir(), &pairs, &mut send, gather);
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "games not looked up");
    }
}

/// Resolves `pairs`: each kept in `dir` from there, the rest looked up with the
/// facts `gather` reads (once, and only when one is needed), then kept.
pub fn identify(dir: &Path, pairs: &[Pair], send: &mut dyn FnMut(Identity), gather: fn() -> Facts) {
    let mut names = read_names(dir);
    let mut facts: Option<Facts> = None;
    let mut added = false;
    for (game, exe) in pairs {
        let kept = names
            .games
            .iter()
            .find(|k| &k.game == game && &k.exe == exe)
            .cloned();
        let kept = if let Some(kept) = kept {
            kept
        } else {
            let looked = look_up(facts.get_or_insert_with(gather), game, exe);
            let icon = looked
                .icon
                .as_ref()
                .and_then(|icon| write_icon(dir, game, exe, icon));
            tracing::info!(
                %game, %exe, name = %looked.resolved.name,
                evidence = ?looked.resolved.evidence, icon = icon.is_some(), "game identified"
            );
            let kept = Kept {
                game: game.clone(),
                exe: exe.clone(),
                name: looked.resolved.name,
                evidence: looked.resolved.evidence,
                icon,
            };
            names.games.push(kept.clone());
            added = true;
            kept
        };
        send(identity_of(dir, kept));
    }
    if added && let Err(error) = write_names(dir, &names) {
        tracing::warn!(%error, "game names not kept");
    }
}

/// Looks one game up in `facts`: where its executable is, what it says of itself,
/// the name chosen, and its icon.
pub fn look_up(facts: &Facts, game: &str, exe: &str) -> Looked {
    let path = locate(facts, game, exe);
    let version = path.as_deref().and_then(version_of);
    let found = Found {
        path: path.unwrap_or_default(),
        version,
    };
    let resolved = identity::resolve(game, exe, &facts.installs, &found);
    let icon = identity::icon_files(&resolved, &facts.installs, &found)
        .iter()
        .find_map(|file| icon_of(file, ICON_PX));
    Looked {
        resolved,
        found,
        icon,
    }
}

/// Where `exe` is: a path an install or Windows' list names, else the first found
/// searching the likely installs' folders, within [`SEARCH_BUDGET`].
fn locate(facts: &Facts, game: &str, exe: &str) -> Option<String> {
    if exe.trim().is_empty() {
        return None;
    }
    if let Some(named) = identity::named_paths(game, exe, &facts.installs, &facts.listed)
        .into_iter()
        .find(|p| Path::new(p).is_file())
    {
        return Some(named);
    }
    let mut budget = SEARCH_BUDGET;
    identity::search_order(game, exe, &facts.installs)
        .into_iter()
        .filter_map(|i| facts.installs.get(i))
        .find_map(|install| search(Path::new(&install.folder), exe, &mut budget))
}

/// The first file named `exe` (any case) in `folder` or up to
/// [`identity::DEPTH`] folders below, shallowest first. Links are not followed.
fn search(folder: &Path, exe: &str, budget: &mut usize) -> Option<String> {
    let mut level = vec![folder.to_path_buf()];
    for depth in 0..=identity::DEPTH {
        let mut next = Vec::new();
        for dir in &level {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if *budget == 0 {
                    return None;
                }
                *budget -= 1;
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_file()
                    && entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(exe)
                {
                    return Some(entry.path().to_string_lossy().into_owned());
                }
                if kind.is_dir() && depth < identity::DEPTH {
                    next.push(entry.path());
                }
            }
        }
        level = next;
    }
    None
}

/// The names file in `dir`; an empty one when it is missing, unreadable or of
/// another version.
fn read_names(dir: &Path) -> Names {
    std::fs::read(dir.join("names.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Names>(&bytes).ok())
        .filter(|names| names.version == VERSION)
        .unwrap_or_default()
}

/// Writes the names file atomically.
fn write_names(dir: &Path, names: &Names) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec_pretty(&Names {
        version: VERSION,
        games: names.games.clone(),
    })
    .map_err(std::io::Error::other)?;
    glint_core::fsx::atomic_write(&dir.join("names.json"), &bytes)
}

/// The icon's file name for a game: a hash of its name and executable.
fn icon_file(game: &str, exe: &str) -> String {
    let hash = game
        .bytes()
        .chain([0])
        .chain(exe.to_lowercase().bytes())
        .fold(0xCBF2_9CE4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
        });
    format!("{hash:016x}.png")
}

/// Writes an icon as a PNG atomically, and says its file name.
fn write_icon(dir: &Path, game: &str, exe: &str, icon: &Icon) -> Option<String> {
    let mut rgba = icon.bgra.clone();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let png = tiny_skia::IntSize::from_wh(icon.width, icon.height)
        .and_then(|size| tiny_skia::Pixmap::from_vec(rgba, size))?
        .encode_png()
        .ok()?;
    let file = icon_file(game, exe);
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| glint_core::fsx::atomic_write(&dir.join(&file), &png));
    match written {
        Ok(()) => Some(file),
        Err(error) => {
            tracing::warn!(%error, %game, "game icon not kept");
            None
        }
    }
}

/// A kept game as the app takes it, its icon read from its file.
fn identity_of(dir: &Path, kept: Kept) -> Identity {
    let icon = kept.icon.as_ref().and_then(|file| {
        let bytes = std::fs::read(dir.join(file)).ok()?;
        Picture::from_png(&bytes, &format!("game-icon/{file}"))
    });
    Identity {
        game: kept.game,
        exe: kept.exe,
        name: kept.name,
        evidence: kept.evidence,
        icon,
    }
}

/// Premultiplies straight-alpha pixels in place, and makes a picture with no alpha
/// at all (an old icon) opaque. Pixels already premultiplied are left as they are.
fn premultiply(bgra: &mut [u8]) {
    let pixels = bgra.as_chunks_mut::<4>().0;
    if pixels.iter().all(|p| p[3] == 0) && pixels.iter().any(|p| p[..3] != [0, 0, 0]) {
        for p in pixels.iter_mut() {
            p[3] = 255;
        }
        return;
    }
    let straight = pixels.iter().any(|p| p[0].max(p[1]).max(p[2]) > p[3]);
    if straight {
        for p in pixels.iter_mut() {
            let a = u16::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

#[cfg(windows)]
pub use win::{gather, icon_of, version_of};

/// Reads nothing off Windows: every game keeps its own name.
#[cfg(not(windows))]
pub fn gather() -> Facts {
    Facts::default()
}

/// No version strings off Windows.
#[cfg(not(windows))]
pub fn version_of(_path: &str) -> Option<Version> {
    None
}

/// No icons off Windows.
#[cfg(not(windows))]
pub fn icon_of(_file: &str, _px: u32) -> Option<Icon> {
    None
}

/// The Windows reads: registry, manifests, version resources and the shell's icons.
#[cfg(windows)]
mod win {
    use super::{Facts, Icon, Version, premultiply};
    use glint_core::identity::{self, Install};
    use glint_service::win::detect::{registry_text as text, subkeys};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDIBits, GetObjectW, HBITMAP,
    };
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use windows::Win32::UI::Shell::{
        ExtractIconExW, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
    };
    use windows::core::{HSTRING, PCWSTR};

    /// The Uninstall keys: the machine's (64- and 32-bit) and the user's.
    const UNINSTALL: [(HKEY, &str); 3] = [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];

    /// Everything this machine says about its installed games.
    pub fn gather() -> Facts {
        let mut installs = steam();
        installs.extend(epic());
        installs.extend(uninstall());
        Facts {
            installs,
            listed: glint_service::win::detect::windows_game_list(),
        }
    }

    /// Steam's games, from each library's app manifests.
    fn steam() -> Vec<Install> {
        let Some(root) =
            text(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath").or_else(|| {
                text(
                    HKEY_LOCAL_MACHINE,
                    r"SOFTWARE\WOW6432Node\Valve\Steam",
                    "InstallPath",
                )
            })
        else {
            return Vec::new();
        };
        let root = std::path::PathBuf::from(root);
        let listed = ["steamapps", "config"]
            .iter()
            .find_map(|dir| std::fs::read_to_string(root.join(dir).join("libraryfolders.vdf")).ok())
            .map(|text| identity::steam_libraries(&text))
            .unwrap_or_default();
        let mut libraries = vec![root.to_string_lossy().into_owned()];
        libraries.extend(listed);
        libraries.sort_by_key(|l| l.replace('/', "\\").to_lowercase());
        libraries.dedup_by_key(|l| l.replace('/', "\\").to_lowercase());
        let mut out = Vec::new();
        for library in libraries {
            let Ok(entries) = std::fs::read_dir(std::path::Path::new(&library).join("steamapps"))
            else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if name.starts_with("appmanifest_")
                    && name.ends_with(".acf")
                    && let Ok(text) = std::fs::read_to_string(entry.path())
                    && let Some(app) = identity::steam_app(&text, &library)
                {
                    out.push(app);
                }
            }
        }
        out
    }

    /// Epic's games, from the launcher's manifests.
    fn epic() -> Vec<Install> {
        let data = std::env::var_os("ProgramData").map_or_else(
            || std::path::PathBuf::from(r"C:\ProgramData"),
            std::path::PathBuf::from,
        );
        let Ok(entries) = std::fs::read_dir(data.join(r"Epic\EpicGamesLauncher\Data\Manifests"))
        else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .to_lowercase()
                    .ends_with(".item")
            })
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .filter_map(|text| identity::epic_item(text.trim_start_matches('\u{feff}')))
            .collect()
    }

    /// Windows' Uninstall rows.
    fn uninstall() -> Vec<Install> {
        let mut out = Vec::new();
        for (root, path) in UNINSTALL {
            for child in subkeys(root, path) {
                let key = format!(r"{path}\{child}");
                let value = |name| text(root, &key, name).unwrap_or_default();
                if let Some(row) = identity::uninstall_row(
                    &value("DisplayName"),
                    &value("InstallLocation"),
                    &value("DisplayIcon"),
                ) {
                    out.push(row);
                }
            }
        }
        out
    }

    /// An executable's product name and description.
    pub fn version_of(path: &str) -> Option<Version> {
        use glint_service::win::detect::version_string;
        let product = version_string(path, "ProductName");
        let description = version_string(path, "FileDescription");
        (product.is_some() || description.is_some()).then(|| Version {
            product: product.unwrap_or_default(),
            description: description.unwrap_or_default(),
        })
    }

    /// A file's own icon, `px` square, as the shell draws it: `None` for a file
    /// with no icon of its own (the shell would show the generic program icon).
    pub fn icon_of(file: &str, px: u32) -> Option<Icon> {
        if !std::path::Path::new(file).is_file() {
            return None;
        }
        let wide = HSTRING::from(file);
        // SAFETY: a terminated path; -1 with no output asks only how many icons the
        // file holds.
        let count = unsafe { ExtractIconExW(PCWSTR(wide.as_ptr()), -1, None, None, 0) };
        if count == 0 {
            return None;
        }
        // Declared first, so it is left after the shell's objects are released.
        let _apartment = Apartment::join();
        // SAFETY: a terminated path, no bind context; the item is released on drop.
        let factory: IShellItemImageFactory =
            unsafe { SHCreateItemFromParsingName(&wide, None) }.ok()?;
        let side = i32::try_from(px).ok()?;
        // SAFETY: asks for the icon alone, at most `px` square; the bitmap is ours
        // and deleted below.
        let bitmap =
            unsafe { factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY) }.ok()?;
        let pixels = read_bitmap(bitmap);
        // SAFETY: deletes the bitmap GetImage made, once.
        let _ = unsafe { DeleteObject(bitmap.into()) };
        let (width, height, mut bgra) = pixels?;
        premultiply(&mut bgra);
        Some(Icon {
            width,
            height,
            bgra,
            from: file.to_owned(),
        })
    }

    /// This thread's place in a COM apartment, for the shell's objects: joined for
    /// one icon, left when dropped.
    struct Apartment(bool);

    impl Apartment {
        fn join() -> Self {
            // SAFETY: joins this thread to a single-threaded apartment. A thread
            // already in one stays there (S_FALSE, still counted); one in another
            // kind fails, and is not left either.
            Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
        }
    }

    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: balances the CoInitializeEx that succeeded in `join`.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// A bitmap's pixels as top-down 32-bit BGRA.
    fn read_bitmap(bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
        let mut info = BITMAP::default();
        // SAFETY: fills `info`, whose size is passed, from a live bitmap.
        let got = unsafe {
            GetObjectW(
                bitmap.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&raw mut info).cast()),
            )
        };
        if got == 0 || info.bmWidth <= 0 || info.bmHeight == 0 {
            return None;
        }
        let (width, height) = (info.bmWidth, info.bmHeight.abs());
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        // SAFETY: a memory DC for GetDIBits, deleted below.
        let dc = unsafe { CreateCompatibleDC(None) };
        // SAFETY: `bgra` holds `height` top-down rows of `width` 32-bit pixels, as
        // the header asks; the bitmap is not selected into any DC.
        let rows = unsafe {
            GetDIBits(
                dc,
                bitmap,
                0,
                height as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut header,
                DIB_RGB_COLORS,
            )
        };
        // SAFETY: deletes the DC made above, once.
        let _ = unsafe { DeleteDC(dc) };
        (rows == height).then_some((width as u32, height as u32, bgra))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::identity::Source;

    fn no_facts() -> Facts {
        Facts::default()
    }

    fn never() -> Facts {
        unreachable!("kept answers need no facts")
    }

    fn pairs() -> Vec<Pair> {
        vec![
            ("left4dead2".into(), "left4dead2.exe".into()),
            ("Zyxwv Quest".into(), "zyxwv.exe".into()),
        ]
    }

    #[test]
    fn games_are_looked_up_once_then_read_back() {
        let dir = tempfile::tempdir().expect("dir");
        let mut got = Vec::new();
        identify(dir.path(), &pairs(), &mut |i| got.push(i), no_facts);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "left4dead2");
        assert_eq!(got[0].evidence, Evidence::Raw);
        assert!(dir.path().join("names.json").is_file());
        // Read back without gathering anything.
        let mut again = Vec::new();
        identify(dir.path(), &pairs(), &mut |i| again.push(i), never);
        assert_eq!(again, got);
    }

    #[test]
    fn another_version_of_the_names_file_is_rebuilt() {
        let dir = tempfile::tempdir().expect("dir");
        let old = r#"{"version":0,"games":[{"game":"left4dead2","exe":"left4dead2.exe",
            "name":"Wrong","evidence":"raw","icon":null}]}"#;
        std::fs::write(dir.path().join("names.json"), old).expect("written");
        let mut got = Vec::new();
        identify(dir.path(), &pairs()[..1], &mut |i| got.push(i), no_facts);
        assert_eq!(got[0].name, "left4dead2");
        // Version 1 kept an engine's folder under the engine's name: its
        // games are named again, by their executables.
        let engine: Pair = (
            "Unreal Engine".into(),
            "ShooterGame-Win64-Shipping.exe".into(),
        );
        let v1 = r#"{"version":1,"games":[{"game":"Unreal Engine",
            "exe":"ShooterGame-Win64-Shipping.exe","name":"Unreal Engine",
            "evidence":"raw","icon":null}]}"#;
        std::fs::write(dir.path().join("names.json"), v1).expect("written");
        got.clear();
        identify(
            dir.path(),
            std::slice::from_ref(&engine),
            &mut |i| got.push(i),
            no_facts,
        );
        assert_eq!(got[0].name, "ShooterGame-Win64-Shipping");
        got.clear();
        identify(dir.path(), &[engine], &mut |i| got.push(i), never);
        assert_eq!(got[0].name, "ShooterGame-Win64-Shipping", "kept");
        std::fs::write(dir.path().join("names.json"), b"junk").expect("written");
        got.clear();
        identify(dir.path(), &pairs()[..1], &mut |i| got.push(i), no_facts);
        assert_eq!(got[0].name, "left4dead2");
    }

    #[test]
    fn an_icon_is_kept_as_a_png_and_read_back_the_same() {
        let dir = tempfile::tempdir().expect("dir");
        let icon = Icon {
            width: 2,
            height: 1,
            bgra: vec![0, 0, 255, 255, 64, 32, 16, 128],
            from: String::new(),
        };
        let file = write_icon(dir.path(), "G", "g.exe", &icon).expect("written");
        let kept = Kept {
            game: "G".into(),
            exe: "g.exe".into(),
            name: "Gee".into(),
            evidence: Evidence::Install(Source::Epic),
            icon: Some(file),
        };
        let picture = identity_of(dir.path(), kept).icon.expect("read back");
        assert_eq!((picture.width, picture.height), (2, 1));
        assert_eq!(&picture.bgra[..4], &[0, 0, 255, 255]);
        let half = &picture.bgra[4..];
        assert!(half[3] == 128 && half[0].abs_diff(64) <= 1, "{half:?}");
    }

    #[test]
    fn icons_are_premultiplied_once_and_old_ones_made_opaque() {
        let mut straight = vec![255, 255, 255, 128];
        premultiply(&mut straight);
        assert_eq!(straight, vec![128, 128, 128, 128]);
        let mut already = straight.clone();
        premultiply(&mut already);
        assert_eq!(already, straight);
        let mut old = vec![10, 20, 30, 0, 0, 0, 0, 0];
        premultiply(&mut old);
        assert_eq!(old, vec![10, 20, 30, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn a_search_stops_at_its_depth_and_its_budget() {
        let dir = tempfile::tempdir().expect("dir");
        let deep = dir.path().join("a/b/c/d/e");
        std::fs::create_dir_all(&deep).expect("dirs");
        std::fs::write(deep.join("Game.EXE"), b"").expect("written");
        let mut budget = 1000;
        assert!(search(dir.path(), "game.exe", &mut budget).is_some());
        std::fs::create_dir_all(deep.join("f")).expect("dirs");
        std::fs::write(deep.join("f").join("other.exe"), b"").expect("written");
        assert_eq!(
            search(dir.path(), "other.exe", &mut budget),
            None,
            "too deep"
        );
        let mut none = 3;
        assert_eq!(
            search(dir.path(), "game.exe", &mut none),
            None,
            "out of budget"
        );
    }
}
