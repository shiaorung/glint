//! The intro: every launch, over the night, a
//! streak of light falls in and writes the ring, and the glint is struck where the
//! ring ends, on the intro cue. The finished mark doubles as the loading screen: it
//! holds until the app is ready. Then it goes as "Welcome back" is written in light;
//! the greeting's last stroke carries on up to the Island and draws its outline as
//! the night gives way to the app.
//!
//! The greeting's writing is one rare segment past the rare tier's max:
//! a hand's pace. Everything else is within it.
//!
//! Reduced motion: the finished mark fades in over the night (the cue at the fade's
//! end), holds until the app is ready, crosses to the written greeting, and all fades
//! out as the app shows. Nothing travels, grows or blurs.
//!
//! [`frame`] is the motion and [`items`] draws it; the app draws its window from
//! them, so the lab, the motion sheet and the window show the same thing. Skipping
//! (any key or click once the app is ready) is the app's decision: it simply stops
//! drawing the intro.

use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use glint_core::tokens::{EasingName, Theme, Tokens};
use serde::Serialize;

use super::{CueMark, NamedMotion, TierName, cue_impact};
use crate::motion::spring::solve;
use crate::scene::{IntroPart, Item, Rect, Scene, Surface};
use crate::sky::Sky;
use crate::welcome::{
    self, Fade, Fields, GreetingLook, GroundLook, LightLook, LineInk, LineLook, MarkLook,
    OutlineLook, Stage, smoothstep,
};

/// The cue it plays.
pub const INTRO_CUE: &str = "intro";

/// The streak's speed as it arrives, kept within these shares of its mean: a ring
/// far smaller or larger than its path must not make it crawl or leap.
const ARRIVAL: (f64, f64) = (0.2, 2.5);

/// The streak's tail sets off over this share of its flight: it grows from a point.
const GROWS: f64 = 0.4;

/// A moving head's light comes up as it goes from the first to the second share of
/// its path.
const HEAD_UP: (f64, f64) = (0.05, 0.6);

/// The streak thins to its tail over this share of it; the last stroke, once let go,
/// over this.
const TAPER: (f64, f64) = (0.6, 0.5);

/// The last stroke lets go of the letter as its head goes from the first to the
/// second share of its way.
const LET_GO: (f64, f64) = (0.55, 1.0);

/// The word fades as the last stroke's head goes this share of its way: the two keep
/// time.
const WORD_FADES: f64 = 0.6;

/// While held to the letter, the last stroke starts this far (ems) back into it, so
/// the two overlap rather than meet.
const OVERLAP: f64 = 0.02;

/// The writing's front starts this share of the greeting's width before its ink, and
/// a lean's worth of this many px more; it ends this many px past it.
const FRONT: (f64, f64, f64) = (0.04, 40.0, 40.0);

/// The pen rides this share of the wet edge behind the front.
const PEN_BEHIND: f64 = 0.5;

/// The bands of light cross from this far (px) before the mark, and the greeting, to
/// as far past.
const BAND_MARGIN: (f64, f64) = (60.0, 80.0);

/// A flash under one level of 8 bits: not drawn.
const FAINT: f64 = 1.0 / 256.0;

/// The Island's width idle in the default window, px: where the last stroke goes
/// when the app has no Island to give (the motion sheet).
const ISLAND_WIDTH: f64 = 166.0;

/// The streak at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Streak {
    /// Falling to the ring: how far through its flight, 0 to 1.
    Falling(f64),
    /// Its tail catching up with the ring: 0 to 1.
    Catching(f64),
}

/// The mark at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MarkFrame {
    /// How far round the ring is written, 0 to 1, eased.
    pub written: f64,
    /// The glint's size, a share of its own (0: not struck yet).
    pub glint: f64,
    /// The band of light crossing it, 0 to 1, eased.
    pub sheen: Option<f64>,
    /// How far it has gone, 0 to 1, eased.
    pub going: f64,
    /// Its strength (reduced motion fades it), 0 to 1.
    pub shown: f64,
    /// The ring's pen is writing.
    pub pen: bool,
}

/// The greeting at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct GreetingFrame {
    /// How far it is written, 0 to 1, eased.
    pub written: f64,
    /// Its strength, 0 to 1.
    pub keep: f64,
    /// The band of light crossing it, 0 to 1, eased.
    pub sheen: Option<f64>,
    /// The pen's light, while it writes or rests at the end.
    pub pen: Option<f64>,
}

/// The greeting's last stroke carried on to the Island, at one instant: its head and
/// tail as shares of its way past the letter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LiftFrame {
    /// Its head, 0 at the letter to 1 at the Island.
    pub head: f64,
    /// Its tail.
    pub tail: f64,
    /// How far it has let go of the letter, 0 to 1: it thins to its tail as a
    /// comet's.
    pub let_go: f64,
    /// Its light beside the word: as faint as the word.
    pub keep: f64,
    /// Its head's light growing from the pen's, 0 to 1, while it travels.
    pub light: Option<f64>,
}

