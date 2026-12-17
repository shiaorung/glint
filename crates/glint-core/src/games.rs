//! Which focused window counts as a game. Platform code gathers
//! facts about the foreground window with plain OS queries (no injection, no hooks);
//! the decision and the lists it uses live here, so they are testable anywhere.
//!
//! The user's lists on the Games page always win. Then come what is known by
//! name or folder (never games: Glint, Windows' own surfaces, clipping and
//! streaming tools, launchers, chat, browsers, players, editors; always games: a
//! few titles known by name, emulators in full screen). Anything else counts only
//! on evidence: installed in a game library, started by a game launcher, on
//! Windows' own game list, in exclusive full screen, or busy rendering on the GPU.

use crate::config::Games;

/// What the desktop is called when it is captured because no game runs:
/// its clips' folder and its name in the status.
pub const DESKTOP: &str = "Desktop";

/// Programs that are never games, by executable name (case-insensitive): Windows'
/// own surfaces, browsers, launchers and stores, clipping, capture and streaming
/// tools and their overlays, chat, players, editors, terminals and office apps.
pub const NOT_GAMES: &[&str] = &[
    // Windows' own surfaces and tools.
    "explorer.exe",
    "searchhost.exe",
    "searchapp.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "textinputhost.exe",
    "lockapp.exe",
    "logonui.exe",
    "applicationframehost.exe",
    "systemsettings.exe",
    "taskmgr.exe",
    "dwm.exe",
    "widgets.exe",
    "phoneexperiencehost.exe",
    "magnify.exe",
    "osk.exe",
    "rundll32.exe",
    "dllhost.exe",
    "mmc.exe",
    "msedgewebview2.exe",
    "quickassist.exe",
    "mstsc.exe",
    "msrdc.exe",
    "vmconnect.exe",
    // Screenshots and screen clipping.
    "snippingtool.exe",
    "screenclippinghost.exe",
    "screensketch.exe",
    "sharex.exe",
    "lightshot.exe",
    "greenshot.exe",
    "flameshot.exe",
    "gyazowin.exe",
    "snagit32.exe",
    "snagiteditor.exe",
    "screentogif.exe",
    // Clipping, capture, streaming and their overlays.
    "obs.exe",
    "obs32.exe",
    "obs64.exe",
    "streamlabs obs.exe",
    "streamlabs desktop.exe",
    "xsplit.core.exe",
    "nvidia app.exe",
    "nvidia overlay.exe",
    "nvidia share.exe",
    "nvidia geforce experience.exe",
    "nvidia broadcast.exe",
    "nvcontainer.exe",
    "nvsphelper64.exe",
    "radeonsoftware.exe",
    "amdrsserv.exe",
    "amdrssrcext.exe",
    "amdow.exe",
    "cncmd.exe",
    "medal.exe",
    "medalencoder.exe",
    "overwolf.exe",
    "overwolfbrowser.exe",
    "overwolfhelper.exe",
    "overwolfhelper64.exe",
    "overwolflauncher.exe",
    "outplayed.exe",
    "gamebar.exe",
    "gamebarftserver.exe",
    "gamebarpresencewriter.exe",
    "bdcam.exe",
    "fraps.exe",
    "dxtory.exe",
    "losslessscaling.exe",
    "streamdeck.exe",
    "prismlivestudio.exe",
    "meld studio.exe",
    "vmix.exe",
    "vmix64.exe",
    "loom.exe",
    "blitz.exe",
    "razercortex.exe",
    "intelgraphicssoftware.exe",
    "arccontrol.exe",
    "powder.exe",
    "allstar.exe",
    // Launchers and stores, their helpers and overlays.
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
    "steamerrorreporter.exe",
    "gameoverlayui.exe",
    "gameoverlayui64.exe",
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "unrealcefsubprocess.exe",
    "eosoverlayrenderer-win64-shipping.exe",
    "eosoverlayrenderer-win32-shipping.exe",
    "battle.net.exe",
    "eadesktop.exe",
    "eabackgroundservice.exe",
    "ealauncher.exe",
    "origin.exe",
    "originwebhelperservice.exe",
    "galaxyclient.exe",
    "galaxyclient helper.exe",
    "ubisoftconnect.exe",
    "upc.exe",
    "uplaywebcore.exe",
    "ubisoftgamelauncher.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "riotclientuxrender.exe",
    "leagueclient.exe",
    "leagueclientux.exe",
    "leagueclientuxrender.exe",
    "xboxpcapp.exe",
    "xboxapp.exe",
    "gamelaunchhelper.exe",
    "amazon games ui.exe",
    "itch.exe",
    "heroic.exe",
    "playnite.desktopapp.exe",
    "playnite.fullscreenapp.exe",
    "launcher.exe",
    "paradox launcher.exe",
    "bethesdanetlauncher.exe",
    "socialclubhelper.exe",
    "launcherpatcher.exe",
    "2klauncher.exe",
    "redprelauncher.exe",
    "minecraftlauncher.exe",
    "prismlauncher.exe",
    "multimc.exe",
    "modrinth app.exe",
    "curseforge.exe",
    "lunar client.exe",
    "badlion client.exe",
    "robloxplayerlauncher.exe",
    "robloxstudiobeta.exe",
    "robloxstudiolauncherbeta.exe",
    "hoyoplay.exe",
    "launchbox.exe",
    "bigbox.exe",
    "emulationstation.exe",
    "pegasus-fe.exe",
    // Installers, anti-cheat bootstraps and crash reporters shipped with games.
    "start_protected_game.exe",
    "easyanticheat_setup.exe",
    "easyanticheat_eos_setup.exe",
    "beservice.exe",
    "beservice_x64.exe",
    "vc_redist.x64.exe",
    "vc_redist.x86.exe",
    "dxsetup.exe",
    "dxwebsetup.exe",
    "unins000.exe",
    "unitycrashhandler32.exe",
    "unitycrashhandler64.exe",
    "crashreportclient.exe",
    "crashpad_handler.exe",
    "crashreporter.exe",
    "bssndrpt.exe",
    "bssndrpt64.exe",
    "blizzarderror.exe",
    // VR runtimes and live wallpapers.
    "vrmonitor.exe",
    "vrserver.exe",
    "vrcompositor.exe",
    "vrdashboard.exe",
    "vrwebhelper.exe",
    "vrstartup.exe",
    "oculusclient.exe",
    "oculusdash.exe",
    "wallpaper32.exe",
    "wallpaper64.exe",
    "webwallpaper32.exe",
    "lively.exe",
    "rainmeter.exe",
    // Browsers.
    "chrome.exe",
    "chromium.exe",
    "msedge.exe",
    "firefox.exe",
    "librewolf.exe",
    "waterfox.exe",
    "floorp.exe",
    "brave.exe",
    "opera.exe",
    "opera_gx.exe",
    "vivaldi.exe",
    "arc.exe",
    "zen.exe",
    "thorium.exe",
    "iexplore.exe",
    "palemoon.exe",
    "whale.exe",
    "360chrome.exe",
    "360se.exe",
    "duckduckgo.exe",
    // Chat and calls.
    "discord.exe",
    "discordptb.exe",
    "discordcanary.exe",
    "vesktop.exe",
    "legcord.exe",
    "teams.exe",
    "ms-teams.exe",
    "zoom.exe",
    "slack.exe",
    "telegram.exe",
    "whatsapp.exe",
    "signal.exe",
    "skype.exe",
    "element.exe",
    "guilded.exe",
    "teamspeak.exe",
    "ts3client_win64.exe",
    "mumble.exe",
    "messenger.exe",
    // Video and music.
    "vlc.exe",
    "mpv.exe",
    "mpvnet.exe",
    "mpc-hc.exe",
    "mpc-hc64.exe",
    "mpc-be.exe",
    "mpc-be64.exe",
    "potplayer.exe",
    "potplayer64.exe",
    "potplayermini.exe",
    "potplayermini64.exe",
    "kmplayer.exe",
    "kmplayer64x.exe",
    "smplayer.exe",
    "kodi.exe",
    "plex.exe",
    "plex htpc.exe",
    "jellyfinmediaplayer.exe",
    "stremio.exe",
    "stremio-shell-ng.exe",
    "stremio-runtime.exe",
    "wmplayer.exe",
    "music.ui.exe",
    "video.ui.exe",
    "microsoft.media.player.exe",
    "spotify.exe",
    "itunes.exe",
    "applemusic.exe",
    "foobar2000.exe",
    "musicbee.exe",
    "aimp.exe",
    "tidal.exe",
    "netflix.exe",
    // Code, creative and design tools.
    "code.exe",
    "code - insiders.exe",
    "cursor.exe",
    "windsurf.exe",
    "zed.exe",
    "devenv.exe",
    "rider64.exe",
    "idea64.exe",
    "pycharm64.exe",
    "clion64.exe",
    "webstorm64.exe",
    "goland64.exe",
    "rustrover64.exe",
    "studio64.exe",
    "sublime_text.exe",
    "notepad++.exe",
    "notepad.exe",
    "unity.exe",
    "unity hub.exe",
    "unrealeditor.exe",
    "ue4editor.exe",
    "blender.exe",
    "photoshop.exe",
    "afterfx.exe",
    "adobe premiere pro.exe",
    "illustrator.exe",
    "lightroom.exe",
    "resolve.exe",
    "figma.exe",
    "krita.exe",
    "inkscape.exe",
    "obsidian.exe",
    "notion.exe",
    "clipchamp.exe",
    "capcut.exe",
    "shotcut.exe",
    "kdenlive.exe",
    "openshot-qt.exe",
    "handbrake.exe",
    "i_view32.exe",
    "i_view64.exe",
    "xnviewmp.exe",
    "imageglass.exe",
    "fsviewer.exe",
    "audacity.exe",
    "fl64.exe",
    "reaper.exe",
    "aseprite.exe",
    "paintdotnet.exe",
    "mspaint.exe",
    "3dsmax.exe",
    "maya.exe",
    "zbrush.exe",
    "sketchup.exe",
    "acad.exe",
    // Terminals.
    "windowsterminal.exe",
    "wt.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "openconsole.exe",
    "alacritty.exe",
    "wezterm-gui.exe",
    "mintty.exe",
    "hyper.exe",
    "tabby.exe",
    "warp.exe",
    "putty.exe",
    "mobaxterm.exe",
    // Office and documents.
    "winword.exe",
    "excel.exe",
    "powerpnt.exe",
    "outlook.exe",
    "olk.exe",
    "onenote.exe",
    "msaccess.exe",
    "mspub.exe",
    "visio.exe",
    "soffice.exe",
    "soffice.bin",
    "acrobat.exe",
    "acrord32.exe",
    "sumatrapdf.exe",
    // Remote desktops and virtual machines.
    "anydesk.exe",
    "teamviewer.exe",
    "rustdesk.exe",
    "vmware.exe",
    "vmware-vmx.exe",
    "virtualbox.exe",
    "virtualboxvm.exe",
    // Remote play: another machine's game, streamed. Steam starts its client.
    "parsecd.exe",
    "moonlight.exe",
    "streaming_client.exe",
    // Avatar tools for streaming, which Steam installs beside games and which
    // render all the time.
    "vtube studio.exe",
    "vseeface.exe",
    // Peripheral software.
    "lghub.exe",
    "icue.exe",
    "steelseriesgg.exe",
    "razer synapse.exe",
];

