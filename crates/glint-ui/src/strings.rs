//! Every user-visible string in Glint.
//!
//! Text is a last resort. Each string needs a `// why:` line directly above it saying
//! why no icon, layout or motion can replace it; a test below fails otherwise. Adding a
//! string means justifying it here. Terminal output of `glint` (the CLI) is a
//! developer tool's interface and is not listed.

/// The product name.
// why: the tray icon is an icon-only control; its tooltip carries its name.
pub const APP_NAME: &str = "Glint";

/// The intro's greeting, written in light on every launch.
// why: the one moment Glint speaks, a welcome no icon or motion
// carries; it is written as the mark is drawn, and explains nothing.
pub const WELCOME_BACK: &str = "Welcome back";

/// The export page's formats: the clip's own, every stretch it can copied as it
/// is.
// why: beside H.264, HEVC and AV1 it is the one format with no codec's name: the
// clip's own, whatever it was recorded in, at its own quality.
pub const ORIGINAL: &str = "Original";

/// The export page's destinations: a file on this PC, beside the share presets.
// why: the presets carry the names they were given; this one entry has no
// preset behind it, and its glyph (a box with an arrow out) names exporting, not
// where the file goes.
pub const FILE: &str = "File";

/// The export page: the render's format.
// why: the setting's standard name, as Premiere's export names it;
// Original, H.264, HEVC and AV1 under no name would not say what they choose.
pub const FORMAT: &str = "Format";

/// The editor's export button, and the panel's action that renders.
// why: the view's one primary action; its glyph alone (a box with an arrow out)
// reads as share or open as readily as export, and a button that plainly opens
// the export was asked for.
pub const EXPORT: &str = "Export";

/// Tooltip: the export panel's shape that keeps the whole picture, uncropped.
// why: its glyph (a picture) sits beside three ratios; without a name it could
// read as "add a picture".
pub const WHOLE: &str = "Full";

/// Tray menu: stop capturing.
// why: a tray's menu names its entries; no icon alone says "stop recording".
pub const TRAY_PAUSE: &str = "Pause";

/// Tray menu: capture again.
// why: the counterpart of Pause, shown in its place while paused.
pub const TRAY_RESUME: &str = "Resume";

/// Tray menu: open Glint.
// why: a tray's menu is where Windows looks for a way back into an app; beside
// Glint's own glint the verb alone says which.
pub const TRAY_OPEN: &str = "Open";

/// Tray menu: the clips, shown in Glint or in File Explorer (a flyout).
// why: it names the same place as the app's Clips tab; the flyout says where.
pub const TRAY_CLIPS: &str = "Clips";

/// Tray menu, Clips' flyout: the clip folder in File Explorer.
// why: the app's own name, which no one word replaces; beside Glint
// in the flyout, it says the clips open in Windows' file manager instead.
pub const TRAY_EXPLORER: &str = "File Explorer";

/// Tray menu: stop the service.
// why: the only way to end the background service short of Task Manager.
pub const TRAY_QUIT: &str = "Quit";

/// Overlay: a save failed because the disk is full; and the export's button, when
/// that is why the last one failed.
// why: the one failure that needs the player to act (free space), and no glyph
// says which action; a short word is allowed for failures that need one.
pub const DISK_FULL: &str = "Disk full";

/// Overlay: the unit after the free space on the clips drive.
// why: a bare number of free space is ambiguous (GB? %?); the unit makes it a
// quantity without a sentence.
pub const GIGABYTES: &str = "GB";

/// The end of a name cut short to fit: the overlay's game name beside the catch
/// ring; in the player, a track's device name beside its buttons and the clip's
/// title beside the star.
// why: a name cut without a mark reads as the whole name; the ellipsis says more
// was there.
pub const ELLIPSIS: &str = "…";

/// A readout with no figure: nothing measures it here, or (on a faint row) what it
/// measures is not running. System's Performance page; elsewhere, a value unknown.
// why: a figure not measured shows a dash, never 0 and never a blank, so a
// readout's place stays and nobody reads "nothing" as "none".
pub const UNKNOWN: &str = "\u{2014}";

/// A readout whose first sample is awaited: capture has only just begun.
// why: a dash says nothing measures it; a figure still coming is another state, and
// the ellipsis, "more to come", tells it apart without a word.
pub const MEASURING: &str = "\u{2026}";

/// The unit after a load or a share (the System tab's readouts).
// why: a glyph says what is measured but not on which scale; a bare number beside
// it could be a temperature or a count.
pub const PERCENT: &str = "%";

/// The unit after a time per frame or a delay (the System tab's readouts).
// why: a glyph says time, not which unit; per-frame costs are read in ms and a
// bare "1.4" could be anything.
pub const MILLISECONDS: &str = "ms";

/// System: the unit after how long an overlay event stays.
// why: the hourglass says duration; a bare "2.5" beside a slider reads as a
// level, not a time.
pub const SECONDS: &str = "s";

/// System: the unit after the buffer's memory cap and the service's memory.
// why: the memory glyph says what is measured, not the unit; a bare "1024" could be
// MB, GB or a count of clips.
pub const MEGABYTES: &str = "MB";

/// System: the unit after the age at which old clips are cleaned up.
// why: the bin glyph says clean-up but not after how long; a bare "30" beside it
// reads as a count of clips or of gigabytes.
pub const DAYS: &str = "d";

/// The program picker's file-type filter (System's app tracks and game lists).
// why: the Windows file dialog shows every filter by name in its type list; a
// filter without a name shows blank there.
pub const PROGRAMS: &str = "Programs";

/// The setup's one message, when installing fails. Its action is the box's
/// Retry, which Windows names.
// why: the setup has no window; without a message a failed install looks like
// nothing happened, and the user cannot know to try again.
pub const SETUP_FAILED: &str = "Glint could not be installed.";

/// The uninstaller's one message, when removing fails. Its action is the
/// box's Retry, which Windows names.
// why: Settings > Apps shows nothing when an uninstaller fails; this is the only
// way the user learns Glint is still there.
pub const UNINSTALL_FAILED: &str = "Glint could not be removed.";

/// Clips: the day group of clips taken today.
// why: clips are grouped by day as Today, Yesterday, then dates; a bare date
// for today makes the reader work out that it is today.
pub const TODAY: &str = "Today";

/// Clips: the day group of clips taken yesterday.
// why: the second of the relative day names; see TODAY.
pub const YESTERDAY: &str = "Yesterday";

/// Clips: the months, shortened, in a card's date.
// why: a card says when its clip was taken; a month's name reads at a glance where
// "2026-12-01" reads as a file name.
pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Clips: a card's time before noon.
// why: a clip's time of day tells clips of one day apart; the hours are written as
// people say them, so the half of the day has to be named.
pub const AM: &str = "AM";

/// Clips: a card's time from noon.
// why: the other half of the day; see AM.
pub const PM: &str = "PM";

/// Editor: a transition's menu, the plain cut. The menu names each blend
/// because no glyph alone tells a dissolve from a dip.
// why: the standard name of the edit, one word.
pub const CUT: &str = "Cut";

/// Editor: a transition's menu, the cross dissolve.
// why: the standard name of the transition, one word.
pub const DISSOLVE: &str = "Dissolve";

/// Editor: a transition's menu, the dip to black (a fade beside black).
// why: the standard name of the transition, one word.
pub const DIP: &str = "Dip";

/// Editor: the selected piece's switch that keeps its sound's pitch at another
/// speed; lit while kept, else the pitch moves with the speed, as tape's.
// why: no glyph says "pitch" without a music note reading as the sound itself;
// the word is the setting's standard name.
pub const PITCH: &str = "Pitch";

/// Player: after a playback speed, as in 0.5×; and between a size's width and
/// height, as in 1920 × 1080 (the encoder's line, what an export makes).
// why: a bare 0.5 beside the transport reads as a time or a level; the sign makes
// it a rate. Two bare numbers side by side are not read as a size.
pub const TIMES: &str = "×";

/// The image picker's file-type filter (Studio's image sources).
// why: the Windows file dialog shows every filter by name in its type list; a
// filter without a name shows blank there.
pub const IMAGE_FILES: &str = "Images";

/// The video picker's file-type filter (Studio's video sources).
// why: see IMAGE_FILES.
pub const VIDEO_FILES: &str = "Videos";

/// Studio: the profile every game without its own follows, as the chooser lists it
/// and as the panel's title while it is edited.
// why: the default profile has no game to name it, and a glyph alone in a list of
// game names was unclear.
pub const DEFAULT_PROFILE: &str = "Default";

/// Studio: the game source, in the source list and on its add chip.
// why: Studio's layers could not be told apart by glyph alone; one
// noun names each kind.
pub const SOURCE_GAME: &str = "Game";

/// Studio: the camera source, in the source list and on its add chip.
// why: see SOURCE_GAME.
pub const SOURCE_CAMERA: &str = "Camera";

/// Studio: the add chip for an image source. A listed image shows its file
/// name instead.
// why: see SOURCE_GAME; a plus beside a picture glyph read as adding a screenshot.
pub const SOURCE_IMAGE: &str = "Image";

/// Studio: a display source, in the source list and on its add chip. A
/// display other than the main one adds its number.
// why: see SOURCE_GAME; a monitor glyph alone could be read as the game's window.
pub const SOURCE_DISPLAY: &str = "Display";

/// Studio: the add chip for a window source. A listed window shows its
/// app's name instead.
// why: see SOURCE_GAME; a framed window glyph alone reads as any window or tab.
pub const SOURCE_WINDOW: &str = "Window";

/// Studio: a color source, in the source list and on its add chip.
// why: see SOURCE_GAME; a drop glyph alone could be read as a filter or a tint.
pub const SOURCE_COLOR: &str = "Color";

/// Studio: a text source, in the source list and on its add chip, and the
/// words a new one shows until they are typed over (chosen, so the first key
/// replaces them).
// why: see SOURCE_GAME; a new text needs words to have a size and a place.
pub const SOURCE_TEXT: &str = "Text";