/// The Island's outline at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct OutlineFrame {
    /// How far round it is drawn, 0 to 1, eased.
    pub drawn: f64,
    /// Its strength, 0 to 1.
    pub strength: f64,
    /// Its head is still drawing.
    pub head: bool,
}

/// The intro at one instant: what the window draws.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct IntroFrame {
    /// Seconds on its clock: the ground's lights drift with it.
    pub time: f64,
    /// The ground's strength, 0 to 1.
    pub ground: f64,
    /// The flat night over the app, 0 to 1 (1: none of the app shows).
    pub night: f64,
    /// The streak, while it falls or catches up.
    pub streak: Option<Streak>,
    /// The mark, until it has gone.
    pub mark: Option<MarkFrame>,
    /// The pool of light where the mark forms, 0 to 1.
    pub pool: f64,
    /// The halo rising behind the mark, 0 to 1.
    pub halo: f64,
    /// The strike's flash, 1 dying to 0.
    pub flash: f64,
    /// The greeting, once its writing starts.
    pub greeting: Option<GreetingFrame>,
    /// Its last stroke carried on to the Island.
    pub lift: Option<LiftFrame>,
    /// The Island's outline.
    pub outline: Option<OutlineFrame>,
    /// Over: the app alone.
    pub done: bool,
}

impl IntroFrame {
    /// After the intro.
    pub const DONE: IntroFrame = IntroFrame {
        time: 0.0,
        ground: 0.0,
        night: 0.0,
        streak: None,
        mark: None,
        pool: 0.0,
        halo: 0.0,
        flash: 0.0,
        greeting: None,
        lift: None,
        outline: None,
        done: true,
    };

    /// Whether it hides the app entirely: the night is whole.
    pub fn covers(&self) -> bool {
        !self.done && self.night >= 1.0
    }
}

fn secs(tokens: &Tokens, beats: f64) -> f64 {
    tokens.beats(beats).as_secs_f64()
}

/// `t` past `from`, a share of `length` (0 to 1).
fn span(t: f64, from: f64, length: f64) -> f64 {
    ((t - from) / length.max(1e-9)).clamp(0.0, 1.0)
}

/// A Hermite curve from 0 to 1 over `u`, leaving at speed `v0` and arriving at `v1`
/// (shares of its mean).
fn herm(u: f64, v0: f64, v1: f64) -> f64 {
    let t = u.clamp(0.0, 1.0);
    let (t2, t3) = (t * t, t * t * t);
    (t3 - 2.0 * t2 + t) * v0 + (-2.0 * t3 + 3.0 * t2) + (t3 - t2) * v1
}

/// When the glint is struck: the cue's key frame. Reduced, when the mark has faded in.
pub fn keyframe(tokens: &Tokens, reduced: bool) -> Duration {
    let i = &tokens.motion.intro;
    tokens.beats(if reduced {
        i.fade_beats
    } else {
        i.streak_after_beats + i.streak_beats + i.ring_beats
    })
}

/// When the cue starts, so its impact lands on [`keyframe`].
pub fn cue_start(tokens: &Tokens, reduced: bool) -> Duration {
    keyframe(tokens, reduced).saturating_sub(cue_impact(tokens, INTRO_CUE))
}

/// When the mark may go, if the app is ready by then.
pub fn settled(tokens: &Tokens, reduced: bool) -> Duration {
    if reduced {
        keyframe(tokens, true)
    } else {
        keyframe(tokens, false) + tokens.beats(tokens.motion.intro.settle_beats)
    }
}

/// How long it takes from the mark's going to the app alone.
fn open_length(tokens: &Tokens, reduced: bool) -> Duration {
    let i = &tokens.motion.intro;
    tokens.beats(if reduced {
        2.0 * i.fade_beats + i.still_beats
    } else {
        i.welcome_beats
            + (i.lift_beats + i.outline_beats + i.outline_fade_beats)
                .max(i.lift_beats + i.catch_beats)
                .max(i.ground_after_beats + i.ground_out_beats)
                .max(i.app_after_beats + i.app_beats)
    })
}

/// When the mark goes anyway if the app is still not ready: settled plus the longest
/// hold.
pub fn cap(tokens: &Tokens, reduced: bool) -> Duration {
    settled(tokens, reduced) + tokens.beats(tokens.motion.intro.hold_beats)
}

/// How long the intro lasts when the app was ready `ready` after the start.
pub fn length(tokens: &Tokens, reduced: bool, ready: Duration) -> Duration {
    settled(tokens, reduced).max(ready) + open_length(tokens, reduced)
}