/// Families of non-games by the start of their executable's name: PowerToys' screen
/// tools, the Godot editor (`godot_v4.3-stable_win64.exe` from its site,
/// `godot.windows.opt.tools.64.exe` or `godot.windows.editor.x86_64.exe` from
/// Steam; not the export templates a game may ship unrenamed), CrashRpt's crash
/// reporters.
pub const NOT_GAME_PREFIXES: &[&str] = &[
    "powertoys.",
    "godot_v",
    "godot.windows.opt.tools",
    "godot.windows.editor",
    "crashsender",
];

/// Non-games by the end of their executable's name: every launcher (a game's own,
/// like `FortniteLauncher.exe` or `Paradox Launcher.exe`, stays open beside the
/// game it started) and screensavers.
pub const NOT_GAME_SUFFIXES: &[&str] = &["launcher.exe", ".scr"];

/// Folders whose programs are never games: a path segment equal to one of these.
/// Some sit inside a game library, so they are checked before it.
pub const NOT_GAME_FOLDERS: &[&str] = &[
    "nvidia corporation",
    "amd",
    "ati technologies",
    "overwolf",
    "medal",
    "obs-studio",
    "microsoft office",
    "powertoys",
    "intel",
    // Yandex Browser, whose executable is plainly `browser.exe`.
    "yandexbrowser",
    // Tools that Steam installs beside games.
    "wallpaper_engine",
    "steamvr",
    "lossless scaling",
    "steamworks shared",
];

/// Folders whose programs are never games by the start of their name followed by
/// a version number: Unreal Engine's installs (`Epic Games\UE_5.4`), whose tools
/// sit beside its editor.
pub const NOT_GAME_FOLDER_PREFIXES: &[&str] = &["ue_"];

/// Store packages that are never games: a path segment starting with one of these
/// (a package folder is its name, version and publisher).
pub const NOT_GAME_PACKAGES: &[&str] = &[
    "microsoft.xboxgamingoverlay",
    "microsoft.gamingapp",
    "microsoft.xboxapp",
    "microsoft.screensketch",
    // Windows' own apps: Photos, Terminal, Notepad, Calculator, Camera, the Store,
    // Maps, and the system's packages.
    "microsoft.windows",
    "microsoftwindows.",
    "microsoftcorporationii.",
    "microsoft.paint",
    "microsoft.mspaint",
    "microsoft.zunevideo",
    "microsoft.zunemusic",
    "microsoft.outlookforwindows",
    "microsoft.yourphone",
    "microsoft.whiteboard",
    "microsoft.microsoftofficehub",
    "microsoft.microsoftstickynotes",
    "microsoft.copilot",
    "microsoft.bing",
    "microsoft.todos",
    "msteams",
    "microsoftteams",
    "clipchamp.clipchamp",
    "spotifyab.spotifymusic",
    "4df9e0f8.netflix",
    "5319275a.whatsappdesktop",
    // Streaming and media stores' apps.
    "disney.37853fc22b2ce",
    "amazonvideo.primevideo",
    "appleinc.",
    "hulullc.",
    "xbmcfoundation.kodi",
    "videolan.vlc",
    "caf9e577.plex",
    "telegrammessengerllp.",
];

/// Publishers that make no games, by the start of the company name in the
/// executable's version resource: GPU vendors' tools, clipping and streaming apps,
/// chat, browsers, peripherals and creative software. Weaker than a name: it only
/// stops an app that nothing else says is a game from counting on its GPU use.
pub const NOT_GAME_PUBLISHERS: &[&str] = &[
    "nvidia",
    "advanced micro devices",
    "overwolf",
    "medal",
    "obs project",
    "streamlabs",
    "discord",
    "google",
    "mozilla",
    "brave software",
    "opera",
    "logitech",
    "razer",
    "corsair",
    "steelseries",
    "spotify",
    "zoom video",
    "jetbrains",
    "adobe",
    "blackmagic design",
    "videolan",
    "the document foundation",
    "blender foundation",
    "intel",
];