/// Studio: a video capture device source (a camera or capture card), on its add chip
/// and in the source list until it has the device's name.
// why: see SOURCE_GAME.
pub const SOURCE_DEVICE: &str = "Device";

/// Studio: the add chip for an app's sound: opens the apps with
/// sound open, each recorded on a track of its own.
// why: see SOURCE_GAME; a speaker glyph alone reads as the volume or mute.
pub const SOURCE_SOUND: &str = "Sound";

/// Studio: a video file source, in the source list and on its add chip.
// why: see SOURCE_GAME.
pub const SOURCE_VIDEO: &str = "Video";

/// Studio: a slideshow source, in the source list and on its add chip.
// why: see SOURCE_GAME.
pub const SOURCE_SLIDESHOW: &str = "Slideshow";

/// Studio: how long each of a slideshow's pictures shows, beside its choices of
/// seconds.
// why: a row of seconds alone does not say what they pace.
pub const SLIDES_INTERVAL: &str = "Interval";

/// Studio: a slideshow's shuffled order, beside its switch.
// why: a switch alone does not say what it turns on.
pub const SLIDES_SHUFFLE: &str = "Shuffle";

/// Studio: a text source's look, beside its switch.
// why: a switch alone does not say what it turns on.
pub const TEXT_BOLD: &str = "Bold";

/// Studio: see TEXT_BOLD.
// why: see TEXT_BOLD.
pub const TEXT_OUTLINE: &str = "Outline";

/// Studio: see TEXT_BOLD.
// why: see TEXT_BOLD.
pub const TEXT_SHADOW: &str = "Shadow";

/// Studio: the selected source's opacity slider.
// why: a bare slider under the shapes said nothing about what it changes.
pub const OPACITY: &str = "Opacity";

/// Studio: the clip's output size (a cold setting); the export page: the
/// size cap a place offers.
// why: 1080 and 720 beside a restart glyph did not read as the clip's size.
pub const SIZE: &str = "Size";

/// Studio: the clip's frame rate (a cold setting).
// why: 30 and 60 alone read as seconds as easily as frames per second.
pub const FPS: &str = "FPS";

/// Studio: the output size that follows the game window's own.
// why: its glyph was unclear; a gamer's word for the display's own size, what
// every game records at unless a height is set.
pub const NATIVE: &str = "Native";

/// Studio: the live preview's rate. The overlay page: its canvas's play
/// button's tip.
// why: numbers alone beside Size and FPS read as another output setting; it names
// what they set. On the overlay's canvas, a play glyph alone could play a clip; the
// one noun says it plays the overlay as it will show.
pub const PREVIEW: &str = "Preview";

/// A tab: Studio, where the clip's look is made.
// why: the tab icons alone were unclear; one word names each.
pub const STUDIO: &str = "Studio";

/// A tab: Clips, the library.
// why: as Studio's; the tray menu's Clips names the same place.
pub const CLIPS: &str = "Clips";

/// A tab: System, the settings.
// why: as Studio's; a gear reads as settings to some and as a machine to others.
pub const SYSTEM: &str = "System";

/// System: the Island arrangement.
// why: the arrangement's name; a window sketch alone does not say which
// arrangement it is.
pub const ISLAND: &str = "Island";

/// System: the Rail arrangement.
// why: as Island's.
pub const RAIL: &str = "Rail";

/// System: the Docks arrangement.
// why: as Island's.
pub const DOCKS: &str = "Docks";

/// System: Studio's list of sources, shown or hidden.
// why: a toggle for a panel must name which panel, and no glyph says "every source,
// picture and sound"; Sources is what OBS and every streaming tool call this list.
pub const SOURCES: &str = "Sources";

/// Studio: the selected strip's six clip tracks, beside the numbers that put it in
/// each.
// why: six numbered buttons alone could be anything (scenes, channels, presets); one
// noun says they are the clip's tracks. The row itself shows only the tracks in use.
pub const TRACKS: &str = "Tracks";

/// Studio: the selected mixer strip's switch that folds its two sides into one.
// why: no glyph says "one channel"; Mono is the setting's standard name in every
// mixer.
pub const MONO: &str = "Mono";

/// Studio: the camera's list: whether the camera is also a video of its own.
// why: a bare switch cannot say what it turns on, and "File" alone reads as a choice
// of one; its tip says the rest.
pub const SEPARATE_FILE: &str = "Separate file";

/// Studio: the game's strip, with no game running: whether everything the PC plays
/// is recorded with the desktop.
// why: a bare switch cannot say what it turns on; Desktop names whose sound it is,
// as the capture it goes with is named.
pub const DESKTOP_SOUND: &str = "Desktop";

/// Studio: the selected strip's slider between left and right.
// why: a centered slider alone reads as any value; Balance is the setting's
// standard name.
pub const BALANCE: &str = "Balance";

/// Studio: the selected strip's delay, in ms (OBS's sync offset; it only delays).
// why: a number in ms could be any time; one noun names what it does.
pub const DELAY: &str = "Delay";

/// Studio: a strip's settings are the mixer every game shares, against the edited
/// game's own (its name is the other choice).
// why: the choice between the shared mixer and one game's needs words: there is no
// glyph for "every game", and the other side is the game's name.
pub const ALL_GAMES: &str = "All games";

/// Studio: the unit after a fader's gain.
// why: a bare "-6.0" beside a meter could be any unit; gain is read in dB.
pub const DB: &str = "dB";

/// Studio: a fader all the way down, off.
// why: silence has no number in dB; minus infinity is how every mixer writes it.
pub const SILENT_DB: &str = "\u{2212}\u{221E}";

/// Studio: a minus sign before a fader's gain below 0 dB (U+2212, as wide as the
/// plus).
// why: a hyphen is narrower than the digits and the plus sign, so values jumped.
pub const MINUS: &str = "\u{2212}";

/// System: the settings pages. Each names its page in the list.
// why: ten pages of settings cannot be told apart by glyphs alone; a settings list
// names its pages in every desktop app.
pub const PAGE_GENERAL: &str = "General";

/// System: the video page (size, rate, capture).
// why: as General's.
pub const PAGE_VIDEO: &str = "Video";

/// System: the encoder page.
// why: as General's.
pub const PAGE_ENCODER: &str = "Encoder";

/// System: the audio page.
// why: as General's.
pub const PAGE_AUDIO: &str = "Audio";

/// System: the hotkeys page.
// why: as General's.
pub const PAGE_HOTKEYS: &str = "Hotkeys";

/// System: the overlay page.
// why: as General's.
pub const PAGE_OVERLAY: &str = "Overlay";

/// System: the storage page.
// why: as General's.
pub const PAGE_STORAGE: &str = "Storage";

/// System: the games page (always and never recorded).
// why: as General's.
pub const PAGE_GAMES: &str = "Games";

/// System: the window page (arrangement and panels).
// why: as General's.
pub const PAGE_WINDOW: &str = "Window";

/// System: the performance page (the service's priority and what capture costs).
// why: as General's.
pub const PAGE_PERFORMANCE: &str = "Performance";

/// A setting: start Glint with Windows.
// why: a setting's row names its setting; a power glyph alone reads as
// "quit".
pub const STARTUP: &str = "Start with Windows";

/// The welcome's offer to start with Windows.
// why: without it nothing is recorded after a restart until Glint is opened, which
// no switch can show.
pub const STARTUP_OFFER: &str = "Records your games automatically, with no need to open Glint.";

/// A setting: check for updates.
// why: as Start with Windows'.
pub const UPDATES: &str = "Updates";

/// A setting: the cues' master volume.
// why: as Start with Windows'; "Volume" alone would read as a track's.
pub const SOUNDS: &str = "Sounds";

/// A setting: the webhook address.
// why: as Start with Windows'.
pub const WEBHOOK: &str = "Webhook";

/// A setting: the logs folder.
// why: as Start with Windows'.
pub const LOGS: &str = "Logs";

/// A setting: the recorded size, and the export page's.
// why: the setting's standard name.
pub const RESOLUTION: &str = "Resolution";

/// A setting: frames per second, and the export page's.
// why: the setting's standard name.
pub const FRAME_RATE: &str = "Frame rate";

/// A setting: what is captured, the window or the monitor.
// why: as Resolution's.
pub const CAPTURE: &str = "Capture";

/// A choice: capture only the game's window.
// why: a choice in a segmented control names itself; two screen sketches are not
// told apart at a glance.
pub const CAPTURE_WINDOW: &str = "Window";

/// A choice: capture the whole monitor.
// why: as Window's.
pub const CAPTURE_MONITOR: &str = "Monitor";

/// A setting: record the mouse cursor.
// why: as Resolution's.
pub const CURSOR: &str = "Cursor";

/// A setting: capture the desktop when no game runs.
// why: as Resolution's: the setting's standard name; "Desktop" alone
// read as a third way to capture a game, beside Window and Monitor.
pub const DESKTOP_CAPTURE: &str = "Desktop capture";

/// A setting: which video encoder records.
// why: as Resolution's; the page also holds the stream's settings, so the row
// names its own.
pub const ENCODER: &str = "Encoder";

/// A choice: AMD's hardware encoder.
// why: as H.264's: the name AMD gives it, as every recorder lists it.
pub const AMF: &str = "AMF";

/// A choice: NVIDIA's hardware encoder.
// why: as AMF's.
pub const NVENC: &str = "NVENC";

/// A choice: Intel's hardware encoder.
// why: as AMF's; two words, as Intel writes it.
pub const QUICK_SYNC: &str = "Quick Sync";

/// A choice: Windows' software H.264 encoder, on the processor.
// why: the encoder has no product name; what it runs on tells it from the GPUs'.
pub const SOFTWARE: &str = "Software";

/// A choice: x264, from the x264 or ffmpeg the user installed.
// why: the encoder's own name, as every recorder lists it.
pub const X264: &str = "x264";

/// A setting: the video codec.
// why: as Resolution's.
pub const CODEC: &str = "Codec";

/// A setting: CBR, VBR, CQP or QVBR.
// why: as Resolution's; two words, as every encoder names it.
pub const RATE_CONTROL: &str = "Rate control";

