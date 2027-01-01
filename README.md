# Glint

Glint keeps the last few minutes of your game in memory. Press **Alt+F10** and the moment you just played is saved as a clip, ready to trim, export and share.

![The clip library](design/screens/clips-dark.png)

**[Download Glint for Windows 11](https://github.com/shiaorung/glint/releases/latest)**

## Features

### Capture

- Recording to memory starts when a game comes to the front and stops when it closes. No setup per game.
- Games are captured through Windows Graphics Capture. Glint never injects code into a game or hooks it.
- Encoding runs on the GPU: AMD through AMF, NVIDIA and Intel through Windows Media Foundation, in H.264, HEVC or AV1 where the GPU supports it.
- Saving is instant because nothing is re-encoded.
- Clips can go on for a few seconds after the key is pressed, and each game can have a length of its own. Both are off until turned on.
- A key takes a full-size screenshot of the game.
- Game audio, the microphone and individual apps such as Discord are recorded as separate tracks.
- The buffer is released a few minutes after the last game closes. The delay is a setting.

### Studio

![Studio](design/screens/studio-dark.png)

- Scenes for each game, built from a webcam, images and GIFs, text, slideshows, video files, other windows and displays.
- Sources are arranged directly on the canvas: drag, resize, rotate and snap to guides.
- A mixer with live meters, volume and routing to up to six audio tracks.
- The webcam is drawn into the clip, and the full camera picture can also be saved as its own video beside it.

### Clips

- The library is grouped by game, newest first. Resting the pointer on a clip scrubs through it.
- Search, favorites, tags and titles.
- Clips can be dragged out into Discord, Explorer or any other program, several at once.
- An optional review shows the new clips first when Glint is opened after a game: one key each to keep, star or delete.
- The Storage page shows how much space each game takes.
- Clips play in the app, full screen too. HEVC and AV1 play without a codec from the Microsoft Store.
- Deleted clips go to the Recycle Bin and can be restored with Undo.
- Old clips can be cleaned up automatically by age and total size. Starred clips are always kept.

### Editor

![Editor](design/screens/editor-dark.png)

- Trim, split, reorder and ripple delete on a timeline with a waveform for every track.
- Speed from 0.25× to 4×, with the pitch kept.
- Dissolves, fades and titles.
- Crop to 16:9, 9:16 or 1:1.
- Smart Scale: a clip of a game played at a stretched resolution loses its black bars and fills 16:9 in one press. Right-click it for another aspect ratio or an exact size.
- Edits are stored beside the clip. The original file is never modified.

### Export and share

- Exports are lossless when nothing needs re-encoding. Otherwise only the changed parts are re-encoded.
- Presets for Discord, Shorts, TikTok, Reels and X. A Discord export is fitted to the chosen size limit automatically.
- A clip can be copied and pasted straight into Discord, or posted through a Discord webhook. New clips can be put on the clipboard as they are saved.

### Overlay

- A small overlay and a sound cue confirm every save. In exclusive fullscreen, where no window can draw, the sound still confirms it.
- Glint never shows Windows notifications.

### Appearance

- Six themes, each dark and light, following Windows or fixed to one.
- The font can be any of the common ones installed on the PC.

### First start

- A short welcome explains Glint, asks six questions and recommends settings for the PC, with a reason for each. Nothing changes until it is accepted.
- A guided tour of the app follows, with example clips to try everything on.
- The questions and the tour can each be skipped, and opened again from the General page.

## Default keys

| Action | Key |
| --- | --- |
| Save the last 30 seconds | Alt+F10 |
| Save the last 2 minutes | Alt+Shift+F10 |
| Take a screenshot | Alt+F8 |
| Mark a moment | Alt+F9 |
| Capture the window in front | Alt+F11 |

Every key and both lengths can be changed in the app.

## Install

1. Download `glint-setup.exe` from the [latest release](https://github.com/shiaorung/glint/releases/latest).
2. Run it. The installer is not signed yet, so Windows may show a SmartScreen warning: choose **More info**, then **Run anyway**.
3. Glint installs for the current user, without administrator rights, and opens.

Clips are saved to `Videos\Glint`.

## Updates

Glint checks for a new release once a day and offers it when you open the app. Press **Update** and Glint downloads it, checks its signature, installs it and opens again; clips and settings are kept. Nothing is downloaded until you press it, and it waits while a game is being recorded. The check can be turned off on the System page.

Versions before 1.2.1 cannot update themselves: download the latest `glint-setup.exe` and run it over the current version.

## Uninstall

Settings → Apps → Installed apps → Glint → Uninstall. Clips and settings are kept.

## Privacy

Glint has no telemetry and no account. It goes online only for the daily update check, an update you asked for, and a Discord webhook you set up yourself. The webhook address is kept in Windows Credential Manager.

## Building from source

Requirements: Windows 11, stable Rust through rustup, the MSVC build tools and the Windows SDK.

```
cargo xtask check      # formatting, lints and the full test suite
cargo xtask package    # the installer, in out/package
```

The platform-independent crates build and test on any OS.

| Crate | Role |
| --- | --- |
| `glint-service` | Background service: capture, encoding, the replay buffer and saving |
| `glint-app` | The app window: Studio, Clips and System |
| `glint-overlay` | The overlay and the tray menu |
| `glint-core` | Settings, schemas and shared logic |
| `glint-capture`, `glint-audio` | Screen and audio capture |
| `glint-encode`, `glint-mux` | Video encoders and MP4 writing |
| `glint-compose` | The scene compositor |
| `glint-player`, `glint-editor` | Playback, editing and export |
| `glint-share` | Clipboard, share presets and the Discord webhook |
| `glint-ui` | Design system and renderer |
| `glint-cli` | The `glint` command |
| `glint-setup` | The installer |

## License

Copyright © 2026 shiaorung. All rights reserved.

The bundled fonts (Inter, Geist Mono and Great Vibes) are licensed under the SIL Open Font License. Their licenses are in `crates/glint-ui/fonts`.

Glint ships FFmpeg's decoding libraries, licensed under the LGPL. The build script and notice are in `crates/glint-setup/ffmpeg`.