/// Games known by their executable's name, wherever they are installed: the ones
/// whose folders and launchers say nothing, and the most played.
pub const KNOWN_GAMES: &[&str] = &[
    "robloxplayerbeta.exe",
    "minecraft.windows.exe",
    "osu!.exe",
    "league of legends.exe",
    "valorant-win64-shipping.exe",
    "fortniteclient-win64-shipping.exe",
    "overwatch.exe",
    "wow.exe",
    "wowclassic.exe",
    "diablo iv.exe",
    "hearthstone.exe",
    "sc2_x64.exe",
    "cod.exe",
    "cs2.exe",
    "dota2.exe",
    "r5apex.exe",
    "r5apex_dx12.exe",
    "rainbowsix.exe",
    "rainbowsix_be.exe",
    "rainbowsix_vulkan.exe",
    "gta5.exe",
    "gta5_enhanced.exe",
    "rdr2.exe",
    "eldenring.exe",
    "genshinimpact.exe",
    "starrail.exe",
    "zenlesszonezero.exe",
    "warframe.x64.exe",
    "pathofexile.exe",
    "pathofexile_x64.exe",
    "pathofexilesteam.exe",
    "pathofexile_x64steam.exe",
    "rocketleague.exe",
    "destiny2.exe",
    "tslgame.exe",
];

/// Java runs Minecraft and its launchers alike; the window's title tells them apart.
const JAVA: &[&str] = &["java.exe", "javaw.exe"];

/// Words a Minecraft game window's title starts with or contains (Lunar's and
/// Feather's clients name themselves); a launcher's says "launcher".
const MINECRAFT_TITLES: &[&str] = &["minecraft", "lunar client", "feather client"];

/// Emulators, by the start of their executable's name: a game when in full screen.
pub const EMULATORS: &[&str] = &[
    "retroarch",
    "dolphin",
    "pcsx2",
    "rpcs3",
    "ryujinx",
    "yuzu",
    "suyu",
    "sudachi",
    "citron",
    "cemu",
    "duckstation",
    "ppsspp",
    "xenia",
    "xemu",
    "mgba",
    "melonds",
    "citra",
    "lime3ds",
    "azahar",
    "vita3k",
    "shadps4",
    "flycast",
    "redream",
    "mame",
    "project64",
    "emuhawk",
    "snes9x",
    "mesen",
    "bsnes",
    "ares.exe",
    "dosbox",
    "scummvm",
    "fceux",
    "nestopia",
    "desmume",
    "visualboyadvance",
    "epsxe",
];

/// Game libraries: a path segment equal to one of these, or ending in " games"
/// (Epic Games, Riot Games, Rockstar Games, EA Games, GOG Games, Amazon Games).
pub const LIBRARY_FOLDERS: &[&str] = &["steamapps", "steamlibrary", "games", "xboxgames"];

/// Folders ending in " games" that hold saves, not games.
const SAVE_FOLDERS: &[&str] = &["saved games", "my games"];

/// Programs that start games: a process with one of these among its parents was
/// launched as a game.
pub const LAUNCHERS: &[&str] = &[
    "steam.exe",
    "epicgameslauncher.exe",
    "battle.net.exe",
    "eadesktop.exe",
    "origin.exe",
    "galaxyclient.exe",
    "upc.exe",
    "ubisoftconnect.exe",
    "riotclientservices.exe",
    "leagueclient.exe",
    "xboxpcapp.exe",
    "gamelaunchhelper.exe",
    "amazon games ui.exe",
    "itch.exe",
    "heroic.exe",
    "playnite.desktopapp.exe",
    "playnite.fullscreenapp.exe",
    "launcher.exe",
    "paradox launcher.exe",
    "bethesdanetlauncher.exe",
    "minecraftlauncher.exe",
    "prismlauncher.exe",
    "multimc.exe",
    "modrinth app.exe",
    "curseforge.exe",
    "lunar client.exe",
    "badlion client.exe",
    "robloxplayerlauncher.exe",
    "hoyoplay.exe",
    "launchbox.exe",
    "bigbox.exe",
    "emulationstation.exe",
    "pegasus-fe.exe",
    "razercortex.exe",
];

/// App launchers whose names end like a game's launcher: what they start is
/// whatever the user typed, not a game.
const APP_LAUNCHERS: &[&str] = &["flow.launcher.exe", "powertoys.powerlauncher.exe"];

/// Whether a parent named `name` (lowercase) starts games: one of [`LAUNCHERS`], or
/// a game's own launcher, which is named so (`AniimoLauncher.exe`).
fn starts_games(name: &str) -> bool {
    LAUNCHERS.contains(&name) || (name.ends_with("launcher.exe") && !APP_LAUNCHERS.contains(&name))
}

/// How many parents up a launcher is looked for: a game, its anti-cheat bootstrap,
/// the game's own launcher, the store.
const LAUNCHER_DEPTH: usize = 4;

/// The 3D load, in percent of one engine, above which an app counts as rendering a
/// game. Video players and desktop apps stay well under it; a game in its menus
/// passes it within a second or two.
pub const RENDERING: u8 = 10;

/// What platform code knows about the foreground window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts Windows reports about one window, each read on its own"
)]
pub struct Foreground {
    /// Executable file name, like `Game.exe`.
    pub exe: String,
    /// The window is visible and not minimized.
    pub visible: bool,
    /// The window covers its whole monitor (borderless or fullscreen).
    pub covers_monitor: bool,
    /// The desktop, taskbar or another shell surface.
    pub shell: bool,
    /// The executable's full path; empty when Windows does not say.
    pub path: String,
    /// The window's title; read only for the games known by it, never logged.
    pub title: String,
    /// The company named in the executable's version resource; empty when none.
    pub company: String,
    /// At least three quarters of its monitor's width and height.
    pub large: bool,
    /// Maximized by the window manager: how apps with their own title bars fill the
    /// screen. Games size their windows themselves.
    pub maximized: bool,
    /// An overlay: click-through, or layered and always on top.
    pub overlay: bool,
    /// A Direct3D app holds the display in exclusive full screen.
    pub exclusive: bool,
    /// Windows' own game list (the Game Bar's) names this executable.
    pub listed: bool,
    /// The game launcher among the process's parents, if one is.
    pub launcher: Option<String>,
    /// The most the process has kept a 3D engine busy while focused, in percent;
    /// `None` until measured.
    pub gpu: Option<u8>,
}

/// A rectangle in physical screen pixels, right and bottom exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Right edge.
    pub right: i32,
    /// Bottom edge.
    pub bottom: i32,
}

/// Where a window sits, as platform code reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Geometry {
    /// The window's outer rectangle.
    pub window: Rect,
    /// Its monitor's full rectangle.
    pub monitor: Rect,
    /// Maximized by the window manager, not sized to the screen by the app itself.
    pub maximized: bool,
    /// Has a title bar or a resizable frame.
    pub framed: bool,
}