/// A setting: the target bitrate.
// why: as Resolution's.
pub const BITRATE: &str = "Bitrate";

/// A setting: CQP's quantizer.
// why: as Resolution's; "QP" is the encoders' own name for it.
pub const QP: &str = "QP";

/// A setting: seconds between keyframes.
// why: as Resolution's.
pub const KEYFRAME: &str = "Keyframe interval";

/// A setting: the highest bitrate VBR and QVBR may reach.
// why: as Rate control's: the setting's standard name; "Bitrate" twice
// on one card would not say which is which.
pub const MAX_BITRATE: &str = "Max bitrate";

/// A setting: QVBR's quality level, and the export page's
/// bitrate.
// why: as Resolution's.
pub const QUALITY_LEVEL: &str = "Quality";

/// A setting: how hard the encoder works on each frame.
// why: as Resolution's; every encoder calls it the preset.
pub const PRESET: &str = "Preset";

/// A setting: the H.264 profile.
// why: as Resolution's.
pub const PROFILE: &str = "Profile";

/// A setting: the encoder reads ahead to spend bits where they show.
// why: as Rate control's: OBS's standard name for it.
pub const LOOK_AHEAD: &str = "Look-ahead";

/// A setting: fewer bits where the eye misses them.
// why: as Rate control's: OBS's standard name for it; no one word says
// it.
pub const PSYCHO_VISUAL: &str = "Psycho-visual tuning";

/// A choice: the fastest preset.
// why: a preset has no glyph; its name is the choice, as the encoders name it.
pub const SPEED: &str = "Speed";

/// A choice: the middle preset.
// why: as Speed's.
pub const BALANCED: &str = "Balanced";

/// A choice: the slower, better preset.
// why: as Speed's.
pub const QUALITY: &str = "Quality";

/// A choice: the slowest, best preset.
// why: as Speed's; two words, as the encoders name it.
pub const HIGH_QUALITY: &str = "High quality";

/// A choice: H.264's Baseline profile.
// why: as Speed's: a profile's own name.
pub const BASELINE: &str = "Baseline";

/// A choice: H.264's Main profile.
// why: as Baseline's.
pub const MAIN: &str = "Main";

/// A choice: H.264's High profile, and the highest priority offered.
// why: as Baseline's; for the priority, Windows' own name for the class.
pub const HIGH: &str = "High";

/// A setting: how the game is resampled into a smaller output, and every other
/// source drawn at another size.
// why: no single word names it; OBS's standard name for it.
pub const DOWNSCALE_FILTER: &str = "Downscale filter";

/// A choice: the four-pixel blend, fastest.
// why: the filter's own name, as every video tool lists it.
pub const BILINEAR: &str = "Bilinear";

/// A choice: Catmull-Rom over what each pixel covers.
// why: as Bilinear's.
pub const BICUBIC: &str = "Bicubic";

/// A choice: three-lobed Lanczos, sharpest.
// why: as Bilinear's.
pub const LANCZOS: &str = "Lanczos";

/// A choice: the mean of the area each pixel covers.
// why: as Bilinear's; OBS calls it Area.
pub const AREA: &str = "Area";

/// A setting: the color space the output declares.
// why: no single word names it; its standard name, as OBS shows it.
pub const COLOR_SPACE: &str = "Color space";

/// A setting: limited or full range.
// why: as Color space's.
pub const COLOR_RANGE: &str = "Color range";

/// A choice: BT.709 with the sRGB transfer, how a game's pixels are meant.
// why: the standard's own name, as OBS lists it.
pub const SRGB: &str = "sRGB";

/// A choice: BT.709 throughout, what players assume.
// why: as sRGB's; OBS writes it "Rec. 709".
pub const REC_709: &str = "Rec. 709";

/// A choice: 16 to 235, what every player expects.
// why: the range's standard name.
pub const LIMITED: &str = "Limited";

/// A choice: 0 to 255.
// why: as Limited's.
pub const FULL: &str = "Full";

/// A choice: H.264.
// why: a codec has no glyph; its name is the choice.
pub const H264: &str = "H.264";

/// A choice: HEVC.
// why: as H.264's.
pub const HEVC: &str = "HEVC";

/// A choice: AV1.
// why: as H.264's.
pub const AV1: &str = "AV1";

/// A choice: constant bitrate.
// why: as H.264's; the encoders' own abbreviation.
pub const CBR: &str = "CBR";

/// A choice: variable bitrate.
// why: as CBR's.
pub const VBR: &str = "VBR";

/// A choice: constant quantizer.
// why: as CBR's.
pub const CQP: &str = "CQP";

/// A choice: quality-defined variable bitrate.
// why: as CBR's.
pub const QVBR: &str = "QVBR";

/// A value: the bitrate picked from the size and rate.
// why: a value of 0 means "picked for you"; a number would be wrong and a blank
// would look broken.
pub const AUTO: &str = "Auto";

/// A value: clean-up off.
// why: as Auto's, for an age of 0.
pub const OFF: &str = "Off";

/// A value: a game's size or rate left to System's.
// why: as Auto's: a game's 0 follows the System tab, which this names.
pub const FROM_SYSTEM: &str = "System";

/// A unit: frames per second.
// why: a bare number beside a rate could be anything; the unit says what it counts.
pub const FPS_UNIT: &str = "fps";

/// A unit: kilobits per second.
// why: as fps'.
pub const KBPS: &str = "kbps";

/// A unit: megabits per second, an export's bitrate.
// why: as fps'.
pub const MBPS: &str = "Mbps";

/// Before a size not known until it is made.
// why: without it an estimate would read as a promise.
pub const ABOUT: &str = "~";

/// A unit: a height in lines, as in 1080p.
// why: as fps'; "1080p" is how sizes are named.
pub const LINES: &str = "p";

/// A setting: a save hotkey and its length.
// why: a setting's row names its setting; both save rows say Save, and their
// lengths beside them tell them apart.
pub const SAVE: &str = "Save";

/// A setting: the screenshot hotkey, and its event over a game.
// why: a picture icon could be the gallery; the keycap beside it is what is set.
pub const SCREENSHOT: &str = "Screenshot";

/// A setting: how long a clip goes on past its press.
// why: a length beside a switch; no icon says which side of the press it is on.
pub const AFTER: &str = "After";

/// A setting: a save length for each game.
// why: the games listed under it are its icons; the switch over them needs a name.
pub const PER_GAME: &str = "Per game";

/// Storage: the room clips and exports take.
// why: a figure over the games' own; without it the sum has no name.
pub const USED: &str = "Used";

/// A setting: the marker hotkey.
// why: as Save's.
pub const MARKER: &str = "Marker";

/// A setting: the retarget hotkey.
// why: as Save's.
pub const RETARGET: &str = "Retarget";

/// A setting: the next and the previous scene hotkeys, told apart by their
/// glyphs, as the two save hotkeys are.
// why: as Save's.
pub const SCENE: &str = "Scene";

/// A setting: the overlay shown at all.
// why: a setting's row names its setting; the page is named Overlay.
pub const SHOW: &str = "Show";

/// A setting: the mini HUD.
// why: as Show's; HUD is its standard name.
pub const HUD: &str = "HUD";

/// A setting: saved clips round an orbit in the overlay's corner.
// why: as Show's; Orbit is Glint's own name for it, one noun.
pub const ORBIT: &str = "Orbit";

/// A setting: a save arrives as Convergence.
// why: as Show's; Convergence is Glint's own name for it, one noun.
pub const CONVERGENCE: &str = "Convergence";

/// A setting: the keys that make the overlay take clicks.
// why: as Show's.
pub const INTERACT: &str = "Interact";

/// A setting: how long the overlay stays.
// why: as Show's.
pub const DURATION: &str = "Duration";

// The overlay's events, each a row with its switch on the Overlay page: the
// glyph is the one its chip shows over a game, and the name says which event it is,
// since fourteen glyphs alone could not be told apart. Each is its event's standard
// name.

/// An event: the save hotkey was pressed.
// why: names the event its switch shows or hides.
pub const EVENT_PRESSED: &str = "Hotkey";
/// An event: a clip was saved.
// why: as Hotkey's.
pub const EVENT_SAVED: &str = "Saved";
/// An event: a clip could not be saved.
// why: as Hotkey's.
pub const EVENT_FAILED: &str = "Failed";
/// An event: a game was found and capture armed.
// why: as Hotkey's.
pub const EVENT_ARMED: &str = "Armed";
/// An event: capture moved to another window.
// why: as Hotkey's.
pub const EVENT_RETARGET: &str = "Retargeted";
/// An event: the focused window is not the one captured.
// why: as Hotkey's.
pub const EVENT_WRONG_TARGET: &str = "Wrong window";
/// An event: the game's window could not be captured; its display is offered.
// why: as Hotkey's.
pub const EVENT_DISPLAY: &str = "Capture failed";
/// An event: the buffer holds enough to save.
// why: as Hotkey's.
pub const EVENT_READY: &str = "Ready";
/// An event: the buffer was cleared (a cold change).
// why: as Hotkey's.
pub const EVENT_RESET: &str = "Buffer reset";
/// An event: the microphone was muted or unmuted.
// why: as Hotkey's.
pub const EVENT_MIC: &str = "Mic muted";
/// An event: the camera was turned on or off.
// why: as Hotkey's.
pub const EVENT_WEBCAM: &str = "Camera";
/// An event: the game's track has been silent.
// why: as Hotkey's.
pub const EVENT_SILENT: &str = "Silent game";
/// An event: the clips' drive is nearly full.
// why: as Hotkey's.
pub const EVENT_LOW_DISK: &str = "Low disk";
/// An event: frames were dropped.
// why: as Hotkey's.
pub const EVENT_DROPPED: &str = "Dropped frames";
/// An event: capture stopped delivering frames.
// why: as Hotkey's.
pub const EVENT_STALLED: &str = "Stalled";

/// A setting: the clips folder.
// why: as Show's.
pub const FOLDER: &str = "Folder";

/// A setting: the replay buffer's length.
// why: as Show's; the setting's standard name.
pub const BUFFER: &str = "Replay buffer";

