//! Catch the moment, the card.
//!
//! Drawn for a top corner; in a bottom corner the card opens from its foot instead.
//! 1. Press: a card of the quiet material opens at once, a drawer from its top edge,
//!    its edge the accent: something is being caught. Seen within 100 ms.
//! 2. Catch: in its middle, a thin ring. A glint runs once round it, anticlockwise
//!    from twelve, and the saved stretch lights behind it: a short save lights less.
//! 3. Result, when the file is written and never before the glint has gone round: the
//!    picture comes in out of a little blur with a scrim under its foot for the
//!    caption, the ring and the accent edge give way to it, and one glint runs along
//!    the top edge. A failure: the ring breaks at its sides and turns the gold, and
//!    so does the edge.
//! 4. Exit: the drawer closes.
//!
//! A save pressed while a card shows carries on from it: the drawer opens
//! on from where it stands, and the picture it held fades as the new ring comes.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::{EasingName, Tokens};

use super::{CueMark, NamedMotion, TierName, at, cue_impact, uniform};
use crate::motion::{Changes, Glint, GlintKind};
use crate::scene::{Clip, Item, Light, Picture, Rect, Scene, Tone};

/// How the save ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatchResult {
    /// The full requested length was saved.
    Saved,
    /// The save failed.
    Failed,
    /// The buffer held less than requested.
    Short,
}

/// The catch-the-moment sequence, as a card.
pub struct Catch {
    result: CatchResult,
    reduced: bool,
}

/// What a live catch knows (the overlay's): the lengths, and the result once the
/// file is written. The named motion uses a demo plan from the tokens.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Seconds asked for.
    pub requested_s: f64,
    /// Seconds the clip holds; less than asked for makes a short save.
    pub saved_s: f64,
    /// How the save ended and when, from the press; None while it is written.
    pub result: Option<(CatchResult, Duration)>,
    /// When the save was answered, from the press, by an answer that is not to show:
    /// the drawer closes.
    pub unshown: Option<Duration>,
    /// How long the result stays before the exit.
    pub hold: Duration,
    /// The clip's thumbnail, once written.
    pub thumbnail: Option<Picture>,
    /// The card opens from its foot (a bottom corner), not its top edge.
    pub from_foot: bool,
    /// The card this one carries on from, if one showed at its press.
    pub carry: Option<Carry>,
}

/// A card as it stood when a new save was pressed over it.
#[derive(Clone, Debug, PartialEq)]
pub struct Carry {
    /// How open its drawer was (with reduced motion, how strong it was).
    pub open: f64,
    /// Its picture and that picture's strength.
    pub picture: Option<(Picture, f64)>,
}

/// The sheets' stage, px: room for the card, which sits at its top left.
const SHEET_STAGE: (f64, f64) = (240.0, 140.0);
/// Demo save: requested and actually available seconds.
const REQUESTED_SECONDS: f64 = 30.0;
const SHORT_SECONDS: f64 = 12.0;

impl Catch {
    /// A catch ending in `result`; `reduced` swaps travel for fades.
    pub fn new(result: CatchResult, reduced: bool) -> Self {
        Self { result, reduced }
    }

    /// The demo plan for sheets and the lab: a 30 s save (12 s when short), written
    /// at `result_beats`.
    pub fn demo(&self, tokens: &Tokens) -> Plan {
        let saved_s = match self.result {
            CatchResult::Short => SHORT_SECONDS,
            CatchResult::Saved | CatchResult::Failed => REQUESTED_SECONDS,
        };
        Plan {
            requested_s: REQUESTED_SECONDS,
            saved_s,
            result: Some((self.result, Self::result_at(tokens))),
            unshown: None,
            hold: tokens.beats(tokens.motion.catch.hold_beats),
            thumbnail: None,
            from_foot: false,
            carry: None,
        }
    }

    /// The card's size, px.
    pub fn stage(tokens: &Tokens) -> (f64, f64) {
        let c = &tokens.motion.catch;
        (c.card_width, c.card_height)
    }

    /// How much of the ring the save lights: all of it, or a short save's share.
    fn lit_share(plan: &Plan) -> f64 {
        (plan.saved_s / plan.requested_s.max(1e-6)).clamp(0.0, 1.0)
    }

    /// When the glint has gone round: a file written sooner waits for it, so the
    /// picture never arrives before the catch is seen (the save cue still sounds when
    /// the file is written).
    fn caught_at(tokens: &Tokens) -> Duration {
        tokens.beats(tokens.motion.catch.catch_beats)
    }

    fn result_at(tokens: &Tokens) -> Duration {
        tokens.beats(tokens.motion.catch.result_beats)
    }

