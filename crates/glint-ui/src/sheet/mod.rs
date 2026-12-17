//! Motion sheets: a named motion filmed headlessly at fixed
//! instants into a contact-sheet PNG and a JSON file of every number per frame.
//! Both are committed as goldens under `design/motion-sheets/`.
//!
//! Reading a sheet: frames run left to right, top to bottom. Under each frame a bar
//! shows how far through the motion it is; a dot marks a frame in which a sound cue
//! peaks.

pub mod raster;

use std::time::Duration;

use glint_core::tokens::{Theme, Tokens};
use serde_json::{Value, json};
use tiny_skia::{Color, Paint, Pixmap, Rect as SkRect, Transform};

use crate::motions::{NamedMotion, cue_impact};

/// Width of one frame in the sheet, px.
pub const TILE_WIDTH: u32 = 240;
/// Frames per row.
pub const COLUMNS: u32 = 6;
const GUTTER: u32 = 6;
const BAR: u32 = 3;

/// A rendered sheet.
#[derive(Debug)]
pub struct Sheet {
    /// Contact sheet, PNG.
    pub png: Vec<u8>,
    /// Per-frame numbers, pretty JSON with a trailing newline.
    pub json: String,
    /// Frame instants.
    pub times: Vec<Duration>,
    /// Worst cue offset from its key frame, ms (at most 10).
    pub worst_cue_offset_ms: f64,
}

/// Why a sheet could not be made.
#[derive(Debug, thiserror::Error)]
pub enum SheetError {
    /// The pixmap could not be allocated.
    #[error("sheet is too large to allocate")]
    Allocate,
    /// PNG encoding failed.
    #[error("png: {0}")]
    Png(String),
    /// JSON encoding failed.
    #[error("json: {0}")]
    Json(String),
}

