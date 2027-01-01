//! The clip editor's look, pure: the timeline under the player
//! (filmstrip, a waveform lane per track, pieces, markers, playhead), the tools in
//! the transport row, the crop on the picture, the head row's export button, and
//! the export panel it opens: where the render goes (the export, or a
//! share preset, each with its glyph and name), the picture's shape, the webcam's
//! pictures, export, and once a render is done, copy, reveal and send. Shapes and
//! icons first (a preset carries the name it was given): the timeline
//! explains itself.

use glint_core::clock::Timestamp;
use glint_core::edits::{Aspect, Blend};
use glint_core::media::Codec;
use glint_core::presets::{Mark, Output};
use glint_ui::icons::Icon;
use glint_ui::motions::{OpenVia, export_settle, timeline_growth};
use glint_ui::scene::{Ink, Rect, Surface};
use glint_ui::strings;

use crate::able::Reads;
use crate::app::{App, us};
use crate::clips::Opened;
use crate::clips_view::{
    ExportPanel, Holder, PageLayout, PlayerLayout, TransitionMenu, player_ring,
};
use crate::editor::{Drag, Editor, Sending, Tool, title_key, title_rect};
use crate::presence::{Open, Slot};
use crate::view::{Painter, Target};
use glint_core::config::TrackRole;
use glint_ui::text::Weight;

fn tool_icon(tool: Tool) -> Icon {
    match tool {
        Tool::Undo => Icon::Undo,
        Tool::Redo => Icon::Redo,
        // In, Out, Lift and Ripple are keys only.
        Tool::Razor | Tool::In | Tool::Out | Tool::Lift | Tool::Ripple => Icon::Razor,
        Tool::Snap => Icon::Snap,
        Tool::Marker => Icon::Marker,
        Tool::Title => Icon::Text,
        Tool::Scale => Icon::Stretch,
    }
}

fn ratio(aspect: Aspect) -> &'static str {
    match aspect {
        Aspect::Wide => strings::RATIO_WIDE,
        Aspect::Tall => strings::RATIO_TALL,
        Aspect::Square => strings::RATIO_SQUARE,
    }
}

/// How the clip was opened, for the timeline's growth.
fn via(app: &App, opened: &Opened) -> OpenVia {
    if app.reduced {
        OpenVia::Reduced
    } else if opened.keyboard {
        OpenVia::Keyboard
    } else {
        OpenVia::Pointer
    }
}

/// The timeline, grown from the transport as far as the open has come:
/// the time ruler over it; each lane a well (the titles', the picture's, then,
/// apart under a hairline, each track's, its waveform in its track's light); the
/// cuts between pieces; the selected piece's edge and trim handles; markers pinned
/// on the ruler; the playhead in the accent with its head on the ruler; and a
/// drag's readout.
pub(crate) fn timeline(
    p: &mut Painter<'_>,
    app: &App,
    e: &Editor,
    opened: &Opened,
    l: &PlayerLayout,
    now: Timestamp,
) {
    let tokens = p.tokens;
    let (s, t, look) = (&tokens.space, &tokens.layout, &tokens.look);
    // Closed as it grew, it goes from there.
    let grew = opened.closing.unwrap_or(now).saturating_since(opened.at);
    let (grown, opacity) = timeline_growth(tokens, via(app, opened), grew);
    let whole = p.alpha;
    p.alpha = whole * opacity;
    // The handle grows down from its top edge, under the stage.
    let top = l.handle.y;
    let grow = |r: Rect| Rect::new(r.x, top + (r.y - top) * grown, r.w, r.h * grown);
    let area = grow(l.scrub);
    let film = grow(l.film);
    let ruler = grow(l.ruler);
    let lanes: Vec<Rect> = l.lanes.iter().map(|r| grow(*r)).collect();
    p.glass_item(
        "timeline",
        grow(l.handle),
        tokens.shape.radius_lg,
        Surface::Chrome,
    );
    let well = tokens.shape.radius_xs;
    p.fill("film lane", film, well, Ink::Well, 1.0);
    // The sound stands apart from the picture: a hairline across the handle in
    // the room between them.
    if let Some(first) = lanes.iter().find(|r| r.w > 0.0) {
        let y = (film.y + film.h + first.y) / 2.0;
        let x0 = l.handle.x + t.inset;
        let x1 = l.handle.x + l.handle.w - t.inset;
        p.fill(
            "split",
            Rect::new(x0, y - t.hairline / 2.0, x1 - x0, t.hairline),
            0.0,
            Ink::Line,
            1.0,
        );
    }
    let edits = e.edits();
    let position = us(app.playback.transport.position(now));
    // What sits on the ruler: the playhead's head and each marker's pin. A time
    // they would cut into is left out, so every time shown reads whole.
    let pins: Vec<(f64, f64)> = std::iter::once((e.x_of(position, l.film), s.md))
        .chain(
            edits
                .markers
                .iter()
                .flat_map(|m| edits.timeline_of(*m))
                .map(|at| (e.x_of(at, l.film), s.sm)),
        )
        .map(|(x, w)| (x - w / 2.0, x + w / 2.0))
        .collect();
    ruler_ticks(p, e, l, ruler, &pins);
    let inside = |x: f64| x.clamp(film.x, film.x + film.w);
    // The piece a tool acts on is outlined: the selected one, with its edges'
    // handles, else the one playing.
    let selected = e.selection();
    let outlined = selected.or_else(|| match e.piece_at(position) {
        Some((i, true)) => Some(i),
        _ => None,
    });
    let carried = match e.drag {
        Some((
            Drag::Move {
                piece,
                press_us,
                at_us,
                carried: true,
                ..
            },
            _,
        )) => Some((piece, press_us, at_us)),
        _ => None,
    };
    let spans = edits.spans();
    // Where one piece runs straight into the next: a cut through its lanes.
    let cuts: Vec<f64> = spans
        .windows(2)
        .filter(|w| w[0].end == w[1].start)
        .map(|w| e.x_of(w[1].start, l.film))
        .filter(|x| *x > film.x && *x < film.x + film.w)
        .collect();
    for (i, (span, piece)) in spans.iter().zip(&edits.pieces).enumerate() {
        let (x0, x1) = (
            inside(e.x_of(span.start, l.film)),
            inside(e.x_of(span.end, l.film)),
        );
        if x1 - x0 < 1.0 {
            continue;
        }
        // A carried piece's place stays, dimmed, under it.
        let held = carried.is_some_and(|(c, ..)| c == i);
        let strength = if held { look.disabled } else { 1.0 };
        strip(
            p,
            e,
            *piece,
            e.x_of(span.start, l.film),
            x0,
            x1,
            film,
            strength,
        );
        speed_pill(p, *piece, x0, x1, film, strength);
    }
    // A waveform lane per track, as the export will sound, in its track's light.
    let roles = app.clips.entry(&e.id).map(|entry| &entry.tracks);
    for (i, lane) in lanes.iter().enumerate() {
        if lane.w <= 0.0 {
            continue; // a derived mix: not shown
        }
        // Muted in the export, its sound is still there to turn back on:
        // inactive, whole in secondary ink.
        let reads = Reads::unless(edits.track(i).on, Reads::Inactive);
        let ink = roles
            .and_then(|r| r.get(i))
            .map_or(Ink::Secondary, |track| track_ink(track.role));
        let (ink, dim) = reads.ink(ink, tokens);
        p.fill("lane", *lane, well, Ink::Well, 1.0);
        let mid = lane.y + lane.h / 2.0;
        p.fill(
            "lane middle",
            Rect::new(lane.x, mid - t.hairline / 2.0, lane.w, t.hairline),
            0.0,
            Ink::Line,
            dim,
        );
        let columns = (lane.w / s.xs).floor().max(1.0) as usize;
        for (c, v) in e
            .waveform(i, columns, look.wave_floor_db)
            .iter()
            .enumerate()
        {
            let h = f64::from(*v) * lane.h;
            if h < 1.0 {
                continue;
            }
            p.fill(
                "wave",
                Rect::new(lane.x + c as f64 * s.xs, mid - h / 2.0, s.xs / 2.0, h),
                0.0,
                ink,
                dim,
            );
        }
    }
    for x in &cuts {
        for lane in std::iter::once(&film).chain(lanes.iter().filter(|r| r.w > 0.0)) {
            p.fill(
                "cut",
                Rect::new(x - t.focus / 2.0, lane.y, t.focus, lane.h),
                0.0,
                Ink::Background,
                1.0,
            );
        }
    }
    // The piece acted on, outlined on the film; the selected one with its trim
    // handles at its edges.
    if let Some(i) = outlined.filter(|i| carried.is_none_or(|(c, ..)| c != *i))
        && let Some(span) = spans.get(i)
    {
        let (x0, x1) = (
            inside(e.x_of(span.start, l.film)),
            inside(e.x_of(span.end, l.film)),
        );
        if x1 - x0 >= 1.0 {
            p.outline(
                "piece at playhead",
                Rect::new(x0, film.y, x1 - x0, film.h),
                0.0,
                Ink::Accent,
                1.0,
                t.focus,
            );
            if selected == Some(i) {
                trims(p, app, l, film, now);
            }
        }
    }
    // The carried piece follows the pointer, lifted, over the place it will land.
    if let Some((i, press_us, at_us)) = carried
        && let (Some(span), Some(piece)) = (spans.get(i).copied(), edits.pieces.get(i))
    {
        let slot = e.drop_slot(i, press_us, at_us);
        let land = e.x_of(e.drop_at(i, slot), l.film);
        if land >= film.x - 1.0 && land <= film.x + film.w + 1.0 {
            p.fill(
                "piece lands",
                Rect::new(
                    land - t.focus / 2.0,
                    film.y,
                    t.focus,
                    area.y + area.h - film.y,
                ),
                0.0,
                Ink::Accent,
                1.0,
            );
        }
        let dx = e.x_of(at_us, l.film) - e.x_of(press_us, l.film);
        let origin = e.x_of(span.start, l.film) + dx;
        let (x0, x1) = (inside(origin), inside(e.x_of(span.end, l.film) + dx));
        if x1 - x0 >= 1.0 {
            let whole = p.alpha;
            p.alpha = whole * look.lifted;
            p.shadow(
                "piece carried shadow",
                Rect::new(x0, film.y, x1 - x0, film.h),
                0.0,
            );
            strip(p, e, *piece, origin, x0, x1, film, 1.0);
            p.alpha = whole;
            p.outline(
                "piece carried",
                Rect::new(x0, film.y, x1 - x0, film.h),
                0.0,
                Ink::Accent,
                1.0,
                t.focus,
            );
        }
    }
    titles_lane(p, app, e, l, &grow);
    // Markers, pinned on the ruler wherever their moment plays, a faint line down
    // through the lanes.
    for marker in &edits.markers {
        for at in edits.timeline_of(*marker) {
            let x = e.x_of(at, l.film);
            if x < film.x || x > film.x + film.w {
                continue;
            }
            p.fill(
                "marker",
                Rect::centered(x, ruler.y + ruler.h / 2.0, s.sm, s.sm),
                s.xs,
                Ink::Primary,
                1.0,
            );
            let below = ruler.y + ruler.h;
            p.fill(
                "marker line",
                Rect::new(
                    x - t.focus / 4.0,
                    below,
                    t.focus / 2.0,
                    (area.y + area.h - below).max(0.0),
                ),
                0.0,
                Ink::Primary,
                look.disabled,
            );
        }
    }
    knobs(p, app, e, l, film, area, &grow);
    // The playhead, in the accent, a shade either side so it reads on
    // any frame, its head on the ruler.
    let x = e.x_of(position, l.film);
    if x >= film.x - 1.0 && x <= film.x + film.w + 1.0 {
        let line = Rect::new(
            x - t.focus / 2.0,
            ruler.y,
            t.focus,
            area.y + area.h - ruler.y,
        );
        p.fill(
            "playhead shade",
            Rect::new(
                line.x - t.hairline,
                line.y,
                line.w + 2.0 * t.hairline,
                line.h,
            ),
            0.0,
            Ink::Background,
            look.scrim,
        );
        p.fill("playhead", line, 0.0, Ink::Accent, 1.0);
        p.fill(
            "playhead head",
            Rect::centered(x, ruler.y + ruler.h / 2.0, s.md, ruler.h),
            s.xs,
            Ink::Accent,
            1.0,
        );
    }
    // The keyboard's ring on the handle grows with it.
    player_ring(p, app, Holder::Handle, || l.targets(), grow);
    // A drag's readout comes onto the ruler and goes.
    let start = p.len();
    let drawn = readout(p, app, e, l, (ruler, area), now);
    p.present(start, Slot::Readout, drawn, &app.presence, now);
    p.alpha = whole;
}