    fn exit_at(tokens: &Tokens) -> Duration {
        Self::result_at(tokens).max(Self::caught_at(tokens))
            + tokens.beats(tokens.motion.catch.hold_beats)
    }
}

impl NamedMotion for Catch {
    fn name(&self) -> &'static str {
        match (self.result, self.reduced) {
            (CatchResult::Saved, false) => "catch-the-moment",
            (CatchResult::Failed, false) => "catch-the-moment-failed",
            (CatchResult::Short, false) => "catch-the-moment-short",
            (CatchResult::Saved, true) => "catch-the-moment-reduced",
            (CatchResult::Failed, true) => "catch-the-moment-failed-reduced",
            (CatchResult::Short, true) => "catch-the-moment-short-reduced",
        }
    }

    fn tier(&self) -> TierName {
        TierName::Rare
    }

    fn stage(&self) -> (f64, f64) {
        SHEET_STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        Self::exit_at(tokens) + tokens.beats(tokens.motion.catch.exit_beats) + tokens.beats(0.125)
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        let result = Self::result_at(tokens);
        let result_cue = match self.result {
            CatchResult::Failed => "failed",
            CatchResult::Saved | CatchResult::Short => "saved",
        };
        // Each cue starts early by its own attack, so its peak lands on the key frame.
        let lead = |cue: &str, keyframe: Duration| keyframe.saturating_sub(cue_impact(tokens, cue));
        vec![
            CueMark {
                cue: "press",
                start: Duration::ZERO,
                keyframe: Duration::ZERO,
            },
            CueMark {
                cue: result_cue,
                start: lead(result_cue, result),
                keyframe: result,
            },
        ]
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        self.frame(tokens, t, &self.demo(tokens))
    }

    fn reduced(&self) -> bool {
        self.reduced
    }

    /// Dense through the catch and the result, then the exit. The hold in between
    /// is idle and left out.
    fn sheet_times(&self, tokens: &Tokens) -> Vec<Duration> {
        let active_end = Self::result_at(tokens) + tokens.beats(1.25);
        let exit = Self::exit_at(tokens);
        let mut times = uniform(Duration::ZERO, active_end, 22);
        times.extend(uniform(exit, self.length(tokens), 8));
        times
    }
}

/// 0 to 1 as `t` runs over `length`.
fn ramp(t: Duration, length: Duration) -> f64 {
    if length.is_zero() {
        return 1.0;
    }
    (t.as_secs_f64() / length.as_secs_f64()).clamp(0.0, 1.0)
}