/// The intro `t` after the start. `ready`: when the app became ready (`None`: not
/// yet, so the mark holds once settled).
pub fn frame(tokens: &Tokens, t: Duration, ready: Option<Duration>, reduced: bool) -> IntroFrame {
    let open_at = ready.map(|r| settled(tokens, reduced).max(r));
    if open_at.is_some_and(|o| t >= o + open_length(tokens, reduced)) {
        return IntroFrame::DONE;
    }
    let s = t.as_secs_f64();
    // Seconds since the mark began to go (below 0: not yet).
    let w = open_at.map_or(f64::NEG_INFINITY, |o| s - o.as_secs_f64());
    if reduced {
        return still(tokens, s, w);
    }
    let i = &tokens.motion.intro;
    let standard = tokens.ease(EasingName::Standard);
    let even = tokens.ease(EasingName::Even);
    let at = |beats: f64| secs(tokens, beats);
    let streak_at = at(i.streak_after_beats);
    let first = streak_at + at(i.streak_beats);
    let impact = first + at(i.ring_beats);
    let since = s - impact;
    // Seconds since the hand-over.
    let h = w - at(i.welcome_beats);
    let dissolve = at(i.dissolve_beats);
    let going = even.ease(span(w, 0.0, dissolve));
    let streak = if s < streak_at {
        None
    } else if s < first {
        Some(Streak::Falling(span(s, streak_at, at(i.streak_beats))))
    } else {
        let v = (s - first) / at(i.collapse_beats);
        (v < 1.0).then_some(Streak::Catching(v))
    };
    let mark = (s >= first && w < dissolve).then(|| {
        let sheen = span(s, impact + at(i.sheen_after_beats), at(i.sheen_beats));
        MarkFrame {
            written: tokens
                .ease(EasingName::Stroke)
                .ease(span(s, first, at(i.ring_beats))),
            glint: if since >= 0.0 {
                let spring = tokens.spring(i.glint_spring);
                1.0 + solve(spring, i.glint_from - 1.0, 0.0, since).0
            } else {
                0.0
            },
            sheen: (sheen > 0.0 && sheen < 1.0).then(|| standard.ease(sheen)),
            going,
            shown: 1.0,
            pen: s >= first && s < impact,
        }
    });
    let (pool_at, pool_for) = (at(i.pool_after_beats), at(i.pool_beats));
    IntroFrame {
        time: s,
        ground: standard.ease(span(s, 0.0, at(i.ground_beats)))
            * (1.0 - even.ease(span(h, at(i.ground_after_beats), at(i.ground_out_beats)))),
        night: 1.0 - standard.ease(span(h, at(i.app_after_beats), at(i.app_beats))),
        streak,
        mark,
        pool: smoothstep(pool_at, pool_at + pool_for, s)
            * (1.0 - smoothstep(impact - pool_at, impact - pool_at + pool_for, s)),
        halo: standard.ease(span(s, impact - at(i.halo_lead_beats), at(i.halo_beats)))
            * (1.0 - going),
        flash: Some((-since / at(i.flash_beats)).exp())
            .filter(|f| since >= 0.0 && w < 0.0 && *f >= FAINT)
            .unwrap_or(0.0),
        greeting: greeting(tokens, w, h),
        lift: lift(tokens, h),
        outline: outline(tokens, h),
        done: false,
    }
}

/// How far the last stroke's head has come from the letter to the Island, `h`
/// seconds after the hand-over, 0 to 1: it leaves at once and gathers speed.
fn lift_head(tokens: &Tokens, h: f64) -> f64 {
    let i = &tokens.motion.intro;
    herm(
        span(h, 0.0, secs(tokens, i.lift_beats)),
        i.lift_speeds[0],
        i.lift_speeds[1],
    )
}

/// The greeting, `w` seconds after the mark began to go and `h` after the hand-over.
fn greeting(tokens: &Tokens, w: f64, h: f64) -> Option<GreetingFrame> {
    let i = &tokens.motion.intro;
    let (after, write) = (
        secs(tokens, i.write_after_beats),
        secs(tokens, i.write_beats),
    );
    if w < after {
        return None;
    }
    let written = tokens.ease(EasingName::InOut).ease(span(w, after, write));
    let keep = if h > 0.0 {
        1.0 - smoothstep(0.0, WORD_FADES, lift_head(tokens, h))
    } else {
        1.0
    };
    let sheen = span(
        w,
        after + write - secs(tokens, i.sheen_after_beats),
        secs(tokens, i.sheen_beats),
    );
    (keep > 0.0).then(|| GreetingFrame {
        written,
        keep,
        sheen: (h <= 0.0 && sheen > 0.0 && sheen < 1.0)
            .then(|| tokens.ease(EasingName::Standard).ease(sheen)),
        pen: (h <= 0.0).then_some(if written < 1.0 { i.pen[2] } else { i.pen[3] }),
    })
}