/// The light a track's waveform is drawn in: the game's glacier, the
/// microphone's lavender, another app's plain ink; a mix is mostly the game.
pub(crate) fn track_ink(role: TrackRole) -> Ink {
    match role {
        TrackRole::Game | TrackRole::Mix => Ink::Glacier,
        TrackRole::Mic => Ink::Halo,
        TrackRole::App => Ink::Primary,
    }
}

/// The time ruler: a tick at each step in view, the labelled ones up
/// its height with their time after them (but where `pins`, spans across, would
/// cut into it), the finer ones short at its foot.
fn ruler_ticks(p: &mut Painter<'_>, e: &Editor, l: &PlayerLayout, r: Rect, pins: &[(f64, f64)]) {
    let tokens = p.tokens;
    let (s, t, look) = (&tokens.space, &tokens.layout, &tokens.look);
    if r.h <= 0.0 {
        return;
    }
    let (from, span) = e.window();
    let (step, ticks) = glint_core::ruler::ticks(from, span, l.film.w, t.ruler_label, t.ruler_tick);
    let size = tokens.type_.label;
    let right = r.x + r.w;
    for tick in ticks {
        let x = e.x_of(tick.us, l.film);
        let (h, strength) = if tick.major {
            (r.h, look.tick)
        } else {
            (s.xs, look.tick_fine)
        };
        p.fill(
            "tick",
            Rect::new(x - t.hairline / 2.0, r.y + r.h - h, t.hairline, h),
            0.0,
            Ink::Secondary,
            strength,
        );
        if tick.major {
            let words = glint_core::ruler::label(tick.us, step);
            let x = x + s.xs;
            let end = x + p.text_width(&words, size, Weight::Regular);
            let cut = pins.iter().any(|(a, b)| *a < end && *b > x);
            if end <= right && !cut {
                p.text(
                    "tick time",
                    &words,
                    size,
                    Weight::Regular,
                    x,
                    r.y + r.h / 2.0,
                    Ink::Secondary,
                    1.0,
                );
            }
        }
    }
}

/// The selected piece's trim handles: an accent bar inside
/// each of its edges with a notch down its middle, wider under the hand and wider
/// still held, as a slider's bar grows.
fn trims(p: &mut Painter<'_>, app: &App, l: &PlayerLayout, film: Rect, now: Timestamp) {
    let tokens = p.tokens;
    let (s, t) = (&tokens.space, &tokens.layout);
    for (tail, r) in &l.trims {
        let grip = crate::view::Grip::of(app, Target::Trim(*tail), now);
        let w = t.trim * grip.tall(&tokens.slider) / tokens.slider.bar;
        let edge = r.x + r.w / 2.0;
        let bar = if *tail {
            Rect::new(edge - w, film.y, w, film.h)
        } else {
            Rect::new(edge, film.y, w, film.h)
        };
        p.fill("trim", bar, s.xs / 2.0, Ink::Accent, 1.0);
        let (cx, cy) = bar.center();
        p.fill(
            "trim notch",
            Rect::centered(cx, cy, t.hairline, s.lg),
            0.0,
            Ink::OnAccent,
            1.0,
        );
    }
}

/// A drag's readout on the ruler: the time it is at on a pill in the
/// accent, and, where it holds to an edge or a marker, a guide down through the
/// lanes, as Studio's are. `Some` when drawn.
fn readout(
    p: &mut Painter<'_>,
    app: &App,
    e: &Editor,
    l: &PlayerLayout,
    (ruler, area): (Rect, Rect),
    now: Timestamp,
) -> Option<Open> {
    let (at, holds) = app.dragged_at(now)?;
    let tokens = p.tokens;
    let s = &tokens.space;
    let x = e.x_of(at, l.film);
    if ruler.h <= 0.0 || x < l.film.x - 1.0 || x > l.film.x + l.film.w + 1.0 {
        return None;
    }
    if holds {
        let below = ruler.y + ruler.h;
        p.line(
            "snap guide",
            (x, below),
            (x, area.y + area.h),
            Ink::Accent,
            1.0,
        );
    }
    let words = glint_core::ruler::readout(at);
    let size = tokens.type_.label;
    let w = p.text_width(&words, size, Weight::Mono) + 2.0 * s.sm;
    // Beside the playhead's head, never over it, so both read.
    let left = glint_core::ruler::beside(x, w, (s.md, s.xs), (ruler.x, ruler.x + ruler.w));
    let pill = Rect::new(left, ruler.y, w, ruler.h);
    p.fill("readout", pill, ruler.h / 2.0, Ink::Accent, 1.0);
    p.text(
        "readout time",
        &words,
        size,
        Weight::Mono,
        pill.x + s.sm,
        pill.y + pill.h / 2.0,
        Ink::OnAccent,
        1.0,
    );
    Some(Open::Readout)
}