/// A setting: the buffer's memory cap; a readout: the service's memory.
// why: as Show's.
pub const MEMORY: &str = "Memory";

/// A setting: Glint opens on the clips of the game played.
// why: what is done with them; its tip says when.
pub const REVIEW: &str = "Review";

/// A setting: how long the buffer is kept once capture stops.
// why: one verb names it beside the buffer's length and memory; its tip says when.
pub const KEEP: &str = "Keep";

/// A setting: old clips cleaned up, on or off.
// why: as Show's.
pub const CLEAN_UP: &str = "Clean up";

/// The clean-up's age limit.
// why: under Clean up, one noun names the limit; its value says how long.
pub const AGE: &str = "Age";

/// A setting: games always recorded.
// why: as Show's; a list of programs needs to say what happens to them.
pub const RECORD: &str = "Record";

/// A setting: programs never recorded.
// why: as Record's.
pub const IGNORE: &str = "Ignore";

/// A setting: games captured by their display, not their window.
// why: as Record's.
pub const BY_DISPLAY: &str = "Display";

/// A setting: the set of colors.
// why: what every program calls it.
pub const THEME: &str = "Theme";

/// A theme: navy and mint.
// why: a set of colors has no other name; each is one word for what it looks like.
pub const MIDNIGHT: &str = "Midnight";

/// A theme: teal and pale blue.
// why: as Midnight's.
pub const ICE: &str = "Ice";

/// A theme: plum and lilac.
// why: as Midnight's.
pub const VIOLET: &str = "Violet";

/// A theme: wine and petal.
// why: as Midnight's.
pub const ROSE: &str = "Rose";

/// A theme: charcoal and coral.
// why: as Midnight's.
pub const EMBER: &str = "Ember";

/// A theme: slate and silver.
// why: as Midnight's.
pub const GRAPHITE: &str = "Graphite";

/// A setting: dark or light.
// why: Windows' own name for it ("Choose your mode").
pub const MODE: &str = "Mode";

/// Dark or light as Windows' apps are.
// why: the choice follows Windows' own; its name says whose.
pub const WINDOWS: &str = "Windows";

/// Always dark.
// why: as Windows names it.
pub const DARK: &str = "Dark";

/// Always light.
// why: as Windows names it.
pub const LIGHT: &str = "Light";

/// A setting: the typeface of the app's words.
// why: what every program calls it.
pub const FONT: &str = "Font";

/// A setting: the window's arrangement.
// why: as Show's.
pub const LAYOUT: &str = "Layout";

/// How the Island opens: on a press. The setting's row is
/// named `ISLAND`.
// why: the two ways differ only in the gesture; one word names each, as a
// segment's part.
pub const CLICK: &str = "Click";

/// How the Island opens: the pointer resting on it.
// why: as Click's.
pub const HOVER: &str = "Hover";

/// System, Window: Studio's peak meters, and when they run.
// why: a row of segments needs its subject named; Meters is what every mixer calls
// them.
pub const METERS: &str = "Meters";

/// System, Window: Studio's canvas, and when its preview runs.
// why: as Meters'; Canvas is Studio's own name for it.
pub const CANVAS: &str = "Canvas";

/// When a part of Studio runs: only while Glint has focus.
// why: the two choices differ only in when; one word names each, as a segment's
// part.
pub const FOCUSED: &str = "Focused";

/// When a part of Studio runs: with Glint in the background too.
// why: as Focused's.
pub const ALWAYS: &str = "Always";

/// A track: the microphone.
// why: a track's row names it when no device name is known.
pub const MIC: &str = "Mic";

/// A setting: which input device the mic records.
// why: Windows' Sound settings name the same choice Input; under the Mic track,
// the word says it picks the device, not the track.
pub const INPUT: &str = "Input";

/// A menu entry: find a program in File Explorer.
// why: the last entry of a game list's add menu, after the games seen; the
// folder glyph beside it alone could read as "open the folder".
pub const BROWSE: &str = "Browse";

/// A value: the mic left to Windows' default input.
// why: Windows' own word for the device it picks; the device's name alone would
// not say it changes when Windows' choice does.
pub const DEFAULT_INPUT: &str = "Default";

/// A readout: the encoder in use.
// why: a readout's row names what it measures.
pub const ENCODER_IN_USE: &str = "Encoder";

/// A readout: the time to compose a frame.
// why: as Encoder's; OBS's name for it.
pub const RENDER: &str = "Render";

/// A readout: the time to hand a frame to the encoder.
// why: as Encoder's.
pub const ENCODE: &str = "Encode";

/// A readout: the encoder engine's load.
// why: as Encoder's.
pub const LOAD: &str = "Load";

/// A readout: frames dropped.
// why: as Encoder's.
pub const DROPPED: &str = "Dropped";

/// A setting: the service's priority on the processor and the graphics card.
// why: Windows' own name for it (Task Manager's "Set priority"); no one word says it
// better.
pub const PRIORITY: &str = "Priority";

/// A choice: the priority any app has.
// why: Windows' own name for the class.
pub const NORMAL: &str = "Normal";

/// A choice: a priority above any app's.
// why: Windows' own name for the class.
pub const ABOVE_NORMAL: &str = "Above normal";

/// Between the facts on the encoder's line (backend, codec, size, rate, bitrate),
/// and on the export panel's line of what a place makes (size, rate, cap).
// why: one mark keeps five facts apart on one line where words would only repeat
// the row's name.
pub const DOT: &str = "·";

/// A readout: the service's share of the processors.
// why: as Encoder's.
pub const CPU: &str = "CPU";

/// Studio's transform: where a source's box sits, in frame pixels.
// why: two bare numbers side by side read as a size as easily as a place.
pub const POSITION: &str = "Position";

/// Studio's transform: how far a source is turned.
// why: a number of degrees alone does not say what turns.
pub const TURN: &str = "Turn";

/// Studio's transform: a source shown the other way round.
// why: the two mirror glyphs together read as alignment without it.
pub const MIRROR: &str = "Mirror";

/// Studio's transform: how a source's picture fills its box (OBS's bounding box).
// why: Fit and Fill alone do not say what is fitted; Bounds is the setting's
// standard name.
pub const BOUNDS: &str = "Bounds";

/// Studio's transform: where in its box a source's picture is held.
// why: a grid of nine dots reads as a pattern, not a choice, without it.
pub const ALIGN: &str = "Align";

/// Studio's transform: a source held still on the canvas.
// why: a switch alone does not say what it holds.
pub const LOCK: &str = "Lock";

/// A bounds value: as large as fits inside the box.
// why: the value's standard name in a menu of them.
pub const FIT: &str = "Fit";

/// A bounds value: as small as covers the box.
// why: as Fit's.
pub const FILL: &str = "Fill";

/// A bounds value: the box's shape exactly.
// why: as Fit's.
pub const STRETCH: &str = "Stretch";

/// A bounds value: as wide as the box.
// why: as Fit's.
pub const WIDTH: &str = "Width";

/// A bounds value: as tall as the box.
// why: as Fit's.
pub const HEIGHT: &str = "Height";

/// A unit: frame pixels, after a transform's place and size.
// why: a place in pixels and one in frame heights read alike without it.
pub const PX: &str = "px";

/// A unit: degrees, after a turn.
// why: the turn's number is in degrees, which its mark says in one character.
pub const DEGREES: &str = "°";

// ---- Right-click menus ------------------------------------------------------------
// A menu's entries are named: a column of glyphs alone would have to be learned one
// by one, and every menu in Windows names its entries. Each name is one verb.

/// A clip's menu: open it in the player.
// why: a menu entry names its action; one verb.
pub const OPEN: &str = "Open";

/// A clip's menu: star it or take its star (checked while starred).
// why: as Open's.
pub const STAR: &str = "Star";

/// A clip's menu: type its title.
// why: as Open's.
pub const RENAME: &str = "Rename";

/// A clip's menu: open it with where it goes chosen.
// why: as Open's.
pub const SHARE: &str = "Share";

/// A clip's menu: put the file on the clipboard, to paste it.
// why: as Open's.
pub const COPY: &str = "Copy";

/// A clip's menu: show the file in Explorer.
// why: as Open's; one word for Windows' "Show in folder".
pub const REVEAL: &str = "Reveal";

/// A clip's menu: to the Recycle Bin, with an undo.
// why: as Open's.
pub const DELETE: &str = "Delete";

/// A source's menu: hide it, or show it again (checked while hidden).
// why: as Open's.
pub const HIDE: &str = "Hide";

/// A source's menu: a layer forward.
// why: as Open's.
pub const FORWARD: &str = "Forward";

/// A source's menu: a layer back.
// why: as Open's.
pub const BACK: &str = "Back";

/// A source's menu: take it out of the scene.
// why: as Open's.
pub const REMOVE: &str = "Remove";

/// A piece's menu: cut it at the playhead (the razor, C).
// why: as Open's.
pub const SPLIT: &str = "Split";

/// A piece's menu: a speed step faster.
// why: as Open's.
pub const FASTER: &str = "Faster";

/// A piece's menu: a speed step slower.
// why: as Open's.
pub const SLOWER: &str = "Slower";

/// A piece's menu: take it out and close up behind it (Shift+Delete).
// why: as Open's; the edit's standard name.
pub const RIPPLE: &str = "Ripple";

/// A title's menu: its words a step bigger.
// why: as Open's.
pub const BIGGER: &str = "Bigger";

/// A title's menu: its words a step smaller.
// why: as Open's.
pub const SMALLER: &str = "Smaller";

// ---- Tooltips -------------------------------------------------------------------
// An icon-only control's name, shown with its key once the pointer rests on it. A
// tooltip names; it never explains. Names that exist above are used as they are.

/// Tooltip: the window's minimize control.
// why: its glyph is a bare line; Windows names it so.
pub const MINIMIZE: &str = "Minimize";

/// Tooltip: the window's maximize control.
// why: its glyph is a bare square; Windows names it so.
pub const MAXIMIZE: &str = "Maximize";

/// Tooltip: the maximized window's restore control.
// why: as Maximize's.
pub const RESTORE: &str = "Restore";