/// Whether a window fills its monitor the way borderless and fullscreen games do.
/// A maximized window with a frame is an ordinary app: with an auto-hiding taskbar
/// its frame overhangs every monitor edge, so its rectangle alone looks fullscreen.
pub fn covers_monitor(g: &Geometry) -> bool {
    let (w, m) = (g.window, g.monitor);
    let covers = w.left <= m.left && w.top <= m.top && w.right >= m.right && w.bottom >= m.bottom;
    covers && !(g.maximized && g.framed)
}

/// Whether the part of a window on its monitor spans at least three quarters of
/// the monitor's width and height: a game played in a window, or a maximized app,
/// but not a launcher, a splash or a settings dialog.
pub fn is_large(g: &Geometry) -> bool {
    let (w, m) = (g.window, g.monitor);
    let width = i64::from(w.right.min(m.right)) - i64::from(w.left.max(m.left));
    let height = i64::from(w.bottom.min(m.bottom)) - i64::from(w.top.max(m.top));
    let (mw, mh) = (
        i64::from(m.right) - i64::from(m.left),
        i64::from(m.bottom) - i64::from(m.top),
    );
    mw > 0 && mh > 0 && width * 4 >= mw * 3 && height * 4 >= mh * 3
}

/// How a foreground window should be treated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Capture it.
    Game,
    /// Leave capture as it is.
    NotAGame,
}

/// Why a window was judged as it was: logged when capture arms, and what the tests
/// check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Not visible, minimized, the shell, or no executable.
    Hidden,
    /// One of Glint's own windows.
    Glint,
    /// On the user's list of games always recorded.
    Allowed,
    /// On the user's list of apps never recorded.
    Ignored,
    /// Known not to be a game: by name, folder or publisher.
    NotAGame,
    /// A game known by name.
    Known,
    /// An emulator in full screen.
    Emulator,
    /// An overlay drawn over other windows.
    Overlay,
    /// Installed in a game library folder.
    Library,
    /// Started by a game launcher.
    Launcher,
    /// On Windows' own game list.
    Listed,
    /// In exclusive full screen.
    Exclusive,
    /// Busy rendering on the GPU.
    Rendering,
    /// In a window smaller than its monitor, with nothing that says it is a game.
    Windowed,
    /// Large or full screen, but nothing says it is a game yet: worth gathering
    /// the costlier facts (launcher, Windows' list, GPU load) for.
    Unproven,
}

/// Whether `exe` is one of Glint's own programs.
pub fn is_glint(exe: &str) -> bool {
    exe.to_ascii_lowercase().starts_with("glint")
}

/// Whether `exe` is on the user's list of games always recorded.
pub fn is_allowed(exe: &str, games: &Games) -> bool {
    games
        .allow
        .iter()
        .any(|name| name.eq_ignore_ascii_case(exe))
}

/// Whether `exe` is on the user's list of apps never recorded.
pub fn is_ignored(exe: &str, games: &Games) -> bool {
    games
        .ignore
        .iter()
        .any(|name| name.eq_ignore_ascii_case(exe))
}

/// The lowercase segments of a Windows path.
fn segments(path: &str) -> Vec<String> {
    path.split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// Whether the window is known not to be a game by its name or its folder.
fn known_not_game(exe: &str, path: &str) -> bool {
    let name = exe.to_ascii_lowercase();
    if NOT_GAMES.contains(&name.as_str())
        || NOT_GAME_PREFIXES.iter().any(|p| name.starts_with(p))
        || NOT_GAME_SUFFIXES.iter().any(|p| name.ends_with(p))
    {
        return true;
    }
    let parts = segments(path);
    // Everything under the Windows folder: Explorer, the shell's apps, consoles.
    if parts.get(1).is_some_and(|s| s == "windows") {
        return true;
    }
    let versioned = |s: &str| {
        NOT_GAME_FOLDER_PREFIXES.iter().any(|p| {
            s.strip_prefix(p)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        })
    };
    // A versioned folder is a folder: never the executable's own name.
    let folders = &parts[..parts.len().saturating_sub(1)];
    folders.iter().any(|s| versioned(s))
        || parts.iter().any(|s| {
            NOT_GAME_FOLDERS.contains(&s.as_str())
                || NOT_GAME_PACKAGES.iter().any(|p| s.starts_with(p))
        })
}

/// Whether `company` starts with one of the publishers that make no games, as a
/// whole word ("Medal B.V." but not "Medallion").
fn non_game_publisher(company: &str) -> bool {
    let company = company.trim().to_ascii_lowercase();
    NOT_GAME_PUBLISHERS.iter().any(|p| {
        company
            .strip_prefix(p)
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
    })
}

/// Whether the window is a game known by name: one of [`KNOWN_GAMES`], or Java
/// showing a Minecraft window.
fn known_game(exe: &str, title: &str) -> bool {
    let name = exe.to_ascii_lowercase();
    if KNOWN_GAMES.contains(&name.as_str()) {
        return true;
    }
    let title = title.to_ascii_lowercase();
    JAVA.contains(&name.as_str())
        && MINECRAFT_TITLES.iter().any(|t| title.contains(t))
        && !title.contains("launcher")
}

/// Whether `exe` is a known emulator.
fn is_emulator(exe: &str) -> bool {
    let name = exe.to_ascii_lowercase();
    EMULATORS.iter().any(|p| name.starts_with(p))
}

/// Whether `path` lies in a game library folder.
pub fn in_library(path: &str) -> bool {
    let parts = segments(path);
    let folder = parts.len().saturating_sub(1);
    parts[..folder].iter().any(|s| {
        LIBRARY_FOLDERS.contains(&s.as_str())
            || (s.ends_with(" games") && !SAVE_FOLDERS.contains(&s.as_str()))
    }) || parts
        .windows(2)
        .take(folder.saturating_sub(1))
        .any(|w| w[0] == "itch" && w[1] == "apps")
}

/// The game launcher among the parents of process `pid`, if one is, looked for up
/// to [`LAUNCHER_DEPTH`] parents up. Its name, lowercase.
pub fn launcher_of(processes: &[Process], pid: u32) -> Option<String> {
    let mut current = processes.iter().find(|p| p.pid == pid)?;
    for _ in 0..LAUNCHER_DEPTH {
        let parent = processes
            .iter()
            .find(|p| p.pid == current.parent && p.pid != current.pid)?;
        let name = parent.exe.to_ascii_lowercase();
        if starts_games(&name) {
            return Some(name);
        }
        current = parent;
    }
    None
}

/// Whether `path` is one of `listed`, Windows' game list (compared without case).
pub fn is_listed(path: &str, listed: &[String]) -> bool {
    !path.is_empty() && listed.iter().any(|p| p.eq_ignore_ascii_case(path))
}

/// Whether a 3D load, in percent, is a game's.
fn rendering(gpu: Option<u8>) -> bool {
    gpu.is_some_and(|load| load >= RENDERING)
}

/// How the foreground window should be treated, and why.
pub fn classify(window: &Foreground, games: &Games) -> (Verdict, Reason) {
    use Verdict::{Game, NotAGame};
    if window.shell || window.exe.is_empty() || !window.visible {
        return (NotAGame, Reason::Hidden);
    }
    let exe = window.exe.as_str();
    if is_glint(exe) {
        return (NotAGame, Reason::Glint);
    }
    // The user's word wins over anything known or measured.
    if is_allowed(exe, games) {
        return (Game, Reason::Allowed);
    }
    if is_ignored(exe, games) {
        return (NotAGame, Reason::Ignored);
    }
    if known_not_game(exe, &window.path) {
        return (NotAGame, Reason::NotAGame);
    }
    if known_game(exe, &window.title) {
        return (Game, Reason::Known);
    }
    if window.overlay {
        return (NotAGame, Reason::Overlay);
    }
    let full = window.covers_monitor;
    if full && is_emulator(exe) {
        return (Game, Reason::Emulator);
    }
    let strong = if in_library(&window.path) {
        Some(Reason::Library)
    } else if window.launcher.is_some() {
        Some(Reason::Launcher)
    } else if window.listed {
        Some(Reason::Listed)
    } else {
        None
    };
    let busy = rendering(window.gpu);
    match (full, strong) {
        (true, Some(reason)) => (Game, reason),
        // A window from a game's folder or launcher may be its launcher or a
        // dialog: it counts once it renders like a game.
        (false, Some(reason)) if window.large && busy => (Game, reason),
        (false, Some(_)) if window.large => (NotAGame, Reason::Unproven),
        (false, _) => (NotAGame, Reason::Windowed),
        (true, None) if non_game_publisher(&window.company) => (NotAGame, Reason::NotAGame),
        (true, None) if window.exclusive => (Game, Reason::Exclusive),
        // A maximized app drawing its own title bar renders hard too (Glint does);
        // only a window that sized itself to the screen counts on its GPU use.
        (true, None) if busy && !window.maximized => (Game, Reason::Rendering),
        (true, None) => (NotAGame, Reason::Unproven),
    }
}

/// Auto-detection's verdict on the foreground window.
pub fn judge(window: &Foreground, games: &Games) -> Verdict {
    classify(window, games).0
}

/// Whether the costlier facts (the launcher among its parents, Windows' game list,
/// the GPU load) could change the verdict on `window`: an app filling the screen
/// with nothing yet to say what it is, or a large window whose launcher or listing
/// is not yet known, since either would make it a game once it renders (a game in
/// a window has the same evidence). The user's lists are left
/// out: they decide on their own, so gathering for them is only wasted, not wrong.
pub fn wants_evidence(window: &Foreground) -> bool {
    match classify(window, &Games::default()).1 {
        Reason::Unproven => true,
        Reason::Windowed => window.large && window.launcher.is_none() && !window.listed,
        // Stopped by its publisher alone, which strong evidence outranks:
        // its launcher or Windows' list may still vouch for it.
        Reason::NotAGame => !known_not_game(&window.exe, &window.path),
        Reason::Hidden
        | Reason::Glint
        | Reason::Allowed
        | Reason::Ignored
        | Reason::Known
        | Reason::Emulator
        | Reason::Overlay
        | Reason::Library
        | Reason::Launcher
        | Reason::Listed
        | Reason::Exclusive
        | Reason::Rendering => false,
    }
}

/// Whether the GPU load could still change the verdict on `window`, once its
/// launcher and Windows' list are known: only while it is unproven, so a large
/// window nothing vouches for (a browser) is never measured; and not for a
/// maximized app that fills the screen with nothing else vouching for it, since
/// its GPU use does not count.
pub fn wants_render_load(window: &Foreground) -> bool {
    classify(window, &Games::default()).1 == Reason::Unproven
        && !(window.covers_monitor && window.maximized)
}

/// A process, as a process-list snapshot shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    /// Process id.
    pub pid: u32,
    /// The process that started it.
    pub parent: u32,
    /// Executable file name.
    pub exe: String,
}