/// The titles' lane: each title's stretch, its first line on it; the
/// selected one, or the one being typed, chosen, with its ends' handles.
fn titles_lane(
    p: &mut Painter<'_>,
    app: &App,
    e: &Editor,
    l: &PlayerLayout,
    grow: &dyn Fn(Rect) -> Rect,
) {
    let tokens = p.tokens;
    let s = &tokens.space;
    let lane = grow(l.titles_lane);
    if lane.w <= 0.0 {
        return;
    }
    let mid = lane.y + lane.h / 2.0;
    p.fill("titles lane", lane, tokens.shape.radius_xs, Ink::Well, 1.0);
    let edits = e.edits();
    let chosen = e.title_selection();
    let typed = e.drafting.as_ref();
    let mut bars: Vec<(Option<usize>, Rect)> = l
        .title_bars
        .iter()
        .map(|(i, r)| (Some(*i), grow(*r)))
        .collect();
    // A new title being typed shows where it will be.
    if let Some(d) = typed.filter(|d| d.index.is_none()) {
        let inside = |x: f64| x.clamp(lane.x, lane.x + lane.w);
        let x0 = inside(e.x_of(d.title.from_us, l.film));
        let x1 = inside(e.x_of(d.title.to_us, l.film));
        if x1 - x0 >= 1.0 {
            bars.push((None, Rect::new(x0, lane.y, x1 - x0, lane.h)));
        }
    }
    for (i, r) in bars {
        let lit = typed.map_or(i.is_some() && i == chosen, |d| d.index == i);
        let hover = i.is_some_and(|i| app.hover == Target::TitleBar(i));
        p.chip(r, lit, hover);
        let words = match (i, typed) {
            (_, Some(d)) if d.index == i => d.title.words.as_str(),
            (Some(i), _) => edits.titles.get(i).map_or("", |t| t.words.as_str()),
            _ => "",
        };
        let line = words.lines().next().unwrap_or("");
        let room = r.w - 2.0 * s.sm;
        if room > s.sm && !line.is_empty() {
            p.text_within(
                "title words",
                line,
                tokens.type_.label,
                Weight::Regular,
                r.x + s.sm,
                mid,
                room,
                if lit { Ink::Accent } else { Ink::Primary },
                1.0,
            );
        }
        if lit {
            for x in [r.x, r.x + r.w] {
                p.fill(
                    "title handle",
                    Rect::centered(x, mid, s.xs, lane.h - 2.0 * s.xs),
                    s.xs / 2.0,
                    Ink::Accent,
                    1.0,
                );
            }
        }
    }
}

/// The titles over the picture at the playhead, on the frame the export
/// makes (the crop, else the picture): fading in and out, the one being typed
/// whole. The selected one, or the one typed, is outlined; a new one with nothing
/// typed yet shows a caret where its words will go. Over a gap or a dip they
/// stay, as the export lays them over everything.
pub(crate) fn titles(p: &mut Painter<'_>, app: &App, e: &Editor, picture: Rect, now: Timestamp) {
    let tokens = p.tokens;
    let focus = tokens.layout.focus;
    let frame = e.crop_on(picture).unwrap_or(picture);
    let position = us(app.playback.transport.position(now));
    let chosen = e.title_selection();
    for (i, title, shown) in e.shown_titles(position) {
        let typed = e.drafting.as_ref().is_some_and(|d| d.index == i);
        let lit = typed || (i.is_some() && i == chosen);
        let drawn = app
            .text_pictures
            .get(&title_key(&title.words))
            .filter(|_| !title.words.trim().is_empty());
        if let Some((_, drawn)) = drawn {
            let r = title_rect(&title, frame, (drawn.width, drawn.height));
            p.picture(false, "title", r, 0.0, 0.0, drawn, f64::from(shown));
            if lit {
                p.outline("title chosen", r, 0.0, Ink::Accent, 1.0, focus);
            }
        } else if typed {
            let h = title.tall() * frame.h;
            let (x, y) = title.top_left((frame.w, frame.h), (0.0, h));
            p.fill(
                "title caret",
                Rect::new(frame.x + x - focus / 2.0, frame.y + y, focus, h),
                0.0,
                Ink::Accent,
                1.0,
            );
        }
    }
}

/// A piece at another speed carries it on small glass at its start, where
/// there is room.
fn speed_pill(
    p: &mut Painter<'_>,
    piece: glint_core::edits::Piece,
    x0: f64,
    x1: f64,
    film: Rect,
    strength: f64,
) {
    if piece.is_recorded_speed() {
        return;
    }
    let tokens = p.tokens;
    let s = &tokens.space;
    let text = crate::clips_view::speed_text(piece.speed());
    let w = p.text_width(&text, tokens.type_.label, Weight::SemiBold) + 2.0 * s.sm;
    let h = tokens.layout.row * 0.75;
    // Clear of a trim handle at the piece's head.
    let x = x0 + tokens.layout.trim + s.xs;
    if x1 - x < w + s.xs {
        return;
    }
    let r = Rect::new(x, film.y + s.xs, w, h);
    let whole = p.alpha;
    p.alpha = whole * strength;
    p.glass_item("speed pill", r, h / 2.0, glint_ui::scene::Surface::Popover);
    p.text(
        "speed pill text",
        &text,
        tokens.type_.label,
        Weight::SemiBold,
        r.x + s.sm,
        r.y + h / 2.0,
        Ink::Primary,
        1.0,
    );
    p.alpha = whole;
}

/// A piece's filmstrip between `x0` and `x1` on `film` (what of it is in view),
/// its first frame at `origin`: a keyframe picture per tile, from the clip time
/// under it. Tiles share the piece evenly, so none is a sliver.
#[expect(
    clippy::too_many_arguments,
    reason = "one piece's strip and where it goes"
)]
fn strip(
    p: &mut Painter<'_>,
    e: &Editor,
    piece: glint_core::edits::Piece,
    origin: f64,
    x0: f64,
    x1: f64,
    film: Rect,
    strength: f64,
) {
    p.fill(
        "piece",
        Rect::new(x0, film.y, x1 - x0, film.h),
        0.0,
        Ink::Fill,
        strength,
    );
    let tile_w = (film.h * e.shape().unwrap_or(1.0)).max(1.0);
    let tiles = ((x1 - x0) / tile_w).round().max(1.0);
    let w = (x1 - x0) / tiles;
    let (_, span) = e.window();
    let us_per_px = span as f64 / film.w.max(1.0);
    let whole = std::mem::replace(&mut p.uv, e.shown_part());
    for k in 0..tiles as usize {
        // The clip time under the tile's middle.
        let x = x0 + (k as f64 + 0.5) * w;
        let into = ((x - origin) * us_per_px).clamp(0.0, piece.span_len() as f64);
        let source = piece.from_us + piece.source_len(into as u64);
        if let Some(picture) = e.film_at(source) {
            p.picture(
                false,
                "film",
                Rect::new(x0 + k as f64 * w, film.y, w, film.h),
                0.0,
                0.0,
                picture,
                strength,
            );
        }
    }
    p.uv = whole;
}

/// The crop on the picture drawn at `picture`, while the export panel is out,
/// as far as it is: what it leaves out is darkened and its edge is
/// the accent. With the panel closed the picture plays whole.
pub(crate) fn crop(p: &mut Painter<'_>, e: &Editor, picture: Rect, now: Timestamp) {
    let shown = e.panel_open(now).max(e.page_open(now)).clamp(0.0, 1.0);
    if shown <= 0.0 {
        return;
    }
    let Some(c) = e.crop_on(picture) else {
        return;
    };
    let tokens = p.tokens;
    let dim = tokens.look.crop_dim * shown;
    let right = picture.x + picture.w;
    let bottom = picture.y + picture.h;
    for r in [
        Rect::new(picture.x, picture.y, picture.w, c.y - picture.y),
        Rect::new(picture.x, c.y + c.h, picture.w, bottom - (c.y + c.h)),
        Rect::new(picture.x, c.y, c.x - picture.x, c.h),
        Rect::new(c.x + c.w, c.y, right - (c.x + c.w), c.h),
    ] {
        if r.w > 0.0 && r.h > 0.0 {
            p.fill("crop out", r, 0.0, Ink::Background, dim);
        }
    }
    // Its edge a hairline, its corners a viewfinder's brackets inside it, so the
    // frame reads at a glance without a heavy line round the picture.
    let (t, s) = (&tokens.layout, &tokens.space);
    p.outline("crop", c, 0.0, Ink::Accent, shown, t.hairline);
    let arm = s.xl.min(c.w / 2.0).min(c.h / 2.0);
    for (x, y, right, down) in [
        (c.x, c.y, true, true),
        (c.x + c.w, c.y, false, true),
        (c.x, c.y + c.h, true, false),
        (c.x + c.w, c.y + c.h, false, false),
    ] {
        let x0 = if right { x } else { x - arm };
        let y0 = if down { y } else { y - t.focus };
        p.fill(
            "crop corner",
            Rect::new(x0, y0, arm, t.focus),
            0.0,
            Ink::Accent,
            shown,
        );
        let x0 = if right { x } else { x - t.focus };
        let y0 = if down { y } else { y - arm };
        p.fill(
            "crop corner",
            Rect::new(x0, y0, t.focus, arm),
            0.0,
            Ink::Accent,
            shown,
        );
    }
}