/// The last stroke carried on, `h` seconds after the hand-over.
fn lift(tokens: &Tokens, h: f64) -> Option<LiftFrame> {
    let i = &tokens.motion.intro;
    let length = secs(tokens, i.lift_beats);
    if h <= 0.0 {
        return None;
    }
    let travelling = h < length;
    let head = lift_head(tokens, h);
    let (let_go, tail) = if travelling {
        let g = smoothstep(LET_GO.0, LET_GO.1, head);
        (g, i.comet * g)
    } else {
        let caught = span(h - length, 0.0, secs(tokens, i.catch_beats));
        (1.0, 1.0 - i.comet + i.comet * caught)
    };
    (tail < 1.0).then(|| LiftFrame {
        head,
        tail,
        let_go,
        keep: 1.0 - smoothstep(0.0, WORD_FADES, head),
        light: travelling.then(|| smoothstep(0.0, secs(tokens, i.grow_beats), h)),
    })
}

/// The Island's outline, `h` seconds after the hand-over.
fn outline(tokens: &Tokens, h: f64) -> Option<OutlineFrame> {
    let i = &tokens.motion.intro;
    let (from, draw) = (secs(tokens, i.lift_beats), secs(tokens, i.outline_beats));
    if h <= from {
        return None;
    }
    let v = span(h, from, draw);
    let strength = 1.0 - span(h, from + draw, secs(tokens, i.outline_fade_beats));
    (strength > 0.0).then(|| OutlineFrame {
        drawn: tokens.ease(EasingName::Standard).ease(v),
        strength,
        head: v < 1.0,
    })
}

/// Reduced motion, `s` seconds in and `w` seconds since the mark began to go: the
/// mark fades in, holds, crosses to the written greeting, and all fades out.
fn still(tokens: &Tokens, s: f64, w: f64) -> IntroFrame {
    let i = &tokens.motion.intro;
    let standard = tokens.ease(EasingName::Standard);
    let (fade, hold) = (secs(tokens, i.fade_beats), secs(tokens, i.still_beats));
    let shown = standard.ease(span(s, 0.0, fade));
    let cross = standard.ease(span(w, 0.0, fade));
    let out = standard.ease(span(w, fade + hold, fade));
    IntroFrame {
        // The ground's lights hold still.
        time: 0.0,
        ground: shown * (1.0 - out),
        night: 1.0 - out,
        streak: None,
        mark: (cross < 1.0).then_some(MarkFrame {
            written: 1.0,
            glint: 1.0,
            sheen: None,
            going: 0.0,
            shown: shown * (1.0 - cross),
            pen: false,
        }),
        pool: 0.0,
        halo: 0.0,
        flash: 0.0,
        greeting: (cross > 0.0 && out < 1.0).then_some(GreetingFrame {
            written: 1.0,
            keep: cross * (1.0 - out),
            sheen: None,
            pen: None,
        }),
        lift: None,
        outline: None,
        done: false,
    }
}

/// Where the intro is drawn: the window's size (logical px), physical px per logical
/// px, and the Island, where the greeting's last stroke goes (`None`: where it sits
/// idle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The window, logical px.
    pub size: (f64, f64),
    /// Physical px per logical px.
    pub scale: f64,
    /// The Island.
    pub island: Option<Rect>,
}

/// The Island idle, in a window `size`: the stand-in where the app gives none.
fn idle_island(tokens: &Tokens, size: (f64, f64)) -> Rect {
    let k = welcome::scale(&tokens.motion.intro, size);
    let (w, h) = (ISLAND_WIDTH * k, tokens.island.height * k);
    Rect::new(size.0 / 2.0 - w / 2.0, tokens.island.top * k, w, h)
}

/// The light colors: the pen's and a head's, the pool's, the accent, white.
struct Lights {
    pen: [f64; 3],
    pool: [f64; 3],
    accent: [f64; 3],
    white: [f64; 3],
}

impl Lights {
    fn new(tokens: &Tokens) -> Self {
        let i = &tokens.motion.intro;
        let warm = welcome::srgb(tokens.island_theme(Theme::Dark).warm);
        let white = [1.0; 3];
        Self {
            pen: welcome::mix(warm, white, i.light),
            pool: welcome::mix(warm, white, i.pool[0]),
            accent: welcome::srgb(tokens.accent(Theme::Dark)),
            white,
        }
    }
}

/// The intro's items for `f` in `place`, drawn over the app: the ground, its lights,
/// the mark, the greeting, the lines and their heads' light.
pub fn items(tokens: &Tokens, f: &IntroFrame, place: &Place) -> Vec<Item> {
    if f.done {
        return Vec::new();
    }
    let island = place
        .island
        .unwrap_or_else(|| idle_island(tokens, place.size));
    let stage = Stage::new(&tokens.motion.intro, place.size, island);
    let mut parts = Parts {
        tokens,
        // Built on the first frame, before the streak sets off, so nothing waits on them.
        fields: welcome::fields(&stage, place.scale),
        stage,
        lights: Lights::new(tokens),
        down: (0.0, place.size.1),
        items: Vec::new(),
        heads: Vec::new(),
    };
    parts.ground(f, place.size);
    parts.mark(f);
    parts.greeting(f);
    parts.streak(f);
    parts.outline(f);
    parts.lift(f);
    parts.writing(f);
    parts.finish()
}