/// The processes running `exe` (case-insensitive) that were not started by another
/// `exe`: the roots of its process trees. An app like Discord runs as a tree of
/// same-named processes; recording a root records the whole tree.
pub fn tree_roots(processes: &[Process], exe: &str) -> Vec<u32> {
    let named = |p: &Process| p.exe.eq_ignore_ascii_case(exe);
    processes
        .iter()
        .filter(|p| named(p))
        .filter(|p| {
            !processes
                .iter()
                .any(|parent| parent.pid == p.parent && parent.pid != p.pid && named(parent))
        })
        .map(|p| p.pid)
        .collect()
}

/// The retarget hotkey takes any visible app the user focuses, except the shell,
/// overlays drawn over the game and Glint itself.
pub fn can_retarget(window: &Foreground) -> bool {
    window.visible
        && !window.shell
        && !window.overlay
        && !window.exe.is_empty()
        && !is_glint(&window.exe)
}

#[cfg(test)]
mod tests {
    use super::{
        Foreground, Geometry, Process, RENDERING, Reason, Rect, Verdict, can_retarget, classify,
        covers_monitor, in_library, is_large, is_listed, judge, launcher_of, tree_roots,
        wants_evidence, wants_render_load,
    };
    use crate::config::Games;

    #[test]
    fn an_app_tree_is_found_by_its_roots() {
        let p = |pid, parent, exe: &str| Process {
            pid,
            parent,
            exe: exe.into(),
        };
        let list = [
            p(10, 1, "Update.exe"),
            p(20, 10, "Discord.exe"),
            p(21, 20, "Discord.exe"),
            p(22, 20, "discord.exe"),
            p(30, 1, "Discord.exe"), // a second, separate instance
            p(40, 1, "Game.exe"),
        ];
        assert_eq!(tree_roots(&list, "discord.exe"), [20, 30]);
        assert!(tree_roots(&list, "Steam.exe").is_empty());
        // A process listing itself as its own parent is still a root.
        assert_eq!(tree_roots(&[p(5, 5, "a.exe")], "A.EXE"), [5]);
    }

    fn window(exe: &str, covers: bool) -> Foreground {
        Foreground {
            exe: exe.into(),
            visible: true,
            covers_monitor: covers,
            large: covers,
            ..Foreground::default()
        }
    }

    /// A window filling its monitor, from `path`.
    fn full(path: &str) -> Foreground {
        let exe = path.rsplit(['\\', '/']).next().unwrap_or(path);
        Foreground {
            path: path.into(),
            ..window(exe, true)
        }
    }

    /// A window smaller than its monitor, from `path`.
    fn windowed(path: &str, large: bool) -> Foreground {
        Foreground {
            covers_monitor: false,
            large,
            ..full(path)
        }
    }

    fn verdict(w: &Foreground) -> (Verdict, Reason) {
        classify(w, &Games::default())
    }