/// Tooltip: the player's full-screen control.
// why: four corners could mean the crop; Full screen is the control's standard name
// in every player.
pub const FULL_SCREEN: &str = "Full screen";

/// Tooltip: the window's close control, and the player's.
// why: as Minimize's.
pub const CLOSE: &str = "Close";

/// Tooltip: a plus that adds (a source, a scene, a program, a game).
// why: a bare plus; where it sits says to what.
pub const ADD: &str = "Add";

/// Tooltip: the library's search field.
// why: an empty field with a glass; the key that reaches it is shown with it.
pub const SEARCH: &str = "Search";

/// Tooltip: the library's arrangement control.
// why: three lines of falling length could be a list or a menu; the word says it
// orders.
pub const SORT: &str = "Sort";

/// Tooltip: the search's clear action in the Island.
// why: a cross beside a query could close the search or clear it; it clears.
pub const CLEAR: &str = "Clear";

/// The arrangement popover: the library in a section per game, or one grid.
// why: no glyph says "grouped by game".
pub const GROUP_BY_GAME: &str = "Group by game";

/// The arrangement popover: the games' orders,
/// each as short as it allows (most recent capture, A to Z, Z to A, most clips,
/// least clips).
// why: an order has no glyph that names it.
pub const GAME_ORDERS: [&str; 5] = ["Most recent", "A–Z", "Z–A", "Most clips", "Least clips"];

/// The arrangement popover: the clips' orders.
// why: as the games' orders.
pub const CLIP_ORDERS: [&str; 5] = [
    "Newest first",
    "Oldest first",
    "Recently viewed",
    "Longest first",
    "Shortest first",
];

/// Tooltip: the library shows starred clips only.
// why: a star alone could mean "star this"; this one filters.
pub const STARRED: &str = "Starred";

/// Tooltip: the library shows exports.
// why: the export glyph alone does not say it filters.
pub const EXPORTS: &str = "Exports";

/// Tooltip: the player's play control.
// why: the key (Space) is the reason to name it.
pub const PLAY: &str = "Play";

/// Tooltip: the player's pause control.
// why: as Play's.
pub const PAUSE: &str = "Pause";

/// Tooltip: the editor's undo.
// why: an arrow alone; the key is the point.
pub const UNDO: &str = "Undo";

/// Tooltip: the editor's redo.
// why: as Undo's.
pub const REDO: &str = "Redo";

/// Tooltip: the editor's snap to cuts and markers.
// why: a magnet is not a well-known glyph for it.
pub const SNAP: &str = "Snap";

/// Tooltip: the editor's stretch to 16:9 without the black bars.
// why: two words, its name: "Stretch" alone says nothing of the bars it takes off.
pub const SMART_SCALE: &str = "Smart Scale";

/// Smart Scale's menu: a shape or a size of one's own, typed.
// why: the others are named by their ratio; this one has none until it is typed.
pub const CUSTOM: &str = "Custom";

/// Tooltip: a title on the clip.
// why: a T could mean text anywhere; the key is shown with it.
pub const TITLE: &str = "Title";

/// Tooltip: a tag on the clip.
// why: as Title's.
pub const TAG: &str = "Tag";

/// Tooltip: a track or a strip silenced.
// why: a speaker glyph means sound; this one turns it off.
pub const MUTE: &str = "Mute";

/// Tooltip: a track heard alone.
// why: headphones alone do not say "alone"; Solo is every editor's name for it.
pub const SOLO: &str = "Solo";

/// Tooltip: a cut's transition.
// why: a small plus on a cut is not obvious.
pub const TRANSITION: &str = "Transition";

/// Export panel: the wide crop shape, by its ratio.
// why: three rectangles told apart by shape alone read as "smaller" and "larger";
// the ratio is how every place a clip goes names its shape.
pub const RATIO_WIDE: &str = "16:9";

/// Export panel: the upright crop shape, by its ratio.
// why: as 16:9's.
pub const RATIO_TALL: &str = "9:16";

/// Export panel: the square crop shape, by its ratio.
// why: as 16:9's.
pub const RATIO_SQUARE: &str = "1:1";

/// Tooltip: a mask with square corners.
// why: the four masks are told apart by their corners only.
pub const SQUARE: &str = "Square";

/// Tooltip: the export's crop.
// why: the crop glyph is not universal.
pub const CROP: &str = "Crop";

/// Tooltip: a changed setting's mark, which puts it back.
// why: the undo glyph in a row could be read as undoing the last change.
pub const RESET: &str = "Reset";

/// Tooltip: a mixer strip's settings.
// why: sliders could be its level; this opens the rest.
pub const SETTINGS: &str = "Settings";

/// Tooltip: the webhook pasted from the clipboard.
// why: the paste glyph is not universal.
pub const PASTE: &str = "Paste";

/// Tooltip: a source mirrored top to bottom.
// why: the two mirrors differ only in their axis.
pub const FLIP: &str = "Flip";

/// Tooltip: a source's position, size and turn.
// why: four arrows could mean full screen.
pub const TRANSFORM: &str = "Transform";

/// Tooltip: a mask with rounded corners; System, Window: whether the open clip's
/// picture has them.
// why: the four masks are told apart by shape only, and a bare switch cannot say
// what it turns on.
pub const ROUNDED: &str = "Rounded";

/// Tooltip: a round mask.
// why: as Rounded's.
pub const CIRCLE: &str = "Circle";

/// Tooltip: a mask with its corners cut.
// why: as Rounded's; chamfer is the corner's standard name.
pub const CHAMFER: &str = "Chamfer";

/// Tooltip: a scene moved earlier in the list.
// why: an arrow alone could mean the previous scene.
pub const EARLIER: &str = "Earlier";

/// Tooltip: a scene moved later in the list. The button that puts an update off.
// why: as Earlier's. Beside Update, a cross could mean never.
pub const LATER: &str = "Later";

/// Tooltip: a star taken off, where the star is lit.
// why: a lit star's press takes the star; its name says what a press does now.
pub const UNSTAR: &str = "Unstar";

/// Tooltip: a silenced track or strip heard again.
// why: as Unstar's.
pub const UNMUTE: &str = "Unmute";

/// Tooltip: full screen left, its glyph turned inward.
// why: as Unstar's; Windows' and every player's standard name for it.
pub const EXIT_FULL_SCREEN: &str = "Exit full screen";

/// Tooltip: a transition a step shorter.
// why: a minus beside a length could mean less of anything.
pub const SHORTER: &str = "Shorter";

/// Tooltip: a transition a step longer.
// why: as Shorter's.
pub const LONGER: &str = "Longer";

/// Tooltip: the new release's page opened.
// why: the export glyph by Updates alone could mean sending something out.
pub const UPDATE: &str = "Update";
/// After Glint's name and the newer version's number, on the card that offers it.
// why: the card comes by itself: it has to say what it is about.
pub const IS_AVAILABLE: &str = "is available";
/// Tooltip: the newer release's page.
// why: an arrow out of a box says it leads away, not to what.
pub const WHATS_NEW: &str = "What's new";
/// Tooltip: why Update cannot act now.
// why: a button dimmed by something outside the window gives no sign of what.
pub const UPDATE_WAITS: &str =
    "Updating restarts Glint, so it waits until your game, export or upload is done.";

/// Tooltip: the render running stopped.
// why: a cross on a filling bar could mean close or dismiss.
pub const STOP: &str = "Stop";

/// Tooltip: the first run's hotkey kept, on to its folder.
// why: a check alone reads as finished; this one moves on.
pub const NEXT: &str = "Next";

/// Tooltip: the first run's folder kept, and it is over.
// why: as Next's.
pub const DONE: &str = "Done";

/// A key in a tooltip: the space bar.
// why: a key's own name, as printed on it.
pub const KEY_SPACE: &str = "Space";

/// A key in a tooltip: F11.
// why: as Space's.
pub const KEY_F11: &str = "F11";

/// A key in a tooltip: F2.
// why: as Space's.
pub const KEY_F2: &str = "F2";

/// A key in a tooltip: Alt.
// why: as Space's.
pub const KEY_ALT: &str = "Alt";

/// A key in a tooltip: Escape.
// why: as Space's.
pub const KEY_ESC: &str = "Esc";

/// A key in a tooltip: Delete.
// why: as Space's.
pub const KEY_DELETE: &str = "Delete";

/// A key in a tooltip: Ctrl.
// why: as Space's.
pub const KEY_CTRL: &str = "Ctrl";

/// A key in a tooltip: Shift.
// why: as Space's.
pub const KEY_SHIFT: &str = "Shift";

/// A key in a tooltip: the up arrow.
// why: the arrow keys are printed as arrows.
pub const KEY_UP: &str = "\u{2191}";

/// A key in a tooltip: the down arrow.
// why: as the up arrow's.
pub const KEY_DOWN: &str = "\u{2193}";

/// Between the keys of a chord in a tooltip.
// why: Windows writes chords so (Ctrl+Z).
pub const KEY_PLUS: &str = "+";

// ---- Settings' tips ----------------------------------------------------------------
// One plain sentence for a setting whose standard name needs knowing its field: what
// it changes, and the trade where there is one. Shown in a tip, never in the layout;
// the setting's name is not repeated. Each why names the knowledge it supplies.

/// The webhook's tip.
// why: "webhook" is a developer's word; it says whose address it is and what it
// lets Glint do.
pub const ABOUT_WEBHOOK: &str =
    "A Discord channel's webhook address, pasted here, lets Share send clips there.";

/// The downscale filter's tip.
// why: resampling filters are named after their maths; it says what they change.
pub const ABOUT_FILTER: &str =
    "How a picture is resized when drawn at another size; sharper filters cost a little more.";

/// The color space's tip.
// why: sRGB and Rec. 709 are standards' names; it says which one players expect.
pub const ABOUT_COLOR_SPACE: &str =
    "The color standard the video declares; players expect Rec. 709 for HD video.";

/// The color range's tip.
// why: Limited and Full read as worse and better; it says the trade.
pub const ABOUT_COLOR_RANGE: &str =
    "Limited plays right everywhere; Full keeps more shades but can look off in some players.";