/// Undo, redo, razor, marker, title and snapping, on the handle's bar, in their
/// groups with a hairline between each and before the view's speed.
pub(crate) fn tools(p: &mut Painter<'_>, app: &App, e: &Editor, l: &PlayerLayout) {
    let tokens = p.tokens;
    let (s, t) = (&tokens.space, &tokens.layout);
    let rects: Vec<Rect> = l.tools.iter().map(|(_, r)| *r).chain([l.speed]).collect();
    for w in rects.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b.x - (a.x + a.w) > s.sm {
            let x = (a.x + a.w + b.x) / 2.0;
            p.fill(
                "tools between",
                Rect::centered(x, a.y + a.h / 2.0, t.hairline, t.icon),
                0.0,
                Ink::Line,
                1.0,
            );
        }
    }
    for (tool, r) in &l.tools {
        let on = match tool {
            Tool::Snap => e.snapping,
            Tool::Scale => e.filled().is_some(),
            _ => false,
        };
        let can = crate::able::can(app, Target::Tool(*tool));
        p.chip(*r, on, app.hover == Target::Tool(*tool));
        p.icon(
            "tool",
            tool_icon(*tool),
            r.center(),
            if on { Ink::Accent } else { Ink::Primary },
            if can { 1.0 } else { tokens.look.disabled },
        );
    }
}

/// A preset's glyph.
fn mark_icon(mark: Mark) -> Icon {
    match mark {
        Mark::File => Icon::Video,
        Mark::Discord => Icon::Discord,
        Mark::Shorts => Icon::Shorts,
        Mark::X => Icon::Post,
    }
}

/// A destination as drawn: its number (0 a file, `n + 1` a preset), its rect, its
/// glyph and name, whether it is the one chosen, and whether it can take the edits.
struct Spot<'a> {
    n: usize,
    r: Rect,
    icon: Icon,
    name: &'a str,
    on: bool,
    can: bool,
}

/// Each destination `m` places that has a look.
fn spots<'a>(app: &'a App, m: &ExportPanel) -> Vec<Spot<'a>> {
    let chosen = app.destination().map_or(0, |i| i + 1);
    m.tiles
        .iter()
        .filter_map(|&(n, r)| {
            let (icon, name) = destination_look(app, n)?;
            let can = crate::able::can(app, Target::RenderTo(n));
            Some(Spot {
                n,
                r,
                icon,
                name,
                on: n == chosen,
                can,
            })
        })
        .collect()
}

/// The `n`th destination's glyph and name: 0 a file, `n + 1` a preset.
fn destination_look(app: &App, n: usize) -> Option<(Icon, &str)> {
    match n.checked_sub(1) {
        None => Some((Icon::Export, strings::FILE)),
        Some(i) => app
            .presets
            .presets
            .get(i)
            .map(|p| (mark_icon(p.mark), p.name.as_str())),
    }
}

/// A destination's glyph and name from `x` in `r`, its name cut to the room
/// `reserve` leaves at the right.
/// Transitions on the timeline: a set one's stretch along the film's
/// lower edge, and the knobs. A set knob carries its blend's glyph; a plain cut's
/// shows only while the pointer is on the timeline, its glyph a plus.
fn knobs(
    p: &mut Painter<'_>,
    app: &App,
    e: &Editor,
    l: &PlayerLayout,
    film: Rect,
    area: Rect,
    grow: &dyn Fn(Rect) -> Rect,
) {
    let tokens = p.tokens;
    let inside = |x: f64| x.clamp(film.x, film.x + film.w);
    let edge = tokens.layout.focus;
    for k in e.knobs() {
        let Some((a, b)) = k.span else {
            continue;
        };
        let (x0, x1) = (inside(e.x_of(a, l.film)), inside(e.x_of(b, l.film)));
        if x1 - x0 >= 1.0 {
            p.fill(
                "transition",
                Rect::new(x0, film.y + film.h - edge, x1 - x0, edge),
                0.0,
                Ink::Accent,
                1.0,
            );
        }
    }
    let (px, py) = app.pointer;
    let reach = l.knobs.first().map_or(0.0, |(_, r)| r.h / 2.0);
    let over =
        px >= area.x && px <= area.x + area.w && py >= area.y && py <= film.y + film.h + reach;
    for (knob, r) in &l.knobs {
        let r = grow(*r);
        let blend = e.transition(*knob).map_or(Blend::Cut, |t| t.blend);
        let open = e.knob == Some(*knob);
        let hovered = app.hover == Target::Transition(*knob);
        if blend == Blend::Cut && !(over || open) {
            continue;
        }
        p.glass_item("knob", r, r.h / 2.0, glint_ui::scene::Surface::Popover);
        if open {
            p.fill("knob lit", r, r.h / 2.0, Ink::Fill, 1.0);
        } else if hovered {
            p.fill("knob hover", r, r.h / 2.0, Ink::Fill, 1.0);
        }
        if open {
            p.outline("knob open", r, r.h / 2.0, Ink::Accent, 1.0, edge / 2.0);
        }
        let (icon, ink) = match blend {
            Blend::Cut => (Icon::Plus, Ink::Secondary),
            b => (blend_look(b).0, Ink::Accent),
        };
        p.icon("knob glyph", icon, r.center(), ink, 1.0);
    }
}

/// A blend's glyph and name.
fn blend_look(blend: Blend) -> (Icon, &'static str) {
    match blend {
        Blend::Cut => (Icon::Razor, strings::CUT),
        Blend::Dissolve => (Icon::Dissolve, strings::DISSOLVE),
        Blend::Dip => (Icon::Dip, strings::DIP),
    }
}

/// The open transition's menu: a row per blend, the chosen one checked,
/// then its length between shorter and longer. A plain cut's length is dim: it
/// shows what a blend chosen will take.
pub(crate) fn transition_menu(p: &mut Painter<'_>, app: &App, m: &TransitionMenu) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let Some(e) = app.editor.as_ref() else {
        return;
    };
    let Some(now) = e.knob.and_then(|k| e.transition(k)) else {
        return;
    };
    p.glass_item(
        "transition menu",
        m.rect,
        tokens.shape.radius_lg,
        glint_ui::scene::Surface::Menu,
    );
    for (blend, r) in &m.blends {
        if app.hover == Target::TransitionBlend(*blend) {
            p.fill(
                "transition hover",
                *r,
                tokens.shape.radius_sm,
                Ink::Fill,
                tokens.look.hover,
            );
        }
        let chosen = *blend == now.blend;
        let ink = if chosen { Ink::Accent } else { Ink::Primary };
        glyph_and_name(p, blend_look(*blend), *r, t.row, ink, 1.0);
        if chosen {
            p.icon(
                "transition set",
                Icon::Check,
                (r.x + r.w - t.row / 2.0, r.y + r.h / 2.0),
                Ink::Accent,
                1.0,
            );
        }
    }
    let dim = |on: bool| if on { 1.0 } else { tokens.look.disabled };
    // At an end of the lengths, disabled: faded, and no wash.
    let can = |longer: bool| crate::able::can(app, Target::TransitionLength(longer));
    let (shorter, longer) = (can(false), can(true));
    let washed = |longer: bool| app.hover == Target::TransitionLength(longer);
    p.chip(m.shorter, false, washed(false));
    p.icon(
        "shorter",
        Icon::Minus,
        m.shorter.center(),
        Ink::Secondary,
        dim(shorter),
    );
    let ink = if now.blend == Blend::Cut {
        Ink::Secondary
    } else {
        Ink::Primary
    };
    p.centered(
        "transition length",
        &crate::clips_view::length_seconds(now.us),
        m.length,
        ink,
    );
    p.chip(m.longer, false, washed(true));
    p.icon(
        "longer",
        Icon::Plus,
        m.longer.center(),
        Ink::Secondary,
        dim(longer),
    );
    // The keyboard's ring comes and goes with the menu.
    player_ring(p, app, Holder::Menu, || m.targets(), |r| r);
}