/// A moving head's light, drawn last, over everything: its id, where it is, its
/// strength and its reach.
type Head = (&'static str, (f64, f64), f64, f64);

/// One frame's items as they are laid out, in the order they are drawn.
struct Parts<'a> {
    tokens: &'a Tokens,
    stage: Stage,
    fields: Arc<Fields>,
    lights: Lights,
    /// The window's top and height: the ink runs down it.
    down: (f64, f64),
    items: Vec<Item>,
    heads: Vec<Head>,
}

impl Parts<'_> {
    fn ground(&mut self, f: &IntroFrame, size: (f64, f64)) {
        if f.ground > 0.0 || f.night > 0.0 {
            push(
                &mut self.items,
                "intro ground",
                IntroPart::Ground(GroundLook {
                    window: Rect::new(0.0, 0.0, size.0, size.1),
                    time: f.time,
                    strength: f.ground,
                    night: f.night,
                }),
                1.0,
            );
        }
    }

    /// The pool and halo under the mark, the mark and its pen, and the strike's flash.
    fn mark(&mut self, f: &IntroFrame) {
        let i = &self.tokens.motion.intro;
        let mark = self.stage.mark;
        let (k, side, mid) = (self.stage.k, mark.side, mark.middle);
        let lights = &self.lights;
        let items = &mut self.items;
        light(
            items,
            "intro pool",
            (mid, side * i.pool[1]),
            lights.pool,
            i.pool[2] * f.pool,
        );
        light(
            items,
            "intro halo",
            (mid, side * (i.halo[0] + i.halo[1] * f.halo)),
            lights.accent,
            i.halo[2] * f.halo,
        );
        if let Some(m) = f.mark {
            let sheen = m.sheen.map(|u| {
                let (left, width) = welcome::mark_span(&mark);
                let x = welcome::band_x(left, width, BAND_MARGIN.0 * k, u);
                welcome::mark_band(&mark, x, i.sheen[0], k)
            });
            push(
                items,
                "intro mark",
                IntroPart::Mark(MarkLook {
                    mark,
                    written: m.written,
                    size: m.glint,
                    grow: 1.0 + i.dissolve[0] * m.going,
                    blur: i.dissolve[1] * side * m.going,
                    keep: 1.0 - m.going,
                    sheen,
                    down: self.down,
                }),
                m.shown,
            );
            if m.pen {
                let at = mark.on_ring(mark.start + mark.sweep * m.written);
                light(items, "intro pen", (at, i.pen[0] * k), lights.pen, i.pen[1]);
            }
        }
        light(
            items,
            "intro flash",
            (mark.glint, side * i.flash[0]),
            lights.accent,
            i.flash[1] * f.flash,
        );
        light(
            items,
            "intro flash core",
            (mark.glint, side * i.flash[2]),
            lights.white,
            i.flash[3] * f.flash,
        );
    }

    /// Where the greeting's writing has reached when it is `written` (0 to 1) across:
    /// from before the first letter's lean to past the last.
    fn front(&self, written: f64) -> f64 {
        let i = &self.tokens.motion.intro;
        let k = self.stage.k;
        let (left, width) = self.stage.ink_across();
        let lo = left - FRONT.0 * width - FRONT.1 * k * i.slant;
        lo + (left + width + FRONT.2 * k - lo) * written
    }

    fn greeting(&mut self, f: &IntroFrame) {
        let Some(g) = f.greeting else {
            return;
        };
        let i = &self.tokens.motion.intro;
        let stage = &self.stage;
        let (left, width) = stage.ink_across();
        let sheen = g.sheen.map(|u| {
            let x = welcome::band_x(left, width, BAND_MARGIN.1 * stage.k, u);
            welcome::greeting_band(stage, x, i.sheen[1])
        });
        let look = GreetingLook {
            front: self.front(g.written),
            feather: i.feather * stage.em,
            slant: i.slant,
            base: stage.base(),
            keep: g.keep,
            ink: (left, width),
            sheen,
        };
        push(
            &mut self.items,
            "intro greeting",
            IntroPart::Greeting {
                rect: self.fields.greeting_rect,
                field: self.fields.greeting.clone(),
                look,
            },
            1.0,
        );
    }

    fn streak(&mut self, f: &IntroFrame) {
        let Some(st) = f.streak else {
            return;
        };
        let (tokens, i) = (self.tokens, &self.tokens.motion.intro);
        let mark = self.stage.mark;
        let total = self.stage.streak.length();
        let (tail, head) = match st {
            Streak::Falling(u) => {
                // It arrives at the pen's pace: the ring's length over its writing.
                let pen = mark.sweep * TAU * mark.radius / secs(tokens, i.ring_beats);
                let flight = secs(tokens, i.streak_beats);
                let end = (pen * flight / total.max(1.0)).clamp(ARRIVAL.0, ARRIVAL.1);
                let head = herm(u, i.streak_speed, end);
                ((head - i.comet * smoothstep(0.0, GROWS, u)).max(0.0), head)
            }
            Streak::Catching(v) => (1.0 - i.comet + i.comet * smoothstep(0.0, 1.0, v), 1.0),
        };
        push(
            &mut self.items,
            "intro streak",
            IntroPart::Line {
                rect: self.fields.streak_rect,
                field: self.fields.streak.clone(),
                look: LineLook {
                    total,
                    reach: self.fields.reach.1,
                    span: (tail * total, head * total),
                    width: mark.width,
                    taper: (1.0, TAPER.0),
                    fade: Fade::NONE,
                    under: 0.0,
                    ink: LineInk::Down(self.down),
                },
            },
            1.0,
        );
        if head < 1.0 {
            self.heads.push((
                "intro streak head",
                self.stage.streak.at(head * total).0,
                smoothstep(HEAD_UP.0, HEAD_UP.1, head) * i.head[1],
                i.head[0] * self.stage.k,
            ));
        }
    }

    fn outline(&mut self, f: &IntroFrame) {
        let Some(o) = f.outline else {
            return;
        };
        let i = &self.tokens.motion.intro;
        let island = self.stage.island;
        // As wide, for the Island's size, as in the default window.
        let width = i.outline * island.h / self.tokens.island.height.max(1.0);
        push(
            &mut self.items,
            "intro outline",
            IntroPart::Outline(OutlineLook {
                island,
                drawn: o.drawn,
                width,
                strength: o.strength,
                down: self.down,
            }),
            1.0,
        );
        if o.head {
            self.heads.push((
                "intro outline head",
                welcome::outline_point(&island, o.drawn),
                i.head[1],
                i.head[0] * self.stage.k,
            ));
        }
    }

    /// The greeting's last stroke, carried on to the Island.
    fn lift(&mut self, f: &IntroFrame) {
        let Some(l) = f.lift else {
            return;
        };
        let i = &self.tokens.motion.intro;
        let stage = &self.stage;
        let total = stage.lift.length();
        let tip = stage.tip;
        let on = |v: f64| tip + (total - tip) * v;
        let (beside, clear) = stage.beside();
        let look = LineLook {
            total,
            reach: self.fields.reach.0,
            span: (
                on(l.tail) - OVERLAP * stage.em * (1.0 - l.let_go),
                on(l.head),
            ),
            width: stage.stroke_width(),
            taper: (l.let_go, TAPER.1),
            fade: Fade {
                keep: l.keep,
                from: tip + beside,
                to: tip + clear,
            },
            under: f.greeting.map_or(0.0, |g| g.keep),
            ink: LineInk::Thread {
                across: stage.end_across(),
                rise: (stage.rest().1, stage.island_left().1),
                down: self.down,
            },
        };
        if let Some(grow) = l.light {
            // The pen's resting light, carried on and growing to a head's.
            self.heads.push((
                "intro lift head",
                stage.lift.at(on(l.head)).0,
                i.pen[3] + (i.head[1] - i.pen[3]) * grow,
                (i.pen[0] + (i.head[0] - i.pen[0]) * grow) * stage.k,
            ));
        }
        push(
            &mut self.items,
            "intro lift",
            IntroPart::Line {
                rect: self.fields.greeting_rect,
                field: self.fields.greeting.clone(),
                look,
            },
            1.0,
        );
    }

    /// The light on the pen writing the greeting, and where it rests.
    fn writing(&mut self, f: &IntroFrame) {
        let Some((g, strength)) = f.greeting.and_then(|g| g.pen.map(|p| (g, p))) else {
            return;
        };
        let i = &self.tokens.motion.intro;
        let at = self
            .stage
            .pen(self.front(g.written) - i.feather * self.stage.em * PEN_BEHIND);
        light(
            &mut self.items,
            "intro writing",
            (at, i.pen[0] * self.stage.k),
            self.lights.pen,
            strength,
        );
    }

    fn finish(mut self) -> Vec<Item> {
        for (id, at, strength, radius) in self.heads {
            light(&mut self.items, id, (at, radius), self.lights.pen, strength);
        }
        self.items
    }
}

