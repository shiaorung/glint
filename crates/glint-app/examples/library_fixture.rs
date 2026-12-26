//! Dev tool (Windows): a synthetic library, to time the Clips tab's first paint
//! with 1,000 clips (the target is under 300 ms). Not shipped.
//!
//! `library_fixture <data dir> <clip root> <count>` writes, under the clip root,
//! `count` clips over a few games and days (a stand-in video, a sidecar and a real
//! 320×180 thumbnail each), then into the data dir: the index the service would
//! write, a config pointing at the root, and an app cache on the Clips tab. Run the
//! app with `LOCALAPPDATA` set to the data dir's parent; its log says when the
//! first frame was presented.

#![cfg_attr(
    windows,
    expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")
)]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use glint_core::config::TrackRole;
    use glint_core::library::Index;
    use glint_core::schema::to_text;
    use glint_core::sidecar::{AudioTrack, Game, Sidecar, Video};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(data), Some(root), Some(count)) = (
        args.first().map(std::path::PathBuf::from),
        args.get(1).map(std::path::PathBuf::from),
        args.get(2).and_then(|s| s.parse::<usize>().ok()),
    ) else {
        println!("usage: library_fixture <data dir> <clip root> <count>");
        return std::process::ExitCode::from(2);
    };
    let games = [
        "Roblox",
        "Halo Infinite",
        "Rocket League",
        "Minecraft",
        "Valorant",
    ];
    let thumb = |hue: u32| -> Vec<u8> {
        let mut pixmap = tiny_skia::Pixmap::new(320, 180).expect("pixmap");
        for (i, px) in pixmap.pixels_mut().iter_mut().enumerate() {
            let (x, y) = ((i % 320) as u32, (i / 320) as u32);
            let r = ((hue * 37 + y) % 256) as u8;
            let g = ((x / 2 + hue * 11) % 256) as u8;
            *px = tiny_skia::PremultipliedColorU8::from_rgba(r, g, 160, 255).expect("opaque");
        }
        pixmap.encode_png().expect("png")
    };
    let day_ms = 86_400_000i64;
    let now_ms = 1_796_500_000_000i64;
    for i in 0..count {
        let game = games[i % games.len()];
        let at = now_ms - (i as i64) * day_ms / 9;
        let local = glint_core::calendar::CivilTime::from_unix(at / 1000, 0);
        let stem = format!("{}_{i:04}", local.file_stem());
        let folder = root.join("Clips").join(game);
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join(format!("{stem}.mp4")), b"stand-in").expect("video");
        std::fs::write(folder.join(format!("{stem}.thumb.png")), thumb(i as u32)).expect("thumb");
        let sidecar = Sidecar {
            file: format!("{stem}.mp4"),
            game: Game {
                name: game.into(),
                exe: format!("{game}.exe"),
            },
            started_unix_ms: at,
            started_local: local.to_string(),
            duration_ms: 15_000 + (i as u64 % 9) * 5_000,
            requested_ms: 30_000,
            video: Video {
                width: 2560,
                height: 1440,
                fps: 60,
                ..Video::default()
            },
            audio: vec![
                AudioTrack {
                    role: TrackRole::Game,
                    name: game.into(),
                    ..AudioTrack::default()
                },
                AudioTrack {
                    role: TrackRole::Mic,
                    name: "Mic".into(),
                    ..AudioTrack::default()
                },
            ],
            thumbnail: Some(format!("{stem}.thumb.png")),
            favorite: i % 17 == 0,
            ..Sidecar::default()
        };
        std::fs::write(
            folder.join(format!("{stem}.glint.json")),
            to_text(&sidecar).expect("sidecar"),
        )
        .expect("sidecar written");
    }
    let index = glint_service::library::scan(&root, &Index::default()).expect("read");
    println!("{} clips indexed", index.entries.len());
    std::fs::create_dir_all(&data).expect("data dir");
    std::fs::write(
        data.join("library.json"),
        serde_json::to_vec(&index).expect("json"),
    )
    .expect("index written");
    let config = format!(
        "version = 6\n\n[clips]\nfolder = {}\n",
        toml_edit::value(root.to_string_lossy().as_ref())
    );
    std::fs::write(data.join("config.toml"), config).expect("config");
    let cache = glint_app::cache::Cache {
        welcome: glint_app::cache::Welcome::Done,
        tab: glint_app::app::Tab::Clips,
        ..glint_app::cache::Cache::default()
    };
    glint_app::cache::write(&data.join("app-cache.bin"), &cache).expect("app cache");
    println!("data in {}", data.display());
    std::process::ExitCode::SUCCESS
}

#[cfg(not(windows))]
fn main() {}