fn glyph_and_name(
    p: &mut Painter<'_>,
    look: (Icon, &str),
    r: Rect,
    reserve: f64,
    ink: Ink,
    opacity: f64,
) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let cy = r.y + r.h / 2.0;
    p.icon(
        "destination glyph",
        look.0,
        (r.x + s.sm + t.icon / 2.0, cy),
        ink,
        opacity,
    );
    let x = r.x + s.sm + t.icon + s.sm;
    p.text_within(
        "destination name",
        look.1,
        tokens.type_.body,
        Weight::Regular,
        x,
        cy,
        (r.x + r.w - reserve - x).max(0.0),
        ink,
        opacity,
    );
}

/// The head row's export button: the view's one primary action, a pill
/// in the accent's tint with the export glyph and its word. Pressed, it opens the
/// export panel, and its edge is lit while the panel is open. A render running
/// fills it from the left as far as it has come, so the progress shows with the
/// panel closed; done, its glyph is the check, landing from its pulse.
pub(crate) fn export_button(p: &mut Painter<'_>, app: &App, e: &Editor, r: Rect, now: Timestamp) {
    let tokens = p.tokens;
    let (t, s, look) = (&tokens.layout, &tokens.space, &tokens.look);
    let radius = r.h / 2.0;
    let hover = app.hover == Target::ExportPage;
    p.fill("export button", r, radius, Ink::Accent, look.chosen);
    if hover {
        let more = look.chosen * (look.hover - 1.0);
        p.fill("export button hover", r, radius, Ink::Accent, more);
    }
    let edge = if e.page { 1.0 } else { look.chosen_edge };
    p.outline(
        "export button edge",
        r,
        radius,
        Ink::Accent,
        edge,
        t.hairline,
    );
    if let Some(at) = e.ember.or(e.unsaved) {
        ember(
            p,
            app,
            "export button ember",
            r,
            radius,
            now.saturating_since(at),
        );
    }
    let mut glyph = (Icon::Export, 1.0);
    match e.export {
        Some(x) if x.done_at.is_some() => {
            let since = x
                .done_at
                .map_or_else(Default::default, |at| now.saturating_since(at));
            glyph = (
                Icon::Check,
                export_settle::settle(tokens, since, app.reduced).scale,
            );
        }
        Some(x) if !x.failed => {
            let w = (r.w * f64::from(x.share)).clamp(r.h, r.w);
            p.fill(
                "export button progress",
                Rect::new(r.x, r.y, w, r.h),
                radius,
                Ink::Accent,
                look.chosen * look.hover,
            );
        }
        _ => {}
    }
    // The glyph and the word in the pill's middle, as on the buttons it opens.
    let word = p.text_width(strings::EXPORT, tokens.type_.body, Weight::Medium);
    let pair = t.icon + s.sm + word;
    let cy = r.y + r.h / 2.0;
    let cx = r.x + (r.w - pair + t.icon) / 2.0;
    p.icon_sized(
        "export button glyph",
        glyph.0,
        (cx, cy),
        t.icon * glyph.1,
        Ink::Accent,
        1.0,
    );
    p.text(
        "export button word",
        strings::EXPORT,
        tokens.type_.body,
        Weight::Medium,
        cx + t.icon / 2.0 + s.sm,
        cy,
        Ink::Primary,
        1.0,
    );
}

/// The head row's share button: the send glyph in a chip; pressed, it
/// opens the share panel, and it is lit while the panel is open.
pub(crate) fn share_button(p: &mut Painter<'_>, app: &App, e: &Editor, r: Rect) {
    p.chip(r, e.panel, app.hover == Target::ExportPanel);
    let ink = if e.panel { Ink::Accent } else { Ink::Primary };
    p.icon("share button", Icon::Send, r.center(), ink, 1.0);
}

/// The export page, as far as it has come in over the editor: back and
/// the clip's title; its panel from the right, as the editor's chrome leaves; and
/// play under the picture, which the player carries to the page's stage.
pub(crate) fn export_page(
    p: &mut Painter<'_>,
    app: &App,
    e: &Editor,
    title: &str,
    g: &PageLayout,
    now: Timestamp,
) {
    let tokens = p.tokens;
    let k = e.page_open(now).clamp(0.0, 1.0);
    if k <= 0.0 {
        return;
    }
    let shift = (1.0 - k) * tokens.motion.export.page_shift;
    let whole = p.alpha;
    p.alpha = whole * k;
    p.chip(g.back, false, app.hover == Target::ExportPage);
    p.icon("page back", Icon::Left, g.back.center(), Ink::Primary, 1.0);
    p.text_within(
        "page title",
        title,
        tokens.type_.title,
        Weight::SemiBold,
        g.title.x,
        g.title.y + g.title.h / 2.0,
        g.title.w,
        Ink::Primary,
        1.0,
    );
    let m = &g.panel;
    // The settings that matter came or went: the panel's glass grows or shrinks to
    // them, and what is under them slides with its foot.
    let (rows, made_share) = (
        app.grows.outs(m.outs_shown, now),
        growth(app, m, now, tokens).made.clamp(0.0, 1.0),
    );
    let pitch = match m.outs.as_slice() {
        [a, b, ..] => b.1.y - a.1.y,
        _ => 0.0,
    };
    let below = (rows - m.outs_shown as f64) * pitch;
    let made_room = tokens.space.sm + tokens.layout.row;
    let made_glass = if m.copy.is_some() {
        (made_share - 1.0) * made_room
    } else {
        made_share * made_room
    };
    p.dx += shift;
    let glass = Rect::new(m.rect.x, m.rect.y, m.rect.w, m.rect.h + below + made_glass);
    p.shadow("page panel shadow", glass, tokens.shape.radius_lg);
    p.glass_item("page panel", glass, tokens.shape.radius_lg, Surface::Card);
    tiles(p, app, m);
    for (name, r) in &m.labels {
        setting_name(p, name, *r);
    }
    format_row(p, app, m);
    shapes(p, app, e, m);
    if let Some(r) = m.webcam {
        webcam_row(p, app, e, r, now);
    }
    // Each comes in only once what is under it has slid clear of it.
    let content = p.alpha;
    let clear = tokens.layout.row / pitch.max(1.0);
    for (i, (name, r)) in m.outs.iter().enumerate() {
        let k = ((rows - i as f64 - clear) / (1.0 - clear).max(1e-6)).clamp(0.0, 1.0);
        if k > 0.0 {
            p.alpha = content * k;
            setting_name(p, name, *r);
            match i {
                0 => size_row(p, app, e, m),
                1 => rate_row(p, app, e, m),
                _ => {
                    quality_row(p, app, m, now);
                    caps(p, app, e, m);
                }
            }
        }
    }
    p.alpha = content;
    p.dy += below;
    makes(p, app, e, m);
    action(p, app, e, m.export, now);
    p.alpha = content * made_share;
    made(p, app, e, m, now);
    p.alpha = content;
    p.dy -= below;
    p.dx -= shift;
    page_transport(p, app, g, now);
    // The keyboard's ring, on the page's control it is on.
    if let Some(focus) = app.focus.filter(|_| app.clips.field.is_none())
        && let Some((r, target)) = g.targets().into_iter().find(|(_, t)| t.same(focus))
    {
        p.focus_ring(r, crate::clips_view::ring_round(target, r, tokens));
    }
    p.alpha = whole;
}

/// A setting's name at the head of its row on the page.
fn setting_name(p: &mut Painter<'_>, name: &str, r: Rect) {
    p.text(
        "page setting",
        name,
        p.tokens.type_.label,
        Weight::Medium,
        r.x,
        r.y + r.h / 2.0,
        Ink::Secondary,
        1.0,
    );
}

/// The page's formats, the one chosen in the accent.
fn format_row(p: &mut Painter<'_>, app: &App, m: &ExportPanel) {
    let slot = |(c, r): &(Option<Codec>, Rect)| {
        let on = app.output.codec == *c;
        (Target::OutFormat(*c), format_name(*c).to_owned(), on, *r)
    };
    let formats: Vec<_> = m.formats.iter().map(slot).collect();
    out_segments(p, app, ("formats", "formats edge"), &formats);
}