/// Adds the intro's `part` as `id` at `opacity`, if it shows at all.
fn push(items: &mut Vec<Item>, id: &'static str, part: IntroPart, opacity: f64) {
    if opacity > 0.0 {
        items.push(Item::Intro {
            id,
            part,
            opacity: opacity.min(1.0),
        });
    }
}

/// Adds a soft light of `color` at `strength`, centred on `at` and reaching `radius`.
fn light(
    items: &mut Vec<Item>,
    id: &'static str,
    (at, radius): ((f64, f64), f64),
    color: [f64; 3],
    strength: f64,
) {
    if strength > 0.0 {
        push(
            items,
            id,
            IntroPart::Light(LightLook {
                at,
                radius,
                color,
                strength,
            }),
            1.0,
        );
    }
}

/// The intro, filmed at half the default window: the night, the mark, the greeting,
/// and a stand-in for the app under it with an Island for the last stroke to draw.
/// The app is filmed ready from the start, so the sheet shows the whole sequence.
pub struct Intro {
    reduced: bool,
}

const STAGE: (f64, f64) = (672.0, 420.0);
const APP: Rect = Rect::new(28.0, 56.0, 616.0, 340.0);

impl Intro {
    /// The full intro.
    pub fn new() -> Self {
        Self { reduced: false }
    }