/// Capture's tip: the window or the monitor.
// why: the two read alike until something covers the game; it says what each takes.
pub const ABOUT_CAPTURE: &str =
    "Window records only the game; Monitor records its whole screen, whatever is over it.";

/// Desktop capture's tip.
// why: the name alone could be a third way to capture a game; it says when it runs.
pub const ABOUT_DESKTOP: &str = "Records the main display while no game is running.";

/// The encoder's tip.
// why: AMF, NVENC and Quick Sync are vendors' names; it says what the choice costs.
pub const ABOUT_ENCODER: &str =
    "Which chip compresses the video; the graphics card's own encoder costs the game least.";

/// The codec's tip.
// why: codecs are known by their standards' names; it says the trade between them.
pub const ABOUT_CODEC: &str =
    "H.264 plays anywhere; HEVC and AV1 are smaller for the same quality but need newer devices.";

/// Rate control's tip, on its name.
// why: an encoder's term; it says what the four choices decide between.
pub const ABOUT_RATE_CONTROL: &str =
    "How the encoder shares data out between quiet and busy moments.";

/// CBR's tip.
// why: an initialism; it says what a constant rate does to a clip.
pub const ABOUT_CBR: &str = "The same data every second: a steady size, but busy moments can blur.";

/// VBR's tip.
// why: as CBR's.
pub const ABOUT_VBR: &str =
    "More data for busy moments and less for quiet ones, up to the maximum bitrate.";

/// CQP's tip.
// why: as CBR's.
pub const ABOUT_CQP: &str =
    "One fixed quality for every frame, whatever the size; busy moments make large files.";

/// QVBR's tip.
// why: as CBR's.
pub const ABOUT_QVBR: &str =
    "Holds a quality level, using more data in busy moments, up to the maximum bitrate.";

/// The video bitrate's tip.
// why: a rate in kbps means little until it is tied to sharpness and size.
pub const ABOUT_BITRATE: &str =
    "Data per second of video: more stays sharper in motion and makes larger clips.";

/// The maximum bitrate's tip.
// why: a ceiling over a target needs saying, and Auto's value is not shown.
pub const ABOUT_MAX_BITRATE: &str =
    "The most data a busy moment may take; Auto allows half again the bitrate.";

/// QP's tip.
// why: a quantizer runs backwards from what a number suggests: lower is better.
pub const ABOUT_QP: &str =
    "The quality every frame is held to; lower numbers look better and make larger clips.";

/// The QVBR quality level's tip: AMD's scale, where a higher
/// level spends more bits.
// why: a level with no unit, whose direction no one can guess: it says which way is
// better, as QP's does.
pub const ABOUT_QUALITY: &str =
    "The quality held whatever the scene; higher numbers look better and make larger clips.";

/// The QVBR quality level's tip with x264, whose scale (its CRF) runs the other way.
// why: as the level's, for the encoder whose lower numbers are better.
pub const ABOUT_QUALITY_X264: &str =
    "The quality held whatever the scene; lower numbers look better and make larger clips.";

/// The keyframe interval's tip.
// why: keyframes are an encoder's idea; it says how they lengthen a clip.
pub const ABOUT_KEYFRAME: &str =
    "How often a whole picture is stored; a clip starts on one, so it can run this much longer.";

/// The preset's tip.
// why: the choices read as names, not as effort; it says the trade.
pub const ABOUT_PRESET: &str =
    "How hard the encoder works on each frame; toward Quality it looks better and costs more.";

/// The H.264 profile's tip.
// why: Baseline, Main and High are the standard's names; it says the trade.
pub const ABOUT_PROFILE: &str =
    "Which H.264 features are used; High compresses best, Baseline plays on the oldest devices.";

/// Look-ahead's tip.
// why: an encoder's term; it says what it does and what it costs.
pub const ABOUT_LOOK_AHEAD: &str =
    "Plans each frame a few frames ahead: steadier quality in motion, a little more GPU work.";

/// Psycho-visual tuning's tip.
// why: a term from perception research; it says what it does to a clip.
pub const ABOUT_PSYCHO_VISUAL: &str =
    "Spends data where the eye notices detail and saves it where it does not.";

/// The sound's bitrate's tip.
// why: as the video bitrate's, for sound.
pub const ABOUT_AUDIO_BITRATE: &str =
    "Data per second of sound: more keeps it clearer and makes clips a little larger.";

/// The marker hotkey's tip.
// why: it says where a mark dropped in a game is found again.
pub const ABOUT_MARKER: &str =
    "Marks this moment; the mark shows on the timeline of a clip saved over it.";

/// The retarget hotkey's tip.
// why: Glint's own word; it says what it moves capture to.
pub const ABOUT_RETARGET: &str =
    "Moves capture to the window in front, or to the display when one is offered.";

/// The HUD's tip.
// why: HUD is a game's word for what is on screen; it says what this one shows.
pub const ABOUT_HUD: &str =
    "A small light in a corner of the game while recording; it turns warm when frames drop.";

/// The orbit's tip.
// why: Glint's own word; it says what the overlay shows with it.
pub const ABOUT_ORBIT: &str = "Recent clips gather in the corner, the newest in front.";

/// Convergence's tip.
// why: Glint's own word; it says what a save looks like with it, and that the
// orbit always has it.
pub const ABOUT_CONVERGENCE: &str =
    "Two streaks of light meet in a star that opens into the clip. The orbit always uses it.";

/// The interact keys' tip.
// why: the overlay takes no clicks otherwise; it says so, and that the game still
// gets the keys.
pub const ABOUT_INTERACT: &str =
    "Hold these keys to click the overlay over a game; the game still gets the keys.";

/// Clean up's tip.
// why: it deletes; it says where clips go and which are kept.
pub const ABOUT_CLEAN_UP: &str =
    "Old clips go to the Recycle Bin, except starred ones; exports stay.";

/// After's tip.
// why: the word does not say after what.
pub const ABOUT_AFTER: &str = "A clip goes on this long after the save key is pressed.";

/// Per game's tip.
// why: the words do not say what each game has.
pub const ABOUT_PER_GAME: &str = "Each game has its own length for the first save key.";

/// Copy's tip, among the hotkeys.
// why: it says what is copied and when; pasted, it is a file.
pub const ABOUT_COPY_SAVED: &str = "Each saved clip goes on the clipboard, ready to paste.";

/// The clean-up's age limit's tip.
// why: "Age" alone does not say what happens at it.
pub const ABOUT_CLEAN_AGE: &str = "Clips older than this go.";

/// The clean-up's size limit's tip.
// why: "Size" alone does not say what is measured, nor which clips go.
pub const ABOUT_CLEAN_SIZE: &str = "While clips take more than this, the oldest go; today's stay.";

/// The replay buffer's tip.
// why: a recorder's term; it says what the length is of.
pub const ABOUT_BUFFER: &str =
    "How far back Glint keeps the game in memory, ready for a save to take.";

/// The buffer's memory cap's tip.
// why: it says which wins when the cap and the length disagree.
pub const ABOUT_MEMORY: &str =
    "The most memory the replay buffer may use; when it is full, it keeps fewer seconds.";

/// Review's tip.
// why: the word does not say of what, nor when.
pub const ABOUT_REVIEW: &str =
    "Opened after a game, Glint shows its clips first, to keep, star or delete.";

/// How long the buffer is kept's tip.
// why: "Keep" alone does not say after what, nor what happens then.
pub const ABOUT_KEEP: &str =
    "After the last game closes, how long the buffer stays saveable before it is freed.";

/// The games captured by their display's tip.
// why: it says why a game would be listed here.
pub const ABOUT_DISPLAY: &str =
    "Games here are captured by their whole display, for windows that cannot be captured.";

/// The window's layout's tip.
// why: Island, Rail and Docks are Glint's own names; it says what each is.
pub const ABOUT_LAYOUT: &str =
    "Where the places sit: a capsule at the top, a rail at the side, or a bar of tabs.";

/// The meters' tip.
// why: Focused and Always need their subject; it says what keeps moving.
pub const ABOUT_METERS: &str =
    "Whether Studio's meters keep moving while another window is in front.";

/// The canvas's tip.
// why: as the meters', and Always has a cost.
pub const ABOUT_CANVAS: &str =
    "Whether Studio's preview keeps running while another window is in front; Always costs more.";

/// Rounded's tip.
// why: the word does not say whose corners.
pub const ABOUT_ROUNDED: &str =
    "Whether an open clip's picture has rounded corners or square ones.";

/// Render's tip.
// why: a diagnostic's name; it says what is timed.
pub const ABOUT_RENDER: &str =
    "Time to take the game's newest frame and draw the scene over it, per frame.";

/// Encode's tip.
// why: as Render's, and the encoder's own work is read elsewhere.
pub const ABOUT_ENCODE: &str =
    "Time to hand each frame to the encoder and collect the result; its own work is Load.";

/// Load's tip.
// why: it says what is measured, and why it is often a dash.
pub const ABOUT_LOAD: &str =
    "How busy the video encoder is with Glint's work; it is read only while the HUD is on.";

/// Dropped's tip.
// why: it says what a dropped frame does to a clip.
pub const ABOUT_DROPPED: &str =
    "Frames skipped since capture began; each shows as a small stutter in clips.";

/// Priority's tip.
// why: a priority class is the scheduler's term; it says what raising it changes.
pub const ABOUT_PRIORITY: &str =
    "How Glint shares the processor and graphics card with the game; higher keeps clips smooth.";

/// A source's bounds' tip.
// why: a compositor's term; it says what the box does.
pub const ABOUT_BOUNDS: &str =
    "Gives the source a box of its own and chooses how its picture fills it.";

/// Mono's tip.
// why: it says when one channel for both ears helps.
pub const ABOUT_MONO: &str =
    "Plays this sound the same in both ears, for a mic heard on one side only.";

/// The camera's own file's tip.
// why: it says what the file holds and where it goes, and that hiding the camera in
// the clip does not stop it.
pub const ABOUT_SEPARATE_FILE: &str =
    "Also saves the camera as its own video beside each clip, even while it is hidden here.";