/// A cap at or past the clip's own is its own: the first slot.
fn own(cap: u32, of: u32) -> u32 {
    if cap >= of { 0 } else { cap }
}

/// The page's picture sizes, by their shorter side.
fn size_row(p: &mut Painter<'_>, app: &App, e: &Editor, m: &ExportPanel) {
    let short = e
        .makes(None, &app.presets.ladder)
        .map_or(0, |(w, h, _)| w.min(h));
    let slot = |(v, r): &(u32, Rect)| {
        let shown = if *v == 0 { short } else { *v };
        let label = format!("{shown}{}", strings::LINES);
        let on = own(app.output.max_size, short) == *v;
        (Target::OutSize(*v), label, on, *r)
    };
    let sizes: Vec<_> = m.sizes.iter().map(slot).collect();
    out_segments(p, app, ("sizes", "sizes edge"), &sizes);
}

/// The page's frame rates.
fn rate_row(p: &mut Painter<'_>, app: &App, e: &Editor, m: &ExportPanel) {
    let fps = e.grid.fps();
    let slot = |(v, r): &(u32, Rect)| {
        let shown = if *v == 0 { fps } else { *v };
        let on = own(app.output.max_fps, fps) == *v;
        (Target::OutRate(*v), shown.to_string(), on, *r)
    };
    let rates: Vec<_> = m.rates.iter().map(slot).collect();
    out_segments(p, app, ("rates", "rates edge"), &rates);
}

/// The page's quality slider with its bitrate, where no cap sets it.
fn quality_row(p: &mut Painter<'_>, app: &App, m: &ExportPanel, now: Timestamp) {
    let Some(r) = m.quality else {
        return;
    };
    let can = crate::able::can(app, Target::OutQuality(0.0));
    let kbps = app.output.bitrate_kbps;
    p.slider(
        r,
        Output::place_of(kbps),
        Reads::unless(can, Reads::Inactive),
        crate::view::Grip::of(app, Target::OutQuality(0.0), now),
    );
    let words = format!("{} {}", mbps(kbps), strings::MBPS);
    let size = p.tokens.type_.label;
    let w = p.text_width(&words, size, Weight::Mono);
    p.text(
        "quality",
        &words,
        size,
        Weight::Mono,
        m.makes.x + m.makes.w - w,
        r.y + r.h / 2.0,
        if can { Ink::Primary } else { Ink::Secondary },
        1.0,
    );
}

/// A segmented row of the page's: each slot's target, its words, whether it is
/// the one chosen, and its rect.
fn out_segments(
    p: &mut Painter<'_>,
    app: &App,
    ids: (&'static str, &'static str),
    slots: &[(Target, String, bool, Rect)],
) {
    let look = &p.tokens.look;
    let grounds: Vec<((), Rect)> = slots.iter().map(|s| ((), s.3)).collect();
    if !segments_ground(p, ids, &grounds) {
        return;
    }
    for (target, words, on, r) in slots {
        let can = crate::able::can(app, *target);
        segment(p, "shape on", *r, *on, app.hover == *target);
        let ink = if *on { Ink::OnAccent } else { Ink::Primary };
        let whole = p.alpha;
        p.alpha = whole * if can || *on { 1.0 } else { look.disabled };
        p.centered("out", words, *r, ink);
        p.alpha = whole;
    }
}

/// A format's name: the clip's own, or its codec's.
fn format_name(codec: Option<Codec>) -> &'static str {
    match codec {
        None => strings::ORIGINAL,
        Some(Codec::H264) => strings::H264,
        Some(Codec::Hevc) => strings::HEVC,
        Some(Codec::Av1) => strings::AV1,
    }
}

/// A bitrate in megabits a second, to the half: 16, 11.5.
fn mbps(kbps: u32) -> String {
    let m = f64::from(kbps) / 1000.0;
    if (m - m.round()).abs() < 1e-9 {
        format!("{m:.0}")
    } else {
        format!("{m:.1}")
    }
}

/// Under the page's picture: play, and where the playhead is of how long.
fn page_transport(p: &mut Painter<'_>, app: &App, g: &PageLayout, now: Timestamp) {
    let tokens = p.tokens;
    let transport = &app.playback.transport;
    p.chip(g.play, false, app.hover == Target::PlayPause);
    let glyph = if transport.playing {
        Icon::Pause
    } else {
        Icon::Play
    };
    p.icon("page play", glyph, g.play.center(), Ink::Primary, 1.0);
    let ms = |d: std::time::Duration| u64::try_from(d.as_millis()).unwrap_or(0);
    let at = crate::clips_view::length_text(ms(transport.position(now)));
    let of = format!(
        " / {}",
        crate::clips_view::length_text(ms(transport.duration))
    );
    if g.time.w <= 0.0 {
        return;
    }
    let (size, cy) = (tokens.type_.label, g.play.y + g.play.h / 2.0);
    let w = p.text(
        "page time",
        &at,
        size,
        Weight::Mono,
        g.time.x,
        cy,
        Ink::Primary,
        1.0,
    );
    p.text(
        "page length",
        &of,
        size,
        Weight::Mono,
        g.time.x + w,
        cy,
        Ink::Secondary,
        1.0,
    );
}

/// The export panel, as far as it has come out of `button`: its glass
/// grows from the button on its spring, then its content comes in, settling into
/// place. Top to bottom: where the render goes, the picture's shape, the webcam's
/// pictures, export, and once a render is made, what can be done with it.
pub(crate) fn export_panel(
    p: &mut Painter<'_>,
    app: &App,
    e: &Editor,
    button: Rect,
    m: &ExportPanel,
    now: Timestamp,
) {
    let tokens = p.tokens;
    let k = e.panel_open(now);
    if k <= 0.0 {
        return;
    }
    let g = growth(app, m, now, tokens);
    let grown = Rect::new(m.rect.x, m.rect.y, m.rect.w, m.rect.h + g.glass);
    let o = glint_ui::motions::export_opening::opening(tokens, button, grown, k);
    let whole = p.alpha;
    p.alpha = whole * o.glass_opacity;
    p.shadow("export panel shadow", o.glass, o.radius);
    p.glass_glint(
        "export panel",
        o.glass,
        o.radius,
        Surface::Popover,
        app.glint.sample(tokens, now),
        1.0,
    );
    if o.content > 0.0 {
        // The keyboard's ring rides the row it is in: it settles with the content,
        // comes and goes with the caps and slides with what is under them.
        let ring = |p: &mut Painter<'_>, holder| player_ring(p, app, holder, || m.targets(), |r| r);
        p.alpha = whole * o.content;
        p.dx += o.shift.0;
        p.dy += o.shift.1;
        tiles(p, app, m);
        ring(p, Holder::Tiles);
        let content = p.alpha;
        p.alpha = content * g.caps;
        if m.caps.is_empty() {
            gone_caps(p, app, m);
        } else {
            caps(p, app, e, m);
        }
        ring(p, Holder::Caps);
        p.alpha = content;
        p.dy += g.below;
        makes(p, app, e, m);
        shapes(p, app, e, m);
        if let Some(r) = m.webcam {
            webcam_row(p, app, e, r, now);
        }
        action(p, app, e, m.export, now);
        ring(p, Holder::Below);
        p.alpha = content * g.made.clamp(0.0, 1.0);
        made(p, app, e, m, now);
        ring(p, Holder::Made);
        p.alpha = content;
        p.dy -= g.below;
        p.dx -= o.shift.0;
        p.dy -= o.shift.1;
    }
    p.alpha = whole;
}

/// Where the render goes: a tile per destination, its glyph in it and its
/// name under it; the chosen one in the accent; one that cannot take the edits
/// (too long for it, or a cap too small) dimmed. While a render runs only its
/// own stays.
fn tiles(p: &mut Painter<'_>, app: &App, m: &ExportPanel) {
    let tokens = p.tokens;
    let (s, look) = (&tokens.space, &tokens.look);
    let whole = p.alpha;
    for Spot {
        n,
        r,
        icon,
        name,
        on,
        can,
    } in spots(app, m)
    {
        let hover = app.hover == Target::RenderTo(n);
        p.alpha = whole * if can { 1.0 } else { look.disabled };
        let tile = Rect::new(r.x, r.y, r.w, r.w);
        let radius = tokens.shape.radius_md;
        if on {
            p.chosen("destination on", tile, radius, 1.0);
        } else {
            p.ground("destination", tile, radius, hover);
        }
        let ink = if on { Ink::Accent } else { Ink::Primary };
        p.icon("destination glyph", icon, tile.center(), ink, 1.0);
        let size = tokens.type_.label;
        let room = r.w + s.sm;
        let w = p.text_width(name, size, Weight::Medium).min(room);
        let cy = r.y + r.h - size * tokens.type_.line / 2.0;
        let ink = if on { Ink::Primary } else { Ink::Secondary };
        p.text_within(
            "destination name",
            name,
            size,
            Weight::Medium,
            r.x + (r.w - w) / 2.0,
            cy,
            room,
            ink,
            1.0,
        );
    }
    p.alpha = whole;
}