    /// Clipping and streaming tools, launchers, chat, browsers, Explorer, terminals,
    /// editors, players, office apps and Glint never count, even filling the screen,
    /// rendering hard, started by a launcher and on Windows' list.
    #[test]
    fn ordinary_apps_and_clipping_tools_are_never_games() {
        let cases = [
            r"C:\Program Files\obs-studio\bin\64bit\obs64.exe",
            r"C:\Program Files\NVIDIA Corporation\NVIDIA App\CEF\NVIDIA Overlay.exe",
            r"C:\Program Files\NVIDIA Corporation\NVIDIA App\CEF\NVIDIA App.exe",
            r"C:\Program Files\NVIDIA Corporation\NVIDIA GeForce Experience\NVIDIA Share.exe",
            r"C:\Users\u\AppData\Local\Medal\app-4.2\Medal.exe",
            r"C:\Program Files (x86)\Overwolf\0.250\OverwolfBrowser.exe",
            r"C:\Program Files (x86)\Overwolf\Overwolf.exe",
            r"C:\Program Files\WindowsApps\Microsoft.XboxGamingOverlay_7.1_x64__8wekyb3d8bbwe\GameBar.exe",
            r"C:\Program Files\WindowsApps\Microsoft.XboxGamingOverlay_7.1_x64__8wekyb3d8bbwe\GameBarFTServer.exe",
            r"C:\Program Files\AMD\CNext\CNext\RadeonSoftware.exe",
            r"C:\Program Files\AMD\CNext\CNext\AMDRSSrcExt.exe",
            r"C:\Program Files (x86)\Steam\steam.exe",
            r"C:\Program Files (x86)\Steam\bin\cef\cef.win64\steamwebhelper.exe",
            r"C:\Program Files (x86)\Steam\GameOverlayUI.exe",
            r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe",
            r"C:\Program Files (x86)\Epic Games\Epic Online Services\EOSOverlayRenderer-Win64-Shipping.exe",
            r"C:\Program Files (x86)\Battle.net\Battle.net.exe",
            r"C:\Riot Games\Riot Client\RiotClientServices.exe",
            r"C:\Riot Games\League of Legends\LeagueClientUx.exe",
            r"C:\Program Files\Electronic Arts\EA Desktop\EA Desktop\EADesktop.exe",
            r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher\upc.exe",
            r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher\UbisoftConnect.exe",
            r"C:\Program Files\Rockstar Games\Launcher\Launcher.exe",
            r"C:\Users\u\AppData\Local\Discord\app-1.0.9272\Discord.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Mozilla Firefox\firefox.exe",
            r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
            r"C:\WINDOWS\Explorer.EXE",
            r"C:\Windows\System32\cmd.exe",
            r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.25_x64__8wekyb3d8bbwe\WindowsTerminal.exe",
            r"C:\Program Files\WindowsApps\Microsoft.Windows.Photos_2025.11_x64__8wekyb3d8bbwe\Photos.exe",
            r"C:\Program Files\WindowsApps\Disney.37853FC22B2CE_1.0_x64__6rarf9sa4v8jt\DisneyPlus.exe",
            r"C:\Program Files\WindowsApps\AppleInc.AppleTVWin_1.0_x64__nzyj5cx40ttqa\AppleTV.exe",
            r"C:\Program Files\WindowsApps\AmazonVideo.PrimeVideo_1.0_x64__pwbj9vvecjh7j\PrimeVideo.exe",
            r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\Code.exe",
            r"C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\IDE\devenv.exe",
            r"C:\Program Files\VideoLAN\VLC\vlc.exe",
            r"C:\Program Files\mpv\mpv.exe",
            r"C:\Users\u\AppData\Local\Programs\Stremio\stremio-shell-ng.exe",
            r"D:\LaunchBox\BigBox.exe",
            r"C:\Program Files\Intel\Intel Graphics Software\IntelGraphicsSoftware.exe",
            r"C:\Users\u\AppData\Local\Programs\Blitz\Blitz.exe",
            r"D:\SteamLibrary\steamapps\common\Game\CrashSender1403.exe",
            r"C:\Program Files\Microsoft Office\root\Office16\POWERPNT.EXE",
            r"C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE",
            r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch_11.2_x64__8wekyb3d8bbwe\SnippingTool\SnippingTool.exe",
            r"C:\WINDOWS\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\ScreenClippingHost.exe",
            r"C:\Program Files\PowerToys\WinUI3Apps\PowerToys.MeasureToolUI.exe",
            r"D:\SteamLibrary\steamapps\common\Lossless Scaling\LosslessScaling.exe",
            r"D:\SteamLibrary\steamapps\common\wallpaper_engine\wallpaper64.exe",
            r"D:\SteamLibrary\steamapps\common\SteamVR\bin\win64\vrmonitor.exe",
            r"C:\Users\u\AppData\Local\Roblox\Versions\version-1\RobloxStudioBeta.exe",
            r"C:\Users\u\AppData\Local\Programs\Glint\glint-app.exe",
            r"C:\Users\u\AppData\Local\Programs\Glint\glint-player.exe",
            r"C:\Windows\System32\Mystify.scr",
            r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\FortniteLauncher.exe",
            r"D:\SteamLibrary\steamapps\common\Stellaris\Paradox Launcher.exe",
            r"D:\SteamLibrary\steamapps\common\VTube Studio\VTube Studio.exe",
            r"D:\SteamLibrary\steamapps\common\Godot Engine\godot.windows.opt.tools.64.exe",
            r"C:\Program Files\Epic Games\UE_5.4\Engine\Binaries\Win64\UnrealInsights.exe",
            r"C:\Program Files\Parsec\parsecd.exe",
            r"C:\Program Files\Moonlight Game Streaming\Moonlight.exe",
            r"C:\Program Files (x86)\Steam\streaming_client.exe",
            r"C:\Program Files\VSeeFace\VSeeFace.exe",
            r"C:\Users\u\AppData\Local\Yandex\YandexBrowser\Application\browser.exe",
            r"C:\Program Files\Naver\Naver Whale\Application\whale.exe",
        ];
        for path in cases {
            let w = Foreground {
                launcher: Some("steam.exe".into()),
                listed: true,
                exclusive: true,
                gpu: Some(100),
                ..full(path)
            };
            assert_eq!(judge(&w, &Games::default()), Verdict::NotAGame, "{path}");
            assert!(!wants_evidence(&w), "{path}");
        }
    }