/// The desktop's sound's tip.
// why: it says whose sound, and when: with a game running only the game's is
// recorded here.
pub const ABOUT_DESKTOP_SOUND: &str = "Records everything the PC plays while no game is running.";

/// A sound's delay's tip.
// why: it says what is delayed, and why one would.
pub const ABOUT_DELAY: &str =
    "Holds this sound back to line it up with a picture that arrives late.";

/// The tracks' tip.
// why: a clip's several sound tracks are a recorder's idea; it says what they are
// for, and which holds the mix.
pub const ABOUT_TRACKS: &str =
    "Which of the clip's sound tracks this sound is recorded on; track 1 holds the mix.";

/// A setting that is on, in the welcome's list.
// why: the list says what a switch becomes, where no switch is drawn.
pub const ON: &str = "On";

/// What Glint does.
// why: the first start is where the user asks to be told.
pub const HELLO_WHAT: &str =
    "Glint keeps the last moments of your game in memory. Press a key, and they become a clip.";

/// It records from outside.
// why: names what a player with an anti-cheat asks first.
pub const HELLO_OUTSIDE: &str = "Outside the game";

/// What recording from outside means.
// why: it says what the name means for the game.
pub const HELLO_OUTSIDE_SAYS: &str =
    "It records what is on screen. Nothing is loaded into the game.";

/// Clips stay on the PC.
// why: names where the clips are.
pub const HELLO_HERE: &str = "On your PC";

/// What staying on the PC means.
// why: it says what other clippers ask for and this one does not.
pub const HELLO_HERE_SAYS: &str =
    "No account and no ads. Clips stay in your folder until you send one.";

/// The original is kept.
// why: names what happens to a clip that is edited.
pub const HELLO_KEPT: &str = "Originals kept";

/// What keeping the original means.
// why: it says that an edit costs nothing.
pub const HELLO_KEPT_SAYS: &str =
    "Trim, crop and mix as often as you like. The clip you saved is never changed.";

/// The save keys' step.
// why: a keycap alone does not say that it waits for keys, nor what they will do.
pub const HOTKEY_OFFER: &str = "Press the keys that should save a clip, or keep these.";

/// A question: where clips go.
// why: the question the size of a clip hangs on.
pub const ASK_SENT: &str = "Where do your clips go?";

/// A question: what matters most.
// why: the question the encoder's effort hangs on.
pub const ASK_FIRST: &str = "What matters most?";

/// A question: how long a clip is.
// why: the question the clip's length hangs on.
pub const ASK_MOMENT: &str = "How long is a good moment?";

/// An answer: clips go to Discord.
// why: an answer: where friends are sent clips.
pub const DISCORD: &str = "Discord";

/// An answer: clips go to YouTube.
// why: an answer: where clips are published.
pub const YOUTUBE: &str = "YouTube";

/// An answer: clips stay.
// why: an answer: they stay with the user.
pub const NOWHERE: &str = "Nowhere";

/// An answer: yes.
// why: an answer.
pub const YES: &str = "Yes";

/// An answer: no.
// why: an answer.
pub const NO: &str = "No";

/// A question: when the keys are pressed.
// why: the question a clip's end hangs on.
pub const ASK_WHEN: &str = "When do you press the keys?";

/// The keys are pressed once the moment is over.
// why: an answer.
pub const WHEN_AFTER: &str = "Once it is over";

/// The keys are pressed as the moment happens.
// why: an answer.
pub const WHEN_DURING: &str = "As it happens";

/// A question: whose voices are recorded.
// why: the question the sound tracks hang on.
pub const ASK_VOICE: &str = "Whose voices are in them?";

/// No voices.
// why: an answer.
pub const VOICE_NONE: &str = "Just the game";

/// The user's own voice.
// why: an answer.
pub const VOICE_MINE: &str = "Mine";

/// Everyone's voices.
// why: an answer; the one program friends are recorded from is named.
pub const VOICE_ALL: &str = "Friends on Discord too";

/// A question: whether clips are looked at after a game.
// why: the question the review hangs on.
pub const ASK_REVIEW: &str = "Look back after a game?";

/// The recommendations' heading.
// why: says that these are offered, not set.
pub const ADVICE: &str = "Recommended settings";
/// With nothing to change.
// why: an empty list would read as one not done.
pub const ADVICE_NONE: &str = "Your settings already suit this PC and your answers.";

/// The graphics card, over its name.
// why: names the graphics card found.
pub const GRAPHICS: &str = "Graphics";

/// The processor, over its name.
// why: names the processor found.
pub const PROCESSOR: &str = "Processor";

/// How long a clip the save keys make.
// why: names the length the save keys make.
pub const CLIP_LENGTH: &str = "Clip length";
/// From what a setting was to what it becomes.
// why: both are shown, and which is which is plain at a glance.
pub const BECOMES: &str = "\u{2192}";

/// A recommendation's reason.
// why: the reason a smaller picture is recommended where the processor encodes.
pub const WHY_PIXELS_PROCESSOR: &str =
    "The processor encodes here: smaller frames are lighter on it.";

/// A recommendation's reason.
// why: the reason a smaller picture is recommended for the game's sake.
pub const WHY_PIXELS_GAME: &str = "Fewer pixels leave more of the graphics card to your game.";

/// A recommendation's reason; its gap is a number.
// why: the reason a smaller picture is recommended for clips that are sent.
pub const WHY_PIXELS_SENT: &str = "Smaller files than at {}p, so clips upload sooner.";

/// A recommendation's reason; its gap is a number.
// why: the reason a smaller picture is recommended for a very large display.
pub const WHY_PIXELS_BIG: &str = "Under half the pixels of your {}p display, and still sharp.";

/// A recommendation's reason; its gap is a number.
// why: the reason the display's own size is recommended.
pub const WHY_PIXELS_ALL: &str = "Clips keep every pixel of your {}p display.";

/// A recommendation's reason.
// why: the reason a lower rate is recommended where the processor encodes.
pub const WHY_FRAMES_PROCESSOR: &str = "Fewer frames for the processor to encode.";

/// A recommendation's reason.
// why: the reason 60 is recommended for the game's sake.
pub const WHY_FRAMES_GAME: &str = "Smooth in a clip, and light on the game.";

/// A recommendation's reason.
// why: the reason a higher rate is recommended where the graphics card encodes.
pub const WHY_FRAMES_SMOOTH: &str = "Smoother motion, from your graphics card's own encoder.";

/// A recommendation's reason.
// why: the reason the fastest preset is recommended where the processor encodes.
pub const WHY_PRESET_PROCESSOR: &str = "The least work on each frame, as the processor does it.";

/// A recommendation's reason.
// why: the reason the fastest preset is recommended for the game's sake.
pub const WHY_PRESET_GAME: &str = "The encoder does the least work on each frame.";

/// A recommendation's reason.
// why: the reason the middle preset is recommended.
pub const WHY_PRESET_BALANCED: &str = "Midway between the lightest and the finest.";

/// A recommendation's reason.
// why: the reason a finer preset is recommended.
pub const WHY_PRESET_PICTURE: &str = "More time on each frame, for a cleaner picture.";

/// A recommendation's reason.
// why: the reason H.264 is recommended for clips that are sent.
pub const WHY_CODEC: &str = "It plays nearly everywhere, whoever you send it to.";

/// A recommendation's reason; its gap is a number.
// why: the reason a smaller buffer is recommended.
pub const WHY_MEMORY: &str = "The replay buffer leaves more of your {} GB to the game.";

/// A recommendation's reason.
// why: the reason a longer buffer is recommended.
pub const WHY_BUFFER: &str = "Long enough to hold the whole of a good moment.";

/// A recommendation's reason.
// why: the reason a clip's length is recommended.
pub const WHY_LENGTH: &str = "As long as a good moment, as you answered.";

/// A recommendation's reason.
// why: the reason the mic is turned on.
pub const WHY_MIC_ON: &str = "Your voice is recorded with the game.";

/// A recommendation's reason.
// why: the reason the mic is turned off.
pub const WHY_MIC_OFF: &str = "You want no voice in your clips.";

/// A recommendation's reason.
// why: the reason each clip is put on the clipboard.
pub const WHY_COPY: &str = "Each new clip is copied, so Ctrl+V in Discord sends it.";

/// Why friends are recorded.
// why: the list gives each change its reason.
pub const WHY_FRIENDS: &str = "Your friends are recorded on a track of their own.";

/// Why a clip goes on.
// why: the list gives each change its reason.
pub const WHY_AFTER: &str = "A clip goes on for {} seconds after you press.";

/// Why a clip ends at its press.
// why: the list gives each change its reason.
pub const WHY_AFTER_NOT: &str = "A clip ends as you press.";

/// Why the review is on.
// why: the list gives each change its reason.
pub const WHY_REVIEW: &str = "Opened after a game, Glint shows its new clips one by one.";

/// Why the review is off.
// why: the list gives each change its reason.
pub const WHY_REVIEW_NOT: &str = "Glint opens on all of your clips.";

/// The guide's heading.
// why: says that this is how to use it.
pub const GUIDE: &str = "Guide";

/// The opening's first line.
// why: the welcome opens on what Glint is for.
pub const HELLO_FIRST: &str = "You can't plan the moment.";

/// The opening's second line.
// why: it answers the first.
pub const HELLO_THEN: &str = "Glint keeps it.";

/// Starts the welcome.
// why: a button's one word.
pub const BEGIN: &str = "Begin";

/// The save keys' step.
// why: names what is chosen here.
pub const KEYS_WORDS: &str = "Choose your save keys";

/// The clips folder's step.
// why: names what is chosen here.
pub const FOLDER_WORDS: &str = "Choose where clips are kept";

/// What a clips folder holds.
// why: it says that clips are plain files, and that none leaves by itself.
pub const FOLDER_SAYS: &str =
    "Clips are files in a folder you choose, and stay there until you send one.";

/// The guide's chapter over the game.
// why: a chapter's name.
pub const TOUR_CATCH: &str = "Catch";

/// The chapter on exporting.
// why: a chapter's name.
pub const TOUR_SHARE: &str = "Send";