/// How far the export panel's rows that come and go have come.
struct Growth {
    /// How much the caps row shows, 0 to 1: none while what slides under it still
    /// covers any of it, so the two never overlap.
    caps: f64,
    /// The made row's share, 0 to 1.
    made: f64,
    /// How far what is under the caps row sits from where the layout puts it.
    below: f64,
    /// How much taller the glass is than the layout's.
    glass: f64,
}

/// The rows' growth at `now`: a row shown grows into the room the layout gives it
/// (what is under it starts a row higher and slides down); a row gone leaves its
/// room as it fades, and what is under it slides up into it.
fn growth(
    app: &App,
    m: &ExportPanel,
    now: Timestamp,
    tokens: &glint_core::tokens::Tokens,
) -> Growth {
    use crate::keyed::Row;
    let (t, s) = (&tokens.layout, &tokens.space);
    let caps_shown = !m.caps.is_empty();
    let made_shown = m.copy.is_some();
    let share = |row, shown: bool| {
        app.grows
            .at(row, now)
            .unwrap_or(if shown { 1.0 } else { 0.0 })
    };
    let (caps, made) = (share(Row::Caps, caps_shown), share(Row::Made, made_shown));
    let caps_room = t.row + s.sm;
    let made_room = s.sm + t.row;
    // The share of its room at which the row below has slid clear of it.
    let clear = t.row / caps_room;
    let below = if caps_shown {
        -(1.0 - caps) * caps_room
    } else {
        caps * caps_room
    };
    let made_glass = if made_shown {
        -(1.0 - made) * made_room
    } else {
        made * made_room
    };
    Growth {
        caps: ((caps - clear) / (1.0 - clear)).clamp(0.0, 1.0),
        made,
        below,
        glass: below + made_glass,
    }
}

/// A caps row that went: the last place's caps, where they were, fading
/// as what was under them slides up over them.
fn gone_caps(p: &mut Painter<'_>, app: &App, m: &ExportPanel) {
    let t = &p.tokens.layout;
    let Some(preset) = app.grows.caps_of.and_then(|i| app.presets.presets.get(i)) else {
        return;
    };
    if p.alpha <= 0.0 || preset.caps.len() < 2 {
        return;
    }
    // Where they were: what was under them now starts there.
    let r = m.makes;
    let part = r.w / preset.caps.len() as f64;
    let rects: Vec<(f64, Rect)> = preset
        .caps
        .iter()
        .enumerate()
        .map(|(i, c)| (*c, Rect::new(r.x + i as f64 * part, r.y, part, t.row)))
        .collect();
    cap_row(p, &rects, preset.size_mb, None, false, true, &[]);
}

/// The chosen place's size caps, as the layout places them.
fn caps(p: &mut Painter<'_>, app: &App, e: &Editor, m: &ExportPanel) {
    let chosen = app
        .destination()
        .and_then(|i| app.presets.presets.get(i))
        .map_or(0.0, |p| p.size_mb);
    let held = e.exporting();
    let hover = match app.hover {
        Target::Cap(i) => Some(i),
        _ => None,
    };
    // A cap too small for the edits is dimmed, as a place is.
    let fits: Vec<bool> = match app.destination() {
        Some(d) => (0..m.caps.len()).map(|c| app.cap_fits(d, c)).collect(),
        None => Vec::new(),
    };
    cap_row(p, &m.caps, chosen, hover, held, false, &fits);
}

/// A row of caps: a segmented row as the shapes are, each with its MB, the one
/// `chosen` in the accent. A row that went (`gone`) names its chosen ground apart, so
/// the touch layer does not take it for a choice.
fn cap_row(
    p: &mut Painter<'_>,
    caps: &[(f64, Rect)],
    chosen: f64,
    hover: Option<usize>,
    held: bool,
    gone: bool,
    fits: &[bool],
) {
    let look = &p.tokens.look;
    if !segments_ground(p, ("caps", "caps edge"), caps) {
        return;
    }
    for (i, (cap, r)) in caps.iter().enumerate() {
        let on = (cap - chosen).abs() < 1e-9;
        let id = if gone { "cap gone" } else { "shape on" };
        segment(p, id, *r, on, hover == Some(i));
        let ink = if on { Ink::OnAccent } else { Ink::Primary };
        let label = format!("{cap} {}", strings::MEGABYTES);
        let whole = p.alpha;
        let fit = fits.get(i).copied().unwrap_or(true);
        p.alpha = whole
            * if (held && !on) || !fit {
                look.disabled
            } else {
                1.0
            };
        p.centered("cap", &label, *r, ink);
        p.alpha = whole;
    }
}

/// What the chosen place makes of the edits, centered on its line:
/// `1080 × 1920 · 60 fps`, and the cap it is held to when it offers no choice of
/// caps (a row of caps shows the one chosen). Nothing when it cannot take them.
fn makes(p: &mut Painter<'_>, app: &App, e: &Editor, m: &ExportPanel) {
    let tokens = p.tokens;
    let Some(((w, h, fps), cap)) = app.destination_makes() else {
        return;
    };
    let dot = strings::DOT;
    let mut words = format!(
        "{w} {} {h}  {dot}  {fps} {}",
        strings::TIMES,
        strings::FPS_UNIT
    );
    if cap > 0.0 && m.caps.is_empty() {
        words.push_str(&format!("  {dot}  {cap} {}", strings::MEGABYTES));
    } else if cap <= 0.0 && m.outs_shown > 0 {
        // About how big: its bitrate over its length.
        let seconds = e.edits().duration() as f64 / 1e6;
        let bytes = f64::from(app.output.bitrate_kbps) * 125.0 * seconds;
        let size = crate::clips_view::size_text(bytes as u64);
        words.push_str(&format!("  {dot}  {}{size}", strings::ABOUT));
    }
    let size = tokens.type_.label;
    let r = m.makes;
    let width = p.text_width(&words, size, Weight::Mono).min(r.w);
    p.text_within(
        "makes",
        &words,
        size,
        Weight::Mono,
        r.x + (r.w - width) / 2.0,
        r.y + r.h / 2.0,
        r.w,
        Ink::Secondary,
        1.0,
    );
}

/// The picture's shape: one segmented row, the whole picture first, then
/// each crop shape by its ratio; the one the edits have in the accent. A
/// destination with a shape of its own (a short is upright) holds the others
/// back.
fn shapes(p: &mut Painter<'_>, app: &App, e: &Editor, m: &ExportPanel) {
    let look = &p.tokens.look;
    if !segments_ground(p, ("shapes", "shapes edge"), &m.shapes) {
        return;
    }
    // `None`: the whole picture; `Some(None)`: a crop of no shape offered.
    let current = e.edits().crop().map(|k| Aspect::of(&k, e.frame()));
    for (shape, r) in &m.shapes {
        let on = match current {
            None => shape.is_none(),
            Some(a) => a.is_some() && a == *shape,
        };
        let target = shape.map_or(Target::Uncrop, Target::Aspect);
        let can = crate::able::can(app, target);
        segment(p, "shape on", *r, on, app.hover == target);
        let ink = if on { Ink::OnAccent } else { Ink::Primary };
        let strength = if can || on { 1.0 } else { look.disabled };
        match shape {
            None => p.icon("shape", Icon::Image, r.center(), ink, strength),
            Some(aspect) => {
                let whole = p.alpha;
                p.alpha = whole * strength;
                p.centered("shape", ratio(*aspect), *r, ink);
                p.alpha = whole;
            }
        }
    }
}

/// A segmented row's ground, from its first slot to its last: a fill in a hairline.
/// `false` when it has none.
fn segments_ground<T>(
    p: &mut Painter<'_>,
    ids: (&'static str, &'static str),
    slots: &[(T, Rect)],
) -> bool {
    let (Some((_, first)), Some((_, last))) = (slots.first(), slots.last()) else {
        return false;
    };
    let ground = Rect::new(first.x, first.y, last.x + last.w - first.x, first.h);
    let (radius, hairline) = (p.tokens.shape.radius_sm, p.tokens.layout.hairline);
    p.fill(ids.0, ground, radius, Ink::Fill, 1.0);
    p.outline(ids.1, ground, radius, Ink::Line, 1.0, hairline);
    true
}