    /// Steam, Epic, Xbox and Microsoft Store, Riot, Battle.net and EA titles,
    /// standalone games, Roblox, Minecraft and emulators in full screen all count.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "a table of cases, one per kind of game"
    )]
    fn real_games_count() {
        let cases = [
            (
                full(
                    r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe",
                ),
                Reason::Known,
            ),
            (
                full(r"D:\SteamLibrary\steamapps\common\REPO\REPO.exe"),
                Reason::Library,
            ),
            (
                full(r"C:\Program Files\Epic Games\RocketLeague\Binaries\Win64\RocketLeague.exe"),
                Reason::Known,
            ),
            (
                full(
                    r"C:\Program Files\Epic Games\SomeGame\Binaries\Win64\SomeGame-Win64-Shipping.exe",
                ),
                Reason::Library,
            ),
            (
                full(r"C:\XboxGames\Halo Infinite\Content\HaloInfinite.exe"),
                Reason::Library,
            ),
            (
                Foreground {
                    listed: true,
                    ..full(
                        r"C:\Program Files\WindowsApps\Microsoft.SunriseBaseGame_1.0_x64__8wekyb3d8bbwe\ForzaHorizon5.exe",
                    )
                },
                Reason::Listed,
            ),
            (
                full(
                    r"E:\Games\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe",
                ),
                Reason::Known,
            ),
            (
                full(r"C:\Riot Games\League of Legends\Game\League of Legends.exe"),
                Reason::Known,
            ),
            (
                Foreground {
                    launcher: Some("battle.net.exe".into()),
                    ..full(r"C:\Program Files (x86)\StarCraft\x86_64\SC2Switcher_x64.exe")
                },
                Reason::Launcher,
            ),
            (
                full(r"C:\Program Files\EA Games\Battlefield 2042\BF2042.exe"),
                Reason::Library,
            ),
            (
                Foreground {
                    exclusive: true,
                    ..full(r"C:\Users\u\Downloads\Indie\Indie.exe")
                },
                Reason::Exclusive,
            ),
            (
                Foreground {
                    gpu: Some(RENDERING),
                    ..full(r"C:\Users\u\Downloads\Indie\Indie.exe")
                },
                Reason::Rendering,
            ),
            (
                Foreground {
                    listed: true,
                    ..full(r"C:\Users\u\AppData\Local\Ubisoft\r6s\Siege.exe")
                },
                Reason::Listed,
            ),
            (
                windowed(
                    r"C:\Users\u\AppData\Local\Roblox\Versions\version-70bb\RobloxPlayerBeta.exe",
                    false,
                ),
                Reason::Known,
            ),
            (
                Foreground {
                    title: "Minecraft* 1.21.1 - Singleplayer".into(),
                    ..windowed(
                        r"C:\Users\u\AppData\Roaming\ModrinthApp\meta\java_versions\zulu21\bin\javaw.exe",
                        false,
                    )
                },
                Reason::Known,
            ),
            (
                full(r"D:\Emulation\Dolphin-x64\Dolphin.exe"),
                Reason::Emulator,
            ),
            (full(r"D:\Emulation\PCSX2\pcsx2-qt.exe"), Reason::Emulator),
            (
                full(r"D:\Emulation\RetroArch-Win64\retroarch.exe"),
                Reason::Emulator,
            ),
        ];
        for (w, reason) in cases {
            assert_eq!(verdict(&w), (Verdict::Game, reason), "{}", w.path);
        }
    }

    /// An app nothing vouches for counts only on evidence, and filling the screen is
    /// not evidence on its own: that is how clipping tools' overlays were captured.
    #[test]
    fn an_unknown_app_needs_evidence() {
        let unknown = full(r"C:\Program Files\Some Vendor\Tool\Tool.exe");
        assert_eq!(verdict(&unknown), (Verdict::NotAGame, Reason::Unproven));
        assert!(wants_evidence(&unknown));
        // Light GPU use (a player, a dashboard) is not a game.
        let light = Foreground {
            gpu: Some(RENDERING - 1),
            ..unknown.clone()
        };
        assert_eq!(verdict(&light), (Verdict::NotAGame, Reason::Unproven));
        // A vendor's tool under a new name, rendering hard, is still not a game.
        let vendor = Foreground {
            company: "NVIDIA Corporation".into(),
            gpu: Some(90),
            ..unknown.clone()
        };
        assert_eq!(verdict(&vendor), (Verdict::NotAGame, Reason::NotAGame));
        // A publisher's name is matched as a word.
        let studio = Foreground {
            company: "Medallion Games".into(),
            gpu: Some(90),
            ..unknown.clone()
        };
        assert_eq!(verdict(&studio), (Verdict::Game, Reason::Rendering));
        // A maximized app with its own title bar, rendering hard: still an app,
        // and its GPU use is not worth measuring.
        let maximized = Foreground {
            maximized: true,
            gpu: Some(80),
            ..full(r"C:\Users\u\AppData\Local\Programs\Studio\studio-app.exe")
        };
        assert_eq!(verdict(&maximized), (Verdict::NotAGame, Reason::Unproven));
        assert!(wants_evidence(&maximized));
        assert!(!wants_render_load(&maximized));
        // Started by a launcher, it is a game all the same.
        let launched = Foreground {
            launcher: Some("steam.exe".into()),
            ..maximized
        };
        assert_eq!(verdict(&launched), (Verdict::Game, Reason::Launcher));
        assert!(wants_render_load(&unknown));
        // An overlay over the game, even from a game's own folder.
        let overlay = Foreground {
            overlay: true,
            gpu: Some(90),
            ..full(r"D:\SteamLibrary\steamapps\common\Some Tool\Tool.exe")
        };
        assert_eq!(verdict(&overlay), (Verdict::NotAGame, Reason::Overlay));
        // An emulator's library window, not in full screen.
        let library = windowed(r"D:\Emulation\Dolphin-x64\Dolphin.exe", true);
        assert_eq!(verdict(&library), (Verdict::NotAGame, Reason::Windowed));
        // Java showing a Minecraft launcher, not the game.
        let launcher = Foreground {
            title: "TLauncher 2.9".into(),
            ..windowed(r"C:\Program Files\Java\bin\javaw.exe", false)
        };
        assert_eq!(verdict(&launcher), (Verdict::NotAGame, Reason::Windowed));
        let named = Foreground {
            title: "Minecraft Launcher".into(),
            ..launcher
        };
        assert_eq!(verdict(&named), (Verdict::NotAGame, Reason::Windowed));
    }

    /// The rules for tools beside games reach no further than they mean: a person
    /// whose profile folder starts `ue_`, and a game shipped on Godot's export
    /// template unrenamed, are not taken for Unreal's or Godot's tools.
    #[test]
    fn the_engine_rules_reach_only_the_engines() {
        let roblox = full(r"C:\Users\ue_max\AppData\Local\Roblox\Versions\v1\RobloxPlayerBeta.exe");
        assert_eq!(judge(&roblox, &Games::default()), Verdict::Game);
        let shipped = full(
            r"D:\SteamLibrary\steamapps\common\Tiny Game\godot.windows.template_release.x86_64.exe",
        );
        assert_eq!(verdict(&shipped), (Verdict::Game, Reason::Library));
        let editor =
            full(r"D:\SteamLibrary\steamapps\common\Godot Engine\godot.windows.editor.x86_64.exe");
        assert_eq!(verdict(&editor), (Verdict::NotAGame, Reason::NotAGame));
    }

    /// A game in a large window outside a library folder has its
    /// launcher and Windows' list gathered, and then, vouched for, its GPU load. A
    /// large window nothing vouches for (a browser) is never measured.
    #[test]
    fn a_windowed_game_outside_a_library_has_its_launcher_gathered() {
        let path = r"C:\Program Files (x86)\Diablo II Resurrected\D2R.exe";
        let game = windowed(path, true);
        assert_eq!(verdict(&game), (Verdict::NotAGame, Reason::Windowed));
        assert!(wants_evidence(&game), "a launcher may vouch for it");
        assert!(!wants_render_load(&game), "nothing vouches for it yet");
        assert!(!wants_evidence(&windowed(path, false)), "a small window");
        let launched = Foreground {
            launcher: Some("battle.net.exe".into()),
            ..game.clone()
        };
        assert!(wants_render_load(&launched));
        let busy = Foreground {
            gpu: Some(40),
            ..launched
        };
        assert_eq!(verdict(&busy), (Verdict::Game, Reason::Launcher));
        let listed = Foreground {
            listed: true,
            gpu: Some(40),
            ..game
        };
        assert_eq!(verdict(&listed), (Verdict::Game, Reason::Listed));
    }

    /// A game played in a window counts once it renders; its small launcher or a
    /// settings dialog from the same folder never does.
    #[test]
    fn a_windowed_game_counts_once_it_renders() {
        let game = windowed(
            r"D:\SteamLibrary\steamapps\common\Terraria\Terraria.exe",
            true,
        );
        assert_eq!(verdict(&game), (Verdict::NotAGame, Reason::Unproven));
        assert!(wants_evidence(&game));
        let busy = Foreground {
            gpu: Some(40),
            ..game
        };
        assert_eq!(verdict(&busy), (Verdict::Game, Reason::Library));
        let small = Foreground {
            large: false,
            ..busy
        };
        assert_eq!(verdict(&small), (Verdict::NotAGame, Reason::Windowed));
        // A large window nothing vouches for stays an app, however busy.
        let app = Foreground {
            gpu: Some(90),
            ..windowed(r"C:\Program Files\Some Vendor\Editor\Editor.exe", true)
        };
        assert_eq!(verdict(&app), (Verdict::NotAGame, Reason::Windowed));
        // Its launcher and listing are looked up (they might vouch for it), but
        // with neither its GPU load is never measured.
        assert!(wants_evidence(&app));
        assert!(!wants_render_load(&app));
        // A tool Steam installed beside the games, its browser maximized and busy
        // animating previews: still an app.
        let tool = Foreground {
            gpu: Some(60),
            ..windowed(
                r"D:\SteamLibrary\steamapps\common\wallpaper_engine\ui32.exe",
                true,
            )
        };
        assert_eq!(verdict(&tool), (Verdict::NotAGame, Reason::NotAGame));
    }

    #[test]
    fn the_persons_lists_win() {
        let games = Games {
            allow: vec!["Windowed.exe".into(), "VLC.exe".into()],
            ignore: vec!["Kiosk.exe".into(), "REPO.exe".into()],
        };
        let allowed = windowed(r"C:\Tools\windowed.exe", false);
        assert_eq!(classify(&allowed, &games), (Verdict::Game, Reason::Allowed));
        // Over the built-in list of non-games.
        let player = full(r"C:\Program Files\VideoLAN\VLC\vlc.exe");
        assert_eq!(classify(&player, &games), (Verdict::Game, Reason::Allowed));
        assert_eq!(
            classify(&full(r"C:\Kiosk\kiosk.exe"), &games),
            (Verdict::NotAGame, Reason::Ignored)
        );
        // Over a game library folder.
        let ignored = full(r"D:\SteamLibrary\steamapps\common\REPO\REPO.exe");
        assert_eq!(
            classify(&ignored, &games),
            (Verdict::NotAGame, Reason::Ignored)
        );
        // Glint is never a game, even on a list.
        let glint = Games {
            allow: vec!["glint-app.exe".into()],
            ..Games::default()
        };
        assert_eq!(
            classify(&window("glint-app.exe", true), &glint),
            (Verdict::NotAGame, Reason::Glint)
        );
        let hidden = Foreground {
            visible: false,
            ..allowed
        };
        assert_eq!(
            classify(&hidden, &games),
            (Verdict::NotAGame, Reason::Hidden)
        );
    }

    #[test]
    fn game_libraries_are_found_by_their_folders() {
        for path in [
            r"D:\SteamLibrary\steamapps\common\Game\Game.exe",
            r"C:\Program Files\Epic Games\Game\Game.exe",
            r"E:\Games\Honkai Star Rail\Games\StarRail.exe",
            r"C:\XboxGames\Game\Content\Game.exe",
            r"C:\Program Files (x86)\GOG Galaxy\Games\Game\Game.exe",
            r"C:\Amazon Games\Library\Game\Game.exe",
            r"C:\Users\u\AppData\Roaming\itch\apps\game\game.exe",
            r"D:\Rockstar Games\Grand Theft Auto V\PlayGTAV.exe",
        ] {
            assert!(in_library(path), "{path}");
        }
        for path in [
            r"C:\Program Files\Tool\Tool.exe",
            r"C:\Users\u\Saved Games\Tool.exe",
            r"C:\Users\u\Documents\My Games\Tool.exe",
            // The file itself is not a folder.
            r"C:\Tools\games",
            "",
        ] {
            assert!(!in_library(path), "{path}");
        }
    }

    #[test]
    fn a_launcher_is_found_among_the_parents() {
        let p = |pid, parent, exe: &str| Process {
            pid,
            parent,
            exe: exe.into(),
        };
        let list = [
            p(1, 0, "explorer.exe"),
            p(10, 1, "Steam.exe"),
            p(20, 10, "start_protected_game.exe"),
            p(30, 20, "Game.exe"),
            p(40, 1, "Tool.exe"),
            p(50, 50, "Loop.exe"),
            p(60, 61, "A.exe"),
            p(61, 60, "B.exe"),
            p(70, 1, "AniimoLauncher.exe"),
            p(71, 70, "Aniimo.exe"),
            p(80, 1, "PowerToys.PowerLauncher.exe"),
            p(81, 80, "Tool.exe"),
            p(90, 1, "Flow.Launcher.exe"),
            p(91, 90, "Tool.exe"),
        ];
        assert_eq!(launcher_of(&list, 30).as_deref(), Some("steam.exe"));
        assert_eq!(launcher_of(&list, 40), None);
        assert_eq!(launcher_of(&list, 50), None);
        // A parent cycle ends at the depth limit.
        assert_eq!(launcher_of(&list, 60), None);
        assert_eq!(launcher_of(&list, 99), None);
        // A game started from a frontend's full-screen menu.
        let frontend = [p(100, 1, "BigBox.exe"), p(101, 100, "Dolphin.exe")];
        assert_eq!(launcher_of(&frontend, 101).as_deref(), Some("bigbox.exe"));
        // A game's own launcher, by its name; an app launcher is not one.
        assert_eq!(
            launcher_of(&list, 71).as_deref(),
            Some("aniimolauncher.exe")
        );
        assert_eq!(launcher_of(&list, 81), None);
        assert_eq!(launcher_of(&list, 91), None);
    }

    #[test]
    fn windows_game_list_is_matched_by_path() {
        let listed = vec![r"D:\Games\BloonsTD6\BloonsTD6.exe".to_owned()];
        assert!(is_listed(r"d:\games\bloonstd6\bloonstd6.EXE", &listed));
        assert!(!is_listed(r"D:\Games\Other\Other.exe", &listed));
        assert!(!is_listed("", &listed));
    }

    /// Numbers measured on a 2560x1440 monitor with an auto-hiding taskbar.
    #[test]
    fn a_maximized_app_is_not_fullscreen_but_a_borderless_game_is() {
        let monitor = Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let maximized_app = Geometry {
            window: Rect {
                left: -8,
                top: -8,
                right: 2568,
                bottom: 1448,
            },
            monitor,
            maximized: true,
            framed: true,
        };
        assert!(!covers_monitor(&maximized_app));
        assert!(is_large(&maximized_app));
        let borderless_game = Geometry {
            window: monitor,
            monitor,
            maximized: false,
            framed: false,
        };
        assert!(covers_monitor(&borderless_game));
        // Some games maximize a frameless window; that still fills the screen.
        assert!(covers_monitor(&Geometry {
            maximized: true,
            ..borderless_game
        }));
        // A frameless window smaller than the screen is windowed.
        let smaller = Rect {
            right: 1920,
            bottom: 1080,
            ..monitor
        };
        let windowed = Geometry {
            window: smaller,
            ..borderless_game
        };
        assert!(!covers_monitor(&windowed));
        // 1920 by 1080 on 2560 by 1440 is three quarters: large.
        assert!(is_large(&windowed));
        // A 1280 by 720 launcher is not.
        let launcher = Geometry {
            window: Rect {
                left: 640,
                top: 360,
                right: 1920,
                bottom: 1080,
            },
            ..borderless_game
        };
        assert!(!is_large(&launcher));
        // Only the part on the monitor counts.
        let off = Geometry {
            window: Rect {
                left: 1280,
                ..monitor
            },
            ..borderless_game
        };
        assert!(!is_large(&off));
        // A second monitor left of and below the first.
        let left = Rect {
            left: -1920,
            top: 182,
            right: 0,
            bottom: 1262,
        };
        assert!(covers_monitor(&Geometry {
            window: left,
            monitor: left,
            maximized: false,
            framed: false,
        }));
        assert!(!is_large(&Geometry::default()));
    }

    #[test]
    fn retarget_takes_anything_but_the_shell_overlays_and_glint() {
        assert!(can_retarget(&window("notepad.exe", false)));
        assert!(!can_retarget(&window("glint-app.exe", true)));
        let desktop = Foreground {
            shell: true,
            ..window("explorer.exe", true)
        };
        assert!(!can_retarget(&desktop));
        let overlay = Foreground {
            overlay: true,
            ..window("Overlay.exe", true)
        };
        assert!(!can_retarget(&overlay));
    }
}