/// The chapter on closing.
// why: a chapter's name.
pub const TOUR_AWAY: &str = "Away";

/// Step: the replay buffer.
// why: the guide shows what it is before it is used.
pub const TOUR_KEEPS: &str = "Glint remembers";

/// What the replay buffer does.
// why: the frames under the game are the buffer: this says so.
pub const TOUR_KEEPS_SAYS: &str =
    "While you play, the last moments are held in memory. Nothing is written until you ask.";

/// Step: the save keys.
// why: asks for the one thing Glint is used for.
pub const TOUR_PRESS: &str = "Press your save keys";

/// What the save keys do.
// why: it says how far back they reach.
pub const TOUR_PRESS_SAYS: &str = "The last {} seconds become a clip, after they happened.";

/// Step: the overlay.
// why: names what appeared over the game.
pub const TOUR_TELLS: &str = "Caught";

/// What the overlay says.
// why: says what appeared, and that it is not in the clip.
pub const TOUR_TELLS_SAYS: &str =
    "This tells you it worked. It shows over your game and is never in the clip.";

/// Step: the other keys.
// why: names the list.
pub const TOUR_KEYS: &str = "More keys";

/// What the other keys do.
// why: says where they are changed.
pub const TOUR_KEYS_SAYS: &str = "These work in a game too. Change any of them in System.";

/// Step: a card.
// why: names what is tried.
pub const TOUR_LIBRARY: &str = "Look without opening";

/// How a card is scrubbed.
// why: nothing on a card shows that it can be, and nobody deletes a clip to try it
// before they know that it is not theirs.
pub const TOUR_LIBRARY_SAYS: &str =
    "Every clip lands here. Move across one to see it all. These are made up: try anything.";

/// Step: the star.
// why: names what is tried.
pub const TOUR_STAR: &str = "Star the good ones";

/// What a star does.
// why: says what it protects a clip from.
pub const TOUR_STAR_SAYS: &str = "Cleaning up never takes a starred clip.";

/// Step: several clips.
// why: names what is tried.
pub const TOUR_PICK: &str = "Choose several";

/// How several are chosen.
// why: nothing shows that Ctrl does it.
pub const TOUR_PICK_SAYS: &str = "Hold Ctrl and click. Then star, copy or delete them together.";

/// Step: dragging a clip out.
// why: names what is tried.
pub const TOUR_DRAG: &str = "Drag it to a friend";

/// Where a clip can be dragged.
// why: nothing shows that a card can leave the window.
pub const TOUR_DRAG_SAYS: &str =
    "Drop a clip into Discord, a folder or anything else that takes a video.";

/// Step: the library's search.
// why: names what is tried.
pub const TOUR_FIND: &str = "Find it later";

/// What the search looks in.
// why: says what may be typed.
pub const TOUR_FIND_SAYS: &str = "Type a game, a name or a date.";

/// Step: deleting.
// why: names what is tried.
pub const TOUR_DELETE: &str = "Let one go";

/// Where a deleted clip goes.
// why: says that nothing is lost.
pub const TOUR_DELETE_SAYS: &str = "A deleted clip goes to the Recycle Bin.";

/// Step: undo.
// why: names what is tried.
pub const TOUR_UNDO: &str = "Changed your mind?";

/// What undo does.
// why: says how long it is offered.
pub const TOUR_UNDO_SAYS: &str = "For a few seconds, one press brings it back.";

/// Step: opening a clip.
// why: names what is tried.
pub const TOUR_OPEN: &str = "Open a clip";

/// What opening a clip does.
// why: says that the player edits too.
pub const TOUR_OPEN_SAYS: &str = "It plays, and it can be cut right there.";

/// Step: trimming.
// why: names what is tried.
pub const TOUR_TRIM: &str = "Trim it";

/// How a clip is trimmed.
// why: says that the original is safe.
pub const TOUR_TRIM_SAYS: &str =
    "Click the clip, then drag an end inward. What you saved is never changed.";

/// Step: cutting.
// why: names what is tried.
pub const TOUR_SPLIT: &str = "Cut it in two";

/// What the razor does.
// why: says where it cuts.
pub const TOUR_SPLIT_SAYS: &str = "The razor cuts at the line. Remove the part you do not need.";

/// Step: a piece's speed.
// why: names what is tried.
pub const TOUR_SLOW: &str = "Slow it down";

/// What a piece's speed does.
// why: says that each piece has its own.
pub const TOUR_SLOW_SAYS: &str = "Click a piece to give it its own speed.";

/// Step: a title.
// why: names what is tried.
pub const TOUR_WORDS: &str = "Put words on it";

/// How a title is made.
// why: says what to do after the press.
pub const TOUR_WORDS_SAYS: &str = "Type them, then press Enter. Drag them anywhere on the picture.";

/// Step: a clip's sound tracks.
// why: names what is tried.
pub const TOUR_MIX: &str = "Mix the voices";

/// What the sound tracks are.
// why: says that the sounds were kept apart.
pub const TOUR_MIX_SAYS: &str =
    "Game, mic and friends were recorded apart, so each has its own volume.";

/// Step: the export panel.
// why: names what is tried.
pub const TOUR_EXPORT: &str = "Make it fit";

/// What the export panel does.
// why: says what the choices are for.
pub const TOUR_EXPORT_SAYS: &str = "Choose where it goes, and the size and shape are set for it.";

/// Step: exporting.
// why: names what is tried.
pub const TOUR_SEND: &str = "Export";

/// What exporting does.
// why: says where the result is.
pub const TOUR_SEND_SAYS: &str = "The finished video is copied too, so Ctrl+V sends it.";

/// Step: from Clips to Studio.
// why: names what is tried.
pub const TOUR_TO_STUDIO: &str = "Go to Studio";

/// What the places are.
// why: the Island shows one of them until it is opened.
pub const TOUR_TO_STUDIO_SAYS: &str = "Glint is three places: Clips, Studio, System.";

/// Step: Studio's canvas.
// why: names what is tried.
pub const TOUR_STUDIO: &str = "Arrange the picture";

/// What Studio does.
// why: says that each game has its own.
pub const TOUR_STUDIO_SAYS: &str =
    "Studio is what your clips look like. Drag your camera anywhere. Each game keeps its own.";

/// Step: adding a source.
// why: names what is tried.
pub const TOUR_ADD: &str = "Add to it";

/// What can be added.
// why: says what the button holds.
pub const TOUR_ADD_SAYS: &str = "Pictures, words, a window, a second screen, a slideshow.";

/// Step: the mixer.
// why: names what is tried.
pub const TOUR_FADER: &str = "Set the levels";

/// What a fader sets.
// why: says that it is what gets recorded.
pub const TOUR_FADER_SAYS: &str = "How loud each sound is recorded. The meters move as you speak.";

/// Step: from Studio to System.
// why: names what is tried.
pub const TOUR_TO_SYSTEM: &str = "Go to System";

/// What System holds.
// why: says where to look later, and that what is set in the guide does not stay set.
pub const TOUR_TO_SYSTEM_SAYS: &str =
    "Every setting is in here. Try any of them: the guide keeps only your look.";

/// Step: a theme.
// why: names what is tried.
pub const TOUR_THEME: &str = "Make it yours";

/// What a theme changes.
// why: says that the choice made here is kept.
pub const TOUR_THEME_SAYS: &str =
    "Themes and fonts change all of Glint. Pick one here and it stays.";

/// Step: cleaning up.
// why: names what is tried.
pub const TOUR_ROOM: &str = "Never run out of room";

/// What cleaning up does.
// why: says that it is off until asked for, which the guide itself cannot do.
pub const TOUR_ROOM_SAYS: &str =
    "Old clips can go by themselves, once you turn this on after the guide.";

/// Step: the search over everything.
// why: names what is tried.
pub const TOUR_SEARCH: &str = "Find anything";

/// What the search finds.
// why: the keys are shown nowhere else in the guide.
pub const TOUR_SEARCH_SAYS: &str = "Ctrl+K finds any setting or clip by its name.";

/// Step: closing the window.
// why: names what is tried.
pub const TOUR_CLOSE: &str = "Now close it";

/// What closing the window does.
// why: says that recording goes on.
pub const TOUR_CLOSE_SAYS: &str =
    "Glint stays by the clock and goes on recording. Its icon opens it again.";

/// The guide's last words.
// why: it ends on what comes next.
pub const TOUR_END: &str = "Go play.";

/// The guide's last sentence.
// why: says where the guide is found again.
pub const TOUR_END_SAYS: &str = "This guide is in System whenever you want it.";

/// Leaves the welcome's pages.
// why: the way past them is in sight.
pub const SKIP: &str = "Skip";
/// Leaves the questions, and what is recommended from them.
// why: beside a question, "Skip" alone could mean only that one.
pub const SKIP_QUESTIONS: &str = "Skip questions";
/// Leaves the guide.
// why: beside a step, "Skip" alone could mean only that one.
pub const SKIP_TUTORIAL: &str = "Skip tutorial";
/// Lets the recommendations be changed.
// why: one word for the button that turns the list into controls.
pub const EDIT: &str = "Edit";
/// Makes the recommended changes.
// why: one word for the button that sets them.
pub const PROCEED: &str = "Proceed";

#[cfg(test)]
mod tests {
    /// Every `pub const` has a `// why:` among the comment lines right above it, and
    /// no string is empty.
    #[test]
    fn every_string_says_why() {
        let source = include_str!("strings.rs");
        let lines: Vec<&str> = source.lines().map(str::trim).collect();
        let mut count = 0;
        for (i, line) in lines.iter().enumerate() {
            if !line.starts_with("pub const") {
                continue;
            }
            count += 1;
            let comments = lines[..i]
                .iter()
                .rev()
                .take_while(|l| l.starts_with("//"))
                .collect::<Vec<_>>();
            assert!(
                comments.iter().any(|l| l.starts_with("// why:")),
                "{line} has no `// why:` line above it"
            );
            assert!(!line.contains("= \"\""), "{line} is empty");
        }
        assert!(count > 0);
    }
}