/// Films `motion` with `tokens` in the dark theme.
#[expect(
    clippy::too_many_lines,
    reason = "films a motion, then lays out and labels its frames"
)]
pub fn render(motion: &dyn NamedMotion, tokens: &Tokens) -> Result<Sheet, SheetError> {
    let theme = Theme::Dark;
    let times = motion.sheet_times(tokens);
    let length = motion.length(tokens);
    let (stage_w, stage_h) = motion.stage();
    let scale = f64::from(TILE_WIDTH) / stage_w;
    let tile_h = (stage_h * scale).round() as u32;
    let rows = (times.len() as u32).div_ceil(COLUMNS);
    let cell_h = tile_h + BAR + GUTTER;
    let width = COLUMNS * TILE_WIDTH + (COLUMNS + 1) * GUTTER;
    let height = rows * cell_h + GUTTER;
    let mut sheet = Pixmap::new(width, height).ok_or(SheetError::Allocate)?;
    let bg = tokens.palette(theme).bg;
    sheet.fill(Color::from_rgba8(bg.r / 2, bg.g / 2, bg.b / 2, 255));

    let cues = motion.cues(tokens);
    let impacts: Vec<Duration> = cues
        .iter()
        .map(|c| c.start + cue_impact(tokens, c.cue))
        .collect();
    let accent = tokens.accent(theme);
    let mut frames = Vec::with_capacity(times.len());

    for (index, t) in times.iter().enumerate() {
        let (col, row) = (index as u32 % COLUMNS, index as u32 / COLUMNS);
        let x = GUTTER + col * (TILE_WIDTH + GUTTER);
        let y = GUTTER + row * cell_h;

        let mut tile = Pixmap::new(TILE_WIDTH, tile_h).ok_or(SheetError::Allocate)?;
        let scene = motion.scene(tokens, *t);
        raster::draw_scene(
            &mut tile,
            &scene,
            tokens,
            theme,
            Transform::from_scale(scale as f32, scale as f32),
        );
        sheet.draw_pixmap(
            x as i32,
            y as i32,
            tile.as_ref(),
            &Default::default(),
            Transform::identity(),
            None,
        );

        // Progress bar: how far through the motion this frame is.
        let progress = if length.is_zero() {
            1.0
        } else {
            (t.as_secs_f64() / length.as_secs_f64()).min(1.0)
        };
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(255, 255, 255, 40));
        fill(
            &mut sheet,
            &paint,
            x as f32,
            (y + tile_h) as f32,
            TILE_WIDTH as f32,
            BAR as f32,
        );
        paint.set_color(Color::from_rgba8(accent.r, accent.g, accent.b, 255));
        fill(
            &mut sheet,
            &paint,
            x as f32,
            (y + tile_h) as f32,
            TILE_WIDTH as f32 * progress as f32,
            BAR as f32,
        );

        // Cue dot: a cue peaks between the previous frame and this one.
        let previous = if index == 0 {
            None
        } else {
            Some(times[index - 1])
        };
        let fired = impacts.iter().any(|impact| match previous {
            None => *impact <= *t,
            Some(p) => *impact > p && *impact <= *t,
        });
        if fired {
            fill(
                &mut sheet,
                &paint,
                (x + TILE_WIDTH - 10) as f32,
                (y + 4) as f32,
                6.0,
                6.0,
            );
        }

        let items =
            serde_json::to_value(&scene.items).map_err(|e| SheetError::Json(e.to_string()))?;
        frames.push(json!({ "t_ms": ms(*t), "items": items }));
    }

    let mut worst = 0.0f64;
    let cue_json: Vec<Value> = cues
        .iter()
        .zip(&impacts)
        .map(|(c, impact)| {
            let offset = (impact.as_secs_f64() - c.keyframe.as_secs_f64()) * 1000.0;
            worst = worst.max(offset.abs());
            json!({
                "cue": c.cue,
                "start_ms": ms(c.start),
                "impact_ms": ms(*impact),
                "keyframe_ms": ms(c.keyframe),
                "offset_ms": offset,
            })
        })
        .collect();

    let mut doc = json!({
        "motion": motion.name(),
        "tier": motion.tier(),
        "reduced": motion.reduced(),
        "bpm": tokens.rhythm.bpm,
        "stage": [stage_w, stage_h],
        "length_ms": ms(length),
        "cues": cue_json,
        "frames": frames,
    });
    round_numbers(&mut doc);
    let mut json =
        serde_json::to_string_pretty(&doc).map_err(|e| SheetError::Json(e.to_string()))?;
    json.push('\n');
    let png = sheet
        .encode_png()
        .map_err(|e| SheetError::Png(e.to_string()))?;
    Ok(Sheet {
        png,
        json,
        times,
        worst_cue_offset_ms: worst,
    })
}

fn fill(pixmap: &mut Pixmap, paint: &Paint, x: f32, y: f32, w: f32, h: f32) {
    if let Some(rect) = SkRect::from_xywh(x, y, w, h) {
        pixmap.fill_rect(rect, paint, Transform::identity(), None);
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Rounds every number to 3 decimals so goldens do not churn on float noise.
fn round_numbers(value: &mut Value) {
    match value {
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && !n.is_i64()
                && !n.is_u64()
            {
                let rounded = (f * 1000.0).round() / 1000.0;
                let rounded = if rounded == 0.0 { 0.0 } else { rounded };
                if let Some(r) = serde_json::Number::from_f64(rounded) {
                    *n = r;
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(round_numbers),
        Value::Object(map) => map.values_mut().for_each(round_numbers),
        Value::Null | Value::Bool(_) | Value::String(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::render;
    use crate::motions::find;
    use glint_core::tokens::Tokens;

    #[test]
    fn renders_deterministically() {
        let tokens = Tokens::builtin();
        let motion = find("glint-pass-selection").unwrap();
        let a = render(motion.as_ref(), &tokens).unwrap();
        let b = render(motion.as_ref(), &tokens).unwrap();
        assert_eq!(a.png, b.png);
        assert_eq!(a.json, b.json);
        assert!(a.json.contains("\"motion\": \"glint-pass-selection\""));
    }
}