    /// Reduced motion.
    pub fn reduced() -> Self {
        Self { reduced: true }
    }
}

impl Default for Intro {
    fn default() -> Self {
        Self::new()
    }
}

impl NamedMotion for Intro {
    fn name(&self) -> &'static str {
        if self.reduced {
            "intro-reduced"
        } else {
            "intro"
        }
    }

    fn tier(&self) -> TierName {
        TierName::Rare
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        length(tokens, self.reduced, Duration::ZERO)
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        vec![CueMark {
            cue: INTRO_CUE,
            start: cue_start(tokens, self.reduced),
            keyframe: keyframe(tokens, self.reduced),
        }]
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let f = frame(tokens, t, Some(Duration::ZERO), self.reduced);
        let island = idle_island(tokens, STAGE);
        let glass = |id, rect: Rect| Item::Glass {
            id,
            rect,
            radius: tokens.shape.radius_lens.min(rect.h / 2.0),
            surface: Surface::Card,
            opacity: 1.0,
            scale: 1.0,
            brightness: 1.0,
            glint: None,
        };
        let mut items = vec![glass("app", APP), glass("island", island)];
        let place = Place {
            size: STAGE,
            scale: 1.0,
            island: Some(island),
        };
        items.extend(self::items(tokens, &f, &place));
        Scene {
            pointer: None,
            width: STAGE.0,
            height: STAGE.1,
            backdrop: Vec::new(),
            fades: Vec::new(),
            items,
            sky: Sky {
                time: 0.0,
                colors: None,
            },
        }
    }

    fn reduced(&self) -> bool {
        self.reduced
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    fn place() -> Place {
        Place {
            size: (1344.0, 840.0),
            scale: 1.0,
            island: Some(Rect::new(589.0, 8.0, 166.0, 39.0)),
        }
    }

    fn find<'a>(items: &'a [Item], id: &str) -> Option<&'a IntroPart> {
        items.iter().find_map(|i| {
            let Item::Intro { id: n, part, .. } = i else {
                return None;
            };
            (*n == id).then_some(part)
        })
    }

    fn near(d: Duration, s: f64) -> bool {
        (d.as_secs_f64() - s).abs() < 0.02
    }

    /// The timing approved in the preview: struck at 1.25 s,
    /// the greeting from 1.875 s, the hand-over at 3.5 s, the app alone by 5 s.
    #[test]
    fn it_writes_strikes_and_hands_over_on_the_approved_timing() {
        let tokens = Tokens::builtin();
        let kick = keyframe(&tokens, false);
        assert!(near(kick, 1.25), "{kick:?}");
        assert!(near(settled(&tokens, false), 1.875));
        let total = length(&tokens, false, Duration::ZERO);
        assert!(near(total, 5.0), "{total:?}");
        let start = frame(&tokens, ms(0), Some(ms(0)), false);
        assert!(start.streak.is_none() && start.ground == 0.0 && start.covers());
        // The streak falls, then the ring is written, then the glint is struck.
        let falling = frame(&tokens, ms(500), Some(ms(0)), false);
        assert!(matches!(falling.streak, Some(Streak::Falling(u)) if (0.4..0.6).contains(&u)));
        let writing = frame(&tokens, ms(1000), Some(ms(0)), false);
        let m = writing.mark.expect("the mark");
        assert!(m.pen && m.written > 0.0 && m.written < 1.0 && m.glint == 0.0);
        let struck = frame(&tokens, kick, Some(ms(0)), false);
        let m = struck.mark.expect("struck");
        let i = &tokens.motion.intro;
        assert!((m.glint - i.glint_from).abs() < 1e-9 && struck.flash == 1.0 && !m.pen);
        // Its spring overshoots, then settles at its size.
        let sizes: Vec<f64> = (0..600)
            .map(|d| {
                frame(&tokens, kick + ms(d), None, false)
                    .mark
                    .unwrap()
                    .glint
            })
            .collect();
        assert!(sizes.iter().any(|s| *s > 1.0) && (sizes[599] - 1.0).abs() < 0.02);
        // The greeting is written, then hands over, and the app comes up.
        let welcome = frame(&tokens, ms(2600), Some(ms(0)), false);
        assert!(
            welcome
                .greeting
                .is_some_and(|g| g.written > 0.0 && g.pen.is_some())
        );
        assert!(welcome.mark.is_none() && welcome.covers());
        let handing = frame(&tokens, ms(4000), Some(ms(0)), false);
        assert!(handing.lift.is_some() && handing.night < 1.0 && !handing.covers());
        assert!(frame(&tokens, total, Some(ms(0)), false).done);
    }

    #[test]
    fn it_holds_until_the_app_is_ready_then_goes_on() {
        let tokens = Tokens::builtin();
        let late = ms(5000);
        let waiting = frame(&tokens, ms(4000), None, false);
        assert!(
            waiting
                .mark
                .is_some_and(|m| m.going == 0.0 && m.glint > 0.99)
        );
        assert!(waiting.greeting.is_none() && waiting.covers());
        let same = frame(&tokens, ms(4000), Some(late), false);
        assert_eq!(waiting, same, "ready later: still held");
        let going = frame(&tokens, late + ms(300), Some(late), false);
        assert!(going.mark.is_some_and(|m| m.going > 0.0) && going.greeting.is_some());
        assert!(frame(&tokens, length(&tokens, false, late), Some(late), false).done);
    }

    #[test]
    fn reduced_motion_fades_without_travel() {
        let tokens = Tokens::builtin();
        let total = length(&tokens, true, Duration::ZERO);
        assert!(near(total, 1.25), "{total:?}");
        for step in 0..=40 {
            let t = total.mul_f64(f64::from(step) / 40.0);
            let f = frame(&tokens, t, Some(ms(0)), true);
            if f.done {
                continue;
            }
            assert!(f.streak.is_none() && f.lift.is_none() && f.outline.is_none());
            assert!(f.time == 0.0 && f.pool == 0.0 && f.halo == 0.0 && f.flash == 0.0);
            if let Some(m) = f.mark {
                assert!(m.written == 1.0 && m.glint == 1.0 && m.going == 0.0 && !m.pen);
            }
            if let Some(g) = f.greeting {
                assert!(g.written == 1.0 && g.pen.is_none() && g.sheen.is_none());
            }
        }
        assert!(total < length(&tokens, false, Duration::ZERO));
    }

    #[test]
    fn the_streak_hands_over_to_the_ring_s_pen_where_it_starts() {
        let tokens = Tokens::builtin();
        let p = place();
        let i = &tokens.motion.intro;
        let first = tokens.beats(i.streak_after_beats + i.streak_beats);
        let f = frame(&tokens, first - ms(1), Some(ms(0)), false);
        let falling = items(&tokens, &f, &p);
        let Some(IntroPart::Light(head)) = find(&falling, "intro streak head") else {
            panic!("the streak's head");
        };
        let stage = Stage::new(i, p.size, p.island.unwrap());
        let start = stage.mark.on_ring(stage.mark.start);
        let d = (head.at.0 - start.0).hypot(head.at.1 - start.1);
        assert!(d < 3.0, "the head arrives where the ring starts: {d}");
        let f = frame(&tokens, first + ms(1), Some(ms(0)), false);
        let ring = items(&tokens, &f, &p);
        let Some(IntroPart::Light(pen)) = find(&ring, "intro pen") else {
            panic!("the ring's pen");
        };
        assert!((pen.at.0 - start.0).hypot(pen.at.1 - start.1) < 1.0);
    }

    #[test]
    fn the_last_stroke_leaves_the_pen_and_draws_the_island() {
        let tokens = Tokens::builtin();
        let p = place();
        let i = &tokens.motion.intro;
        let hand = settled(&tokens, false) + tokens.beats(i.welcome_beats);
        let resting = items(
            &tokens,
            &frame(&tokens, hand - ms(1), Some(ms(0)), false),
            &p,
        );
        let Some(IntroPart::Light(pen)) = find(&resting, "intro writing") else {
            panic!("the pen at rest");
        };
        assert!((pen.strength - i.pen[3]).abs() < 1e-9);
        let leaving = items(
            &tokens,
            &frame(&tokens, hand + ms(1), Some(ms(0)), false),
            &p,
        );
        let Some(IntroPart::Light(head)) = find(&leaving, "intro lift head") else {
            panic!("the last stroke's head");
        };
        let d = (head.at.0 - pen.at.0).hypot(head.at.1 - pen.at.1);
        assert!(d < 3.0, "it leaves where the pen rests: {d}");
        assert!(
            (head.strength - i.pen[3]).abs() < 0.02,
            "with the pen's light"
        );
        // Then it draws the Island round, and gives way to the Island's own.
        let drawing = frame(
            &tokens,
            hand + tokens.beats(i.lift_beats + i.outline_beats / 2.0),
            Some(ms(0)),
            false,
        );
        let o = drawing.outline.expect("drawing");
        assert!(o.drawn > 0.0 && o.drawn < 1.0 && o.strength == 1.0);
        let all = hand + tokens.beats(i.lift_beats + i.outline_beats + i.outline_fade_beats);
        assert!(
            frame(&tokens, all - ms(20), Some(ms(0)), false)
                .outline
                .is_some()
        );
        assert!(frame(&tokens, all, Some(ms(0)), false).outline.is_none());
    }
}