/// 0 below `from`, 1 above `to`, smooth between.
fn between(x: f64, from: f64, to: f64) -> f64 {
    let u = ((x - from) / (to - from)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

impl Catch {
    /// When everything has left, for plan; None while the file is written.
    pub fn ends_at(&self, tokens: &Tokens, plan: &Plan) -> Option<Duration> {
        Some(
            Self::closes_at(tokens, plan)?
                + tokens.beats(tokens.motion.catch.exit_beats)
                + tokens.beats(0.125),
        )
    }

    /// When the drawer begins to close, from the press; None while the file is written.
    fn closes_at(tokens: &Tokens, plan: &Plan) -> Option<Duration> {
        let caught = Self::caught_at(tokens);
        plan.result
            .map(|(_, written)| written.max(caught) + plan.hold)
            .or(plan.unshown.map(|answered| answered.max(caught)))
    }

    /// When the card of a save pressed at `press` changes, for `plan`: it opens and its
    /// glint goes round, its result comes, it closes. Between them it stands still.
    pub fn changes(&self, tokens: &Tokens, press: Timestamp, plan: &Plan, out: &mut Changes) {
        let c = &tokens.motion.catch;
        let fade = tokens.beats(tokens.motion.reduced.fade_beats);
        let caught = Self::caught_at(tokens);
        let opens = tokens.beats(c.open_beats);
        out.over(
            press,
            if self.reduced {
                // The picture it carries on from takes as long to go as a drawer to open.
                fade.max(plan.carry.as_ref().map_or(fade, |_| opens))
            } else {
                caught.max(opens).max(tokens.beats(c.ack_beats))
            },
        );
        if let Some((result, written)) = plan.result {
            let at = press + written.max(caught);
            let comes = if result == CatchResult::Failed {
                // Its mark is there at once; then the card dims.
                out.over(at, Duration::ZERO);
                tokens.beats(c.fail_beats)
            } else {
                let pass = Glint::duration(tokens, GlintKind::Full, self.reduced);
                let picture = tokens.beats(c.blur_up_beats);
                pass.max(if self.reduced { fade } else { picture })
            };
            out.over(at, comes);
        }
        if let Some(closes) = Self::closes_at(tokens, plan) {
            out.over(press + closes, tokens.beats(c.exit_beats));
        }
    }

    /// The card at `t` after the press, for `plan`, as a new card carries it on.
    pub fn carry(&self, tokens: &Tokens, t: Duration, plan: &Plan) -> Carry {
        let (drawer, alpha, picture) = self.state(tokens, t, plan);
        Carry {
            open: if self.reduced { alpha } else { drawer },
            picture: plan.thumbnail.clone().map(|p| (p, picture * alpha)),
        }
    }

    /// How open the drawer is, how strong the card, and how far its picture has
    /// come, `t` after the press.
    fn state(&self, tokens: &Tokens, t: Duration, plan: &Plan) -> (f64, f64, f64) {
        let c = &tokens.motion.catch;
        let standard = tokens.ease(EasingName::Standard);
        let shown = plan
            .result
            .map(|(r, written)| (r, written.max(Self::caught_at(tokens))));
        let since_shown = shown.and_then(|(_, at)| t.checked_sub(at));
        let since_exit = Self::closes_at(tokens, plan).and_then(|at| t.checked_sub(at));
        // Carried on from a card that showed: it opens on from where that stood.
        let from = plan.carry.as_ref().map_or(0.0, |c| c.open);
        let seen = standard
            .ease(ramp(
                t,
                tokens.beats(if self.reduced {
                    tokens.motion.reduced.fade_beats
                } else {
                    c.ack_beats
                }),
            ))
            .max(if from > 0.0 { 1.0 } else { 0.0 });
        let closing = since_exit.map_or(0.0, |e| {
            tokens
                .ease(EasingName::Exit)
                .ease(ramp(e, tokens.beats(c.exit_beats)))
        });
        let (drawer, alpha) = if self.reduced {
            (1.0, seen.min(1.0).max(from) * (1.0 - closing))
        } else {
            let opening = standard.ease(ramp(t, tokens.beats(c.open_beats)));
            let open = (from + (1.0 - from) * opening) * (1.0 - closing);
            (open, seen * (open * 1.5).min(1.0))
        };
        let failed = shown.is_some_and(|(r, _)| r == CatchResult::Failed);
        let picture = match since_shown {
            Some(s) if !failed => standard.ease(ramp(
                s,
                if self.reduced {
                    tokens.beats(tokens.motion.reduced.fade_beats)
                } else {
                    tokens.beats(c.blur_up_beats)
                },
            )),
            _ => 0.0,
        };
        (drawer, alpha, picture)
    }

    /// The sequence at `t` after the press, for `plan`. The result plays when the
    /// plan has one; until then the card waits, its ring lit.
    #[expect(
        clippy::too_many_lines,
        reason = "the card's beats, read top to bottom as they play"
    )]
    pub fn frame(&self, tokens: &Tokens, t: Duration, plan: &Plan) -> Scene {
        let c = &tokens.motion.catch;
        let o = &tokens.overlay;
        let now = at(t);
        let standard = tokens.ease(EasingName::Standard);
        let fade = tokens.beats(tokens.motion.reduced.fade_beats);
        let (w, h) = Self::stage(tokens);
        let shown = plan
            .result
            .map(|(r, written)| (r, written.max(Self::caught_at(tokens))));
        let result = shown.map_or(self.result, |(r, _)| r);
        let since_shown = shown.and_then(|(_, at)| t.checked_sub(at));

        // ---- the drawer: seen at once, opening from its edge; it closes to go ----
        let (drawer, alpha, picture) = self.state(tokens, t, plan);
        let dh = (h * drawer).max(1.0);
        let drawer_rect = Rect::new(0.0, if plan.from_foot { h - dh } else { 0.0 }, w, dh);
        let radius = tokens.shape.radius_md.min(dh / 2.0);
        // What sits inside shows once the drawer has opened past it.
        let inside = between(drawer, 0.6, 0.95);

        // ---- the result ----
        let failed = result == CatchResult::Failed && since_shown.is_some();
        let turned = match since_shown {
            Some(s) if failed => standard.ease(ramp(s, tokens.beats(c.fail_beats))),
            _ => 0.0,
        };

        // ---- the ring: its glint runs once round, the saved stretch lit behind it ----
        let catch = tokens.beats(c.catch_beats);
        let run = if self.reduced {
            standard.ease(ramp(t, fade))
        } else {
            tokens.ease(c.ring_easing).ease(ramp(t, catch))
        };
        let lit = if self.reduced {
            Self::lit_share(plan)
        } else {
            run.min(Self::lit_share(plan))
        };
        let ring = alpha * inside * (1.0 - picture);
        let (cx, cy) = (w / 2.0, h / 2.0 - turned * c.fail_rise);
        let mark = |id, radius, width, (start_turn, sweep_turn), tone, opacity| Item::Light {
            id,
            light: Light::Mark {
                cx,
                cy,
                radius,
                width,
                start_turn,
                sweep_turn,
                tone,
            },
            opacity,
        };
        let whole = Rect::new(0.0, 0.0, w, h);
        let card = |id, body: f64, edge: f64, toned: f64, tone, glint| Item::Light {
            id,
            light: Light::Plate {
                rect: drawer_rect,
                radius,
                scale: 1.0,
                body,
                edge,
                toned,
                brightness: 1.0,
                tone,
                glint,
            },
            opacity: alpha,
        };

        // A picture filling the card, kept to the drawer as it closes.
        let image = |id, picture, opacity, blur| Item::Image {
            id,
            rect: whole,
            chamfer: 0.0,
            radius: tokens.shape.radius_md,
            picture,
            opacity,
            blur,
            clip: Some(Clip {
                rect: drawer_rect,
                radius,
            }),
            uv: crate::scene::WHOLE,
            turn: None,
            on_picture: false,
        };

        // ---- back to front: the body, the picture and its scrim, the ring, the edge ----
        let mut items = vec![card("card", 1.0, 0.0, 0.0, Tone::Accent, None)];
        // The picture of the card this one carries on from, fading as the ring comes.
        if let Some((p, strength)) = plan.carry.as_ref().and_then(|c| c.picture.clone()) {
            let gone = standard.ease(ramp(t, tokens.beats(c.open_beats)));
            items.push(image("carried", p, strength * (1.0 - gone), 0.0));
        }
        if !failed {
            let opacity = picture * alpha;
            let blur = if self.reduced {
                0.0
            } else {
                c.blur * (1.0 - picture)
            };
            match &plan.thumbnail {
                // The real thumbnail.
                Some(p) => items.push(image("thumb", p.clone(), opacity, blur)),
                // A stand-in with no picture to cut: it folds with the drawer.
                None => items.push(Item::Thumb {
                    id: "thumb",
                    rect: drawer_rect,
                    radius: tokens.shape.radius_md,
                    blur,
                    opacity,
                    scale: 1.0,
                }),
            }
            // Its words show only once the drawer is fully open.
            items.push(Item::Light {
                id: "scrim",
                light: Light::Scrim {
                    rect: whole,
                    radius: tokens.shape.radius_md,
                    reach: c.scrim_reach,
                },
                opacity: opacity * between(drawer, 0.9, 1.0),
            });
        }
        let rr = c.ring_radius;
        items.push(mark(
            "ring track",
            rr,
            c.ring_width,
            (0.0, 1.0),
            Tone::Plain,
            c.track * ring * (1.0 - turned),
        ));
        items.push(mark(
            "ring lit",
            rr,
            c.ring_width,
            (1.0 - lit, lit),
            Tone::Accent,
            c.lit * ring * (1.0 - turned),
        ));
        if !self.reduced && run < 1.0 {
            // The glint's head, anticlockwise from twelve.
            let turn = std::f64::consts::TAU * (1.0 - run);
            items.push(Item::Light {
                id: "ring head",
                light: Light::Spark {
                    cx: cx + rr * turn.sin(),
                    cy: cy - rr * turn.cos(),
                    radius: c.head,
                    tone: Tone::Accent,
                },
                opacity: ring * ((1.0 - run) * 8.0).min(1.0),
            });
        }
        if turned > 0.0 {
            // Broken at its two sides, as the HUD's ring is when something needs a look.
            let gap = o.gap / 2.0;
            for (id, start) in [("ring failed", 0.25), ("ring failed", 0.75)] {
                items.push(mark(
                    id,
                    rr,
                    c.ring_width,
                    (start + gap / 2.0, 0.5 - gap),
                    Tone::Warm,
                    o.mark * alpha * inside * turned,
                ));
            }
        }
        let glint = (!failed)
            .then_some(shown)
            .flatten()
            .and_then(|(_, at_shown)| {
                let mut glint = Glint::default();
                glint.trigger(at(at_shown), GlintKind::Full, self.reduced);
                glint.sample(tokens, now)
            });
        // Its edge: the accent while it catches, giving way to the picture; the gold
        // over it when the save fails.
        items.push(card(
            "card light",
            0.0,
            1.0,
            if failed { 1.0 - turned } else { 1.0 - picture },
            Tone::Accent,
            glint,
        ));
        if failed {
            items.push(card("card ember", 0.0, 0.0, turned, Tone::Warm, None));
        }
        Scene::new(SHEET_STAGE.0, SHEET_STAGE.1, items)
    }
}