/// One segment's ground inside `r`: the accent when `on`, else a wash under the hand.
fn segment(p: &mut Painter<'_>, on_id: &'static str, r: Rect, on: bool, hover: bool) {
    let (xs, small) = (p.tokens.space.xs, p.tokens.shape.radius_xs);
    let inner = Rect::new(r.x + xs / 2.0, r.y + xs / 2.0, r.w - xs, r.h - xs);
    if on {
        p.fill(on_id, inner, small, Ink::Accent, 1.0);
    } else if hover {
        p.fill("shape hover", inner, small, Ink::Fill, 1.0);
    }
}

/// The webcam's pictures or the clip's: the camera, its name, a switch.
fn webcam_row(p: &mut Painter<'_>, app: &App, e: &Editor, r: Rect, now: Timestamp) {
    let tokens = p.tokens;
    let (t, s, look) = (&tokens.layout, &tokens.space, &tokens.look);
    let can = crate::able::can(app, Target::Webcam);
    let on = e.edits().webcam;
    let hover = app.hover == Target::Webcam;
    let strength = if can { 1.0 } else { look.disabled };
    let cy = r.y + r.h / 2.0;
    let ink = if on { Ink::Accent } else { Ink::Primary };
    p.icon(
        "webcam glyph",
        Icon::Camera,
        (r.x + t.icon / 2.0, cy),
        ink,
        strength,
    );
    p.text(
        "webcam name",
        strings::SOURCE_CAMERA,
        tokens.type_.body,
        Weight::Medium,
        r.x + t.icon + s.sm,
        cy,
        Ink::Primary,
        strength,
    );
    let thumb = crate::widgets::Thumb::of(app, Target::Webcam, on, now);
    crate::widgets::switch(p, r, thumb, hover, strength);
}

/// Export, across the panel's foot: the accent pill with the glyph and
/// its word, the panel's one primary action, dimmed when the chosen destination
/// cannot take the edits. Running, it is a track the accent fills as the render
/// comes on, with stop at its end; done, the check lands from its pulse.
fn action(p: &mut Painter<'_>, app: &App, e: &Editor, r: Rect, now: Timestamp) {
    let tokens = p.tokens;
    let (t, look) = (&tokens.layout, &tokens.look);
    let radius = r.h / 2.0;
    let can = crate::able::can(app, Target::Export);
    let hover = app.hover == Target::Export;
    match e.export {
        Some(x) if x.done_at.is_some() => {
            let since = x
                .done_at
                .map_or_else(Default::default, |at| now.saturating_since(at));
            let settle = export_settle::settle(tokens, since, app.reduced);
            p.fill("export", r, radius, Ink::Accent, 1.0);
            if hover {
                p.fill("export hover", r, radius, Ink::Primary, look.chosen);
            }
            p.icon_sized(
                "export done",
                Icon::Check,
                r.center(),
                t.icon * settle.scale,
                Ink::OnAccent,
                1.0,
            );
        }
        Some(x) if !x.failed => progress(p, r, x.share, hover),
        _ => {
            let strength = if can { 1.0 } else { look.disabled };
            p.fill("export", r, radius, Ink::Accent, strength);
            if hover {
                p.fill("export hover", r, radius, Ink::Primary, look.chosen);
            }
            if let Some(at) = e.ember {
                ember(p, app, "export ember", r, radius, now.saturating_since(at));
            }
            // What to see to before it is tried again, where it is.
            let word = if e.ember.is_some() && e.disk_full {
                strings::DISK_FULL
            } else {
                strings::EXPORT
            };
            glyph_word(p, r, Icon::Export, word, Ink::OnAccent, strength);
        }
    }
}

/// A pill that fills as something comes on, `share` of it done: how far in its middle,
/// and stop at its end.
pub(crate) fn progress(p: &mut Painter<'_>, r: Rect, share: f32, hover: bool) {
    let tokens = p.tokens;
    let (t, look) = (&tokens.layout, &tokens.look);
    let (radius, cy) = (r.h / 2.0, r.y + r.h / 2.0);
    p.fill("export track", r, radius, Ink::Fill, 1.0);
    p.outline(
        "export track edge",
        r,
        radius,
        Ink::Accent,
        look.chosen_edge,
        t.hairline,
    );
    let w = (r.w * f64::from(share)).clamp(r.h, r.w);
    p.fill(
        "export progress",
        Rect::new(r.x, r.y, w, r.h),
        radius,
        Ink::Accent,
        1.0,
    );
    if hover {
        p.fill("export hover", r, radius, Ink::Primary, look.chosen);
    }
    // How far it has come, in its middle, in figures that do not shift: on
    // the accent once the fill has passed under it.
    let words = format!("{} {}", (share * 100.0).floor(), strings::PERCENT);
    let size = tokens.type_.body;
    let width = p.text_width(&words, size, Weight::Mono);
    let ink = if w >= (r.w + width) / 2.0 {
        Ink::OnAccent
    } else {
        Ink::Primary
    };
    p.text(
        "export share",
        &words,
        size,
        Weight::Mono,
        r.x + (r.w - width) / 2.0,
        cy,
        ink,
        1.0,
    );
    // Stop, at the end the fill comes to.
    let ink = if w >= r.w - r.h / 2.0 {
        Ink::OnAccent
    } else {
        Ink::Primary
    };
    p.icon(
        "export stop",
        Icon::Close,
        (r.x + r.w - r.h / 2.0, cy),
        ink,
        1.0,
    );
}

/// Something failed `since` ago: the warm ember on the control it began from.
pub(crate) fn ember(
    p: &mut Painter<'_>,
    app: &App,
    id: &'static str,
    r: Rect,
    radius: f64,
    since: std::time::Duration,
) {
    let em = glint_ui::motions::export_opening::ember(p.tokens, since, app.reduced);
    p.ember(id, r, radius, em.edge, em.glow);
}

/// A glyph and its word, the two centered in `r`.
pub(crate) fn glyph_word(
    p: &mut Painter<'_>,
    r: Rect,
    icon: Icon,
    word: &str,
    ink: Ink,
    strength: f64,
) {
    let tokens = p.tokens;
    let (t, s) = (&tokens.layout, &tokens.space);
    let size = tokens.type_.body;
    let w = p.text_width(word, size, Weight::Medium);
    let x = r.x + (r.w - (t.icon + s.sm + w)) / 2.0;
    let cy = r.y + r.h / 2.0;
    p.icon("glyph", icon, (x + t.icon / 2.0, cy), ink, strength);
    p.text(
        "word",
        word,
        size,
        Weight::Medium,
        x + t.icon + s.sm,
        cy,
        ink,
        strength,
    );
}

/// Copy, reveal and send for the last render, each its glyph and
/// its word, under export once a render is made.
fn made(p: &mut Painter<'_>, app: &App, e: &Editor, m: &ExportPanel, now: Timestamp) {
    let tokens = p.tokens;
    let look = &tokens.look;
    let radius = tokens.shape.radius_sm;
    let ground = |p: &mut Painter<'_>, r: Rect, on: bool, hover: bool| {
        if on {
            p.chosen("made on", r, radius, 1.0);
        } else {
            p.ground("made", r, radius, hover);
        }
    };
    let copied = if e.copied { Icon::Check } else { Icon::Copy };
    for (r, target, icon, word, on) in [
        (m.copy, Target::Copy, copied, strings::COPY, e.copied),
        (
            m.reveal,
            Target::Reveal,
            Icon::Folder,
            strings::REVEAL,
            false,
        ),
    ] {
        if let Some(r) = r {
            ground(p, r, on, app.hover == target);
            let ink = if on { Ink::Accent } else { Ink::Primary };
            glyph_word(p, r, icon, word, ink, 1.0);
        }
    }
    if let Some(r) = m.send {
        let hover = app.hover == Target::Send;
        let sending = app.sending();
        match sending {
            Some(Sending::Sent(_)) => {
                ground(p, r, true, hover);
                glyph_word(p, r, Icon::Check, strings::SHARE, Ink::Accent, 1.0);
            }
            Some(Sending::Running) => {
                ground(p, r, false, false);
                glyph_word(
                    p,
                    r,
                    Icon::Send,
                    strings::SHARE,
                    Ink::Primary,
                    look.disabled,
                );
            }
            None | Some(Sending::Failed(_)) => {
                ground(p, r, false, hover);
                if let Some(Sending::Failed(at)) = sending {
                    ember(p, app, "share ember", r, radius, now.saturating_since(at));
                }
                glyph_word(p, r, Icon::Send, strings::SHARE, Ink::Primary, 1.0);
            }
        }
    }
}
