//! `glint-lab identity <dir>`: the mark as SVG (in the accent) and a sheet of it in
//! every theme, dark and light.

use std::path::Path;
use std::process::ExitCode;

use glint_core::fsx::atomic_write;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::identity;
use glint_ui::motion::GlintSample;
use glint_ui::scene::{Item, Rect, Scene, Surface};
use glint_ui::sheet::raster::draw_scene;
use tiny_skia::{Color, FillRule, Paint, Pixmap, Transform};

const TILE: (u32, u32) = (420, 240);

pub(crate) fn run(tokens: &Tokens, dir: &Path) -> ExitCode {
    if std::fs::create_dir_all(dir).is_err() {
        return ExitCode::from(1);
    }
    let svg = identity::svg(&tokens.accent(Theme::Dark).to_hex(), 64.0);
    if atomic_write(&dir.join("glint-mark.svg"), svg.as_bytes()).is_err() {
        return ExitCode::from(1);
    }
    let names = glint_core::config::ThemeName::ALL;
    let Some(mut sheet) = Pixmap::new(TILE.0 * names.len() as u32, TILE.1 * 2) else {
        return ExitCode::from(1);
    };
    for (col, name) in names.into_iter().enumerate() {
        let mut t = tokens.clone();
        t.wear(&tokens.themed(name));
        for (row, theme) in [Theme::Dark, Theme::Light].into_iter().enumerate() {
            let Some(mut tile) = Pixmap::new(TILE.0, TILE.1) else {
                return ExitCode::from(1);
            };
            let scene = Scene {
                pointer: None,
                backdrop: Vec::new(),
                insets: Vec::new(),
                fades: Vec::new(),
                sky: glint_ui::sky::Sky::default(),
                width: f64::from(TILE.0),
                height: f64::from(TILE.1),
                items: vec![
                    Item::Glass {
                        id: "card",
                        rect: Rect::new(196.0, 104.0, 200.0, 112.0),
                        radius: t.shape.radius_md,
                        surface: Surface::Card,
                        opacity: 1.0,
                        scale: 1.0,
                        brightness: 1.0,
                        glint: Some(GlintSample {
                            position: 0.55,
                            intensity: t.motion.glint_pass.intensity,
                            width: t.motion.glint_pass.width,
                            angle_deg: t.motion.glint_pass.angle_deg,
                            tint: t.motion.glint_pass.tint,
                        }),
                    },
                    Item::Arc {
                        id: "arc",
                        cx: 330.0,
                        cy: 56.0,
                        radius: 26.0,
                        width: 2.0 * t.motion.catch.ring_width,
                        start_turn: 0.5,
                        sweep_turn: 0.5,
                        opacity: 1.0,
                    },
                ],
            };
            draw_scene(&mut tile, &scene, &t, theme, Transform::identity());
            let accent = t.accent(theme);
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(accent.r, accent.g, accent.b, 255));
            paint.anti_alias = true;
            for (x, y, size) in [
                (24.0, 56.0, 136.0),
                (196.0, 40.0, 32.0),
                (240.0, 48.0, 16.0),
            ] {
                if let Some(path) = identity::path(x, y, size) {
                    tile.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            sheet.draw_pixmap(
                (col as u32 * TILE.0) as i32,
                (row as u32 * TILE.1) as i32,
                tile.as_ref(),
                &Default::default(),
                Transform::identity(),
                None,
            );
        }
    }
    match sheet
        .encode_png()
        .ok()
        .map(|png| atomic_write(&dir.join("themes.png"), &png))
    {
        Some(Ok(())) => {
            println!(
                "identity: {} (columns: {})",
                dir.display(),
                names.map(glint_core::config::ThemeName::as_str).join(", ")
            );
            ExitCode::SUCCESS
        }
        _ => ExitCode::from(1),
    }
}