#[cfg(test)]
mod tests {
    use super::{Catch, CatchResult, NamedMotion};
    use crate::scene::{Item, Light, Scene};
    use glint_core::tokens::Tokens;
    use std::time::Duration;

    fn find<'a>(scene: &'a Scene, id: &str) -> Option<&'a Item> {
        scene.items.iter().find(|i| i.id() == id)
    }

    fn opacity(scene: &Scene, id: &str) -> f64 {
        find(scene, id).map_or(0.0, Item::opacity)
    }

    fn drawer(scene: &Scene) -> crate::scene::Rect {
        let Some(Item::Light {
            light: Light::Plate { rect, .. },
            ..
        }) = find(scene, "card")
        else {
            unreachable!("the card is always there")
        };
        *rect
    }

    #[test]
    fn press_is_acknowledged_within_100_ms() {
        let tokens = Tokens::builtin();
        let motion = Catch::new(CatchResult::Saved, false);
        let early = motion.scene(&tokens, Duration::from_millis(40));
        assert!(opacity(&early, "card") > 0.3, "seen at 40 ms");
        assert!(drawer(&early).h > 10.0, "and opening");
        let soon = motion.scene(&tokens, Duration::from_millis(100));
        assert!(opacity(&soon, "card") > 0.9, "fully there by 100 ms");
    }

    #[test]
    fn the_drawer_opens_from_its_top_edge_or_from_its_foot() {
        let tokens = Tokens::builtin();
        let motion = Catch::new(CatchResult::Saved, false);
        let (_, h) = Catch::stage(&tokens);
        let mut plan = motion.demo(&tokens);
        let mid = Duration::from_millis(90);
        let top = drawer(&motion.frame(&tokens, mid, &plan));
        assert!(top.y.abs() < 1e-9 && top.h < h);
        plan.from_foot = true;
        let foot = drawer(&motion.frame(&tokens, mid, &plan));
        assert!((foot.y + foot.h - h).abs() < 1e-9 && foot.h < h);
    }

    #[test]
    fn a_short_save_lights_less_of_the_ring_and_a_failure_breaks_it_gold() {
        let tokens = Tokens::builtin();
        let caught = tokens.beats(tokens.motion.catch.catch_beats);
        let sweep = |result| {
            let scene = Catch::new(result, false).scene(&tokens, caught);
            match find(&scene, "ring lit") {
                Some(Item::Light {
                    light: Light::Mark { sweep_turn, .. },
                    ..
                }) => *sweep_turn,
                _ => 0.0,
            }
        };
        assert!((sweep(CatchResult::Saved) - 1.0).abs() < 1e-9);
        assert!((sweep(CatchResult::Short) - 0.4).abs() < 1e-9);
        let late = tokens.beats(tokens.motion.catch.result_beats + 0.5);
        let failed = Catch::new(CatchResult::Failed, false).scene(&tokens, late);
        assert!(opacity(&failed, "ring failed") > 0.5);
        assert!(opacity(&failed, "card ember") > 0.5);
        assert!(find(&failed, "thumb").is_none(), "no picture for a failure");
    }

    #[test]
    fn the_picture_never_comes_before_the_glint_has_gone_round() {
        let tokens = Tokens::builtin();
        let motion = Catch::new(CatchResult::Saved, false);
        let mut plan = motion.demo(&tokens);
        plan.result = Some((CatchResult::Saved, Duration::from_millis(10)));
        let caught = Catch::caught_at(&tokens);
        let thumb = |t: Duration| opacity(&motion.frame(&tokens, t, &plan), "thumb");
        assert!(
            thumb(caught / 2) < 1e-9,
            "no picture before the catch is seen"
        );
        assert!(thumb(caught + tokens.beats(1.0)) > 0.99);
        let end = motion.ends_at(&tokens, &plan).expect("written");
        assert!(end > caught + plan.hold, "the stay counts from the catch");
    }

    #[test]
    fn everything_has_left_by_the_end() {
        let tokens = Tokens::builtin();
        for result in [CatchResult::Saved, CatchResult::Failed, CatchResult::Short] {
            for reduced in [false, true] {
                let motion = Catch::new(result, reduced);
                let scene = motion.scene(&tokens, motion.length(&tokens));
                for item in &scene.items {
                    let opacity = item.opacity();
                    assert!(opacity < 1e-6, "{}: {item:?}", motion.name());
                }
            }
        }
    }
}
