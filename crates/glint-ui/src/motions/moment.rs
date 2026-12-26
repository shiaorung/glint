//! A save's composition over a game: Convergence and
//! the clips it brings, as one card or round an orbit.
//!
//! - **Press:** the streaks set off at once; what shows makes room. Round the orbit,
//!   every clip moves back a place, its trail lit while it moves; a card stays, and
//!   the new one will unfold over it. Something on its way out grows back from where
//!   it stands.
//! - **Written:** the star unfolds into the new clip's picture (never before it has
//!   formed). Its words show on the newest only.
//! - **Failed:** the star turns gold, alone so its word reads: round the orbit the
//!   clips stay back, and a card under it fades.
//! - **Stay:** still. Nothing moves, pulses or turns while it stays.
//! - **Gone:** after the stay, the whole contracts into a faint glint.
//!
//! Every value is read from springs and tweens set when something happened, so a
//! frame can be drawn for any moment, and anything interrupted carries on from where
//! it stands, its speed kept where it moves.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::{EasingName, Tokens};

use super::catch::CatchResult;
use super::convergence::{self, Anchor, Meeting, ramp, smooth};
use super::orbit::{self, GONE};
use super::{CueMark, NamedMotion, TierName, at, cue_impact, uniform};
use crate::motion::{Changes, Rest, Spring, Tween};
use crate::scene::{Item, Light, Picture, Rect, Scene, Tone, WHOLE};

/// How a save's clips show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// One card: a new clip unfolds over the one before.
    Card,
    /// Round an orbit: the newest in front, older ones receding.
    Orbit,
}

/// A written clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    /// Its thumbnail, if read.
    pub picture: Option<Picture>,
    /// Its game and length, ms.
    pub caption: Option<(String, u64)>,
    /// Its file, which a click on its card reveals.
    pub file: Option<String>,
}

/// The colours a receding clip's picture is kept at.
const MUTED: [f64; 6] = [0.85, 0.7, 0.55, 0.4, 0.25, 0.12];

/// A receding clip keeps its full picture while its colour is above this.
const FULL_COLOUR: f64 = 0.93;

/// Where a failure's word goes, and its strength.
type Word = ((f64, f64), f64);

/// Longest a save may take to answer: then what shows goes.
pub const GIVE_UP: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
struct Placed {
    saved: Saved,
    /// Its picture at each of [`MUTED`], made the first time it is drawn there and
    /// shared with every copy of the board, so a save costs nothing and a clip
    /// only pays for the colours it reaches.
    muted: Muted,
    /// Places back round the orbit.
    slot: Spring,
    /// The place it last set off from, and when.
    from: f64,
    moved: Timestamp,
    /// When it began to unfold out of the star; `None`: it was there already.
    born: Option<Timestamp>,
    /// It unfolds over the card before it: no growth, a cross-fade.
    over: bool,
}

/// The last press, kept once answered, so any moment since can be drawn.
#[derive(Clone, Copy, Debug)]
struct Pending {
    press: Timestamp,
    /// A card showed at the press: the new one unfolds over it.
    over: bool,
    /// When the failure shows.
    failed: Option<Timestamp>,
    /// When the clip began to unfold out of the star.
    born: Option<Timestamp>,
    /// Its answer came and is not to show.
    unshown: bool,
}

impl Pending {
    fn answered(self) -> bool {
        self.failed.is_some() || self.born.is_some() || self.unshown
    }
}

/// Where the composition stands in its window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The corner it hugs.
    pub anchor: Anchor,
    /// The newest clip's card at rest; the star forms at its centre.
    pub card: Rect,
    /// Room from its centre to the window's edges past the corner: side, then top
    /// or bottom.
    pub room: (f64, f64),
}

/// The newest clip's card as drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Front {
    /// Where it is.
    pub rect: Rect,
    /// Its strength.
    pub opacity: f64,
    /// Its words' strength.
    pub words: f64,
}

/// The composition at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct MomentFrame {
    /// What to draw, back to front.
    pub items: Vec<Item>,
    /// The newest clip's card, once it shows.
    pub front: Option<Front>,
    /// Where a failure's word goes (under the star) and its strength.
    pub word: Option<Word>,
    /// How present the whole is, 0 to 1.
    pub presence: f64,
}

/// The composition.
#[derive(Clone, Debug)]
pub struct Moment {
    style: Style,
    reduced: bool,
    clips: Vec<Placed>,
    pending: Option<Pending>,
    /// Presence: it grows on a press from wherever it stands.
    grow: Tween,
    /// When the last press came.
    started: Timestamp,
    /// When it begins to go, once the press has its answer.
    until: Option<Timestamp>,
}

impl Default for Moment {
    fn default() -> Self {
        Self::new(Style::Card)
    }
}

impl Moment {
    /// Nothing shown, nothing remembered.
    pub fn new(style: Style) -> Self {
        Self {
            style,
            reduced: false,
            clips: Vec::new(),
            pending: None,
            grow: Tween::rest(0.0, glint_core::tokens::CubicBezier([0.0, 0.0, 1.0, 1.0])),
            started: Timestamp::ZERO,
            until: None,
        }
    }

    /// Remembers `saved` as the oldest clip shown so far, unseen: the orbit shows it
    /// receding at the next press.
    pub fn remember(&mut self, tokens: &Tokens, saved: Saved) {
        let place = self.clips.len() as f64;
        self.clips.push(Placed {
            saved,
            muted: Muted::default(),
            slot: Spring::new(tokens.spring(tokens.motion.orbit.spring), Rest::UNIT, place),
            from: place,
            moved: Timestamp::ZERO,
            born: None,
            over: false,
        });
    }

    /// When it begins to go: once its stay is over, or when a press has waited
    /// [`GIVE_UP`] for an answer.
    fn going_at(&self) -> Option<Timestamp> {
        self.until.or_else(|| {
            self.pending
                .filter(|p| !p.answered())
                .map(|p| p.press + GIVE_UP)
        })
    }

    /// Presence at `now`, 0 to 1.
    pub fn presence(&self, tokens: &Tokens, now: Timestamp) -> f64 {
        match self.going_at() {
            Some(until) if now > until => convergence::going(
                tokens,
                now.saturating_since(until),
                self.grow.value(until),
                self.reduced,
            ),
            _ => self.grow.value(now),
        }
    }

    fn leave(&self, tokens: &Tokens) -> Duration {
        tokens.beats(if self.reduced {
            tokens.motion.reduced.fade_beats
        } else {
            tokens.motion.convergence.dissipate_beats
        })
    }

    fn unfold_length(&self, tokens: &Tokens) -> Duration {
        tokens.beats(if self.reduced {
            tokens.motion.reduced.fade_beats
        } else {
            tokens.motion.convergence.materialize_beats
        })
    }

    /// Whether anything shows at `now`.
    pub fn shown(&self, tokens: &Tokens, now: Timestamp) -> bool {
        self.ends_at(tokens).is_some_and(|end| now < end)
    }

    /// Whether a press waits for its file.
    pub fn waiting(&self) -> bool {
        self.pending.is_some_and(|p| !p.answered())
    }

    /// When everything has gone, if anything was pressed.
    pub fn ends_at(&self, tokens: &Tokens) -> Option<Timestamp> {
        self.going_at().map(|u| u + self.leave(tokens))
    }

    /// When it changes: the streaks and the star they form, its answer, its clips moving
    /// back, its presence and its way out. While it waits or stays it stands still.
    pub fn changes(&self, tokens: &Tokens, out: &mut Changes) {
        let fade = tokens.beats(tokens.motion.reduced.fade_beats);
        if let Some(p) = &self.pending {
            out.over(
                p.press,
                self.formed_at(tokens, p.press).saturating_since(p.press),
            );
            if let Some(failed) = p.failed {
                out.over(failed, tokens.beats(tokens.motion.catch.fail_beats));
            }
        }
        out.tween(&self.grow);
        if let Some(goes) = self.going_at() {
            out.over(goes, self.leave(tokens));
        }
        for c in &self.clips {
            if let Some(born) = c.born {
                out.over(born, self.unfold_length(tokens));
            }
            if !self.reduced {
                out.spring(&c.slot);
            } else if (c.from - c.slot.target()).abs() > 1e-9 {
                out.over(c.moved, fade);
            }
        }
    }

    /// The newest clip, while it shows in front.
    pub fn front(&self) -> Option<&Saved> {
        self.clips
            .first()
            .filter(|c| c.born.is_some() || self.style == Style::Card)
            .map(|c| &c.saved)
    }

    fn spring(tokens: &Tokens) -> glint_core::tokens::SpringParams {
        tokens.spring(tokens.motion.orbit.spring)
    }

    /// Sends `c` to `to` places back from where it stands at `now`.
    fn send(c: &mut Placed, now: Timestamp, to: f64, reduced: bool) {
        c.from = c.slot.value(now);
        c.moved = now;
        if reduced {
            c.slot.snap(now, to);
        } else {
            c.slot.retarget(now, to);
        }
    }

    /// The save's press at `now`, shown as `style`: the streaks set off, and what
    /// shows makes room.
    pub fn press(&mut self, tokens: &Tokens, now: Timestamp, style: Style, reduced: bool) {
        let shown = self.shown(tokens, now);
        let presence = self.presence(tokens, now);
        self.style = style;
        self.reduced = reduced;
        match style {
            // A card under a failure has faded.
            Style::Card => {
                if !shown || self.pending.is_some_and(|p| p.failed.is_some()) {
                    self.clips.clear();
                }
            }
            // A press already waiting, or one that failed, has made room.
            Style::Orbit if shown && self.pending.is_some_and(|p| p.born.is_none()) => {}
            Style::Orbit if shown => {
                for c in &mut self.clips {
                    let to = c.slot.target() + 1.0;
                    Self::send(c, now, to, reduced);
                }
            }
            Style::Orbit => {
                // Seen again: each glides the last of the way back into its place.
                self.clips.truncate(2);
                let params = Self::spring(tokens);
                let nudge = tokens.motion.orbit.nudge;
                for (i, c) in self.clips.iter_mut().enumerate() {
                    let to = i as f64 + 1.0;
                    let from = if reduced { to } else { to - nudge };
                    c.slot = Spring::new(params, Rest::UNIT, from);
                    c.born = None;
                    c.over = false;
                    Self::send(c, now, to, reduced);
                }
            }
        }
        let over = style == Style::Card && shown && !self.clips.is_empty();
        let curve = tokens.ease(EasingName::EaseOut);
        self.grow = Tween::rest(presence, curve);
        self.grow.go(now, 1.0, self.unfold_length(tokens), curve);
        self.pending = Some(Pending {
            press: now,
            over,
            failed: None,
            born: None,
            unshown: false,
        });
        self.started = now;
        self.until = None;
    }

    /// When the star has formed for a press at `press`.
    fn formed_at(&self, tokens: &Tokens, press: Timestamp) -> Timestamp {
        press
            + if self.reduced {
                tokens.beats(tokens.motion.reduced.fade_beats)
            } else {
                convergence::formed(tokens)
            }
    }

    /// The file of the waiting press was written at `now`: the star unfolds into
    /// `saved`, which then stays `hold`. A file whose press was not seen is pressed
    /// first, by the caller.
    pub fn saved(&mut self, tokens: &Tokens, now: Timestamp, saved: Saved, hold: Duration) {
        let Some(pending) = self.pending.filter(|p| !p.answered()) else {
            return;
        };
        let born = now.max(self.formed_at(tokens, pending.press));
        self.pending = Some(Pending {
            born: Some(born),
            ..pending
        });
        self.clips.insert(
            0,
            Placed {
                saved,
                muted: Muted::default(),
                slot: Spring::new(Self::spring(tokens), Rest::UNIT, 0.0),
                from: 0.0,
                moved: born,
                born: Some(born),
                over: pending.over,
            },
        );
        self.clips.truncate(match self.style {
            Style::Card => 2,
            Style::Orbit => 4,
        });
        self.until = Some(born + self.unfold_length(tokens) + hold);
    }

    /// The waiting press failed at `now`: the star turns gold and stays `hold`, alone
    /// so its word reads. Round the orbit the clips stay back; a card under it fades.
    pub fn failed(&mut self, tokens: &Tokens, now: Timestamp, hold: Duration) {
        if !self.waiting() {
            return;
        }
        let shows = match &self.pending {
            Some(p) => now.max(self.formed_at(tokens, p.press)),
            None => return,
        };
        if let Some(p) = &mut self.pending {
            p.failed = Some(shows);
        }
        self.until = Some(shows + hold);
    }

    /// The waiting press was answered at `now`, by an answer that is not to show: it
    /// goes, once the star has formed.
    pub fn unshown(&mut self, tokens: &Tokens, now: Timestamp) {
        let Some(pending) = self.pending.filter(|p| !p.answered()) else {
            return;
        };
        self.pending = Some(Pending {
            unshown: true,
            ..pending
        });
        self.until = Some(now.max(self.formed_at(tokens, pending.press)));
    }

    /// How far a failure has turned the star gold at `now`, 0 to 1.
    fn turned(&self, tokens: &Tokens, now: Timestamp) -> f64 {
        let failed = self.pending.and_then(|p| p.failed);
        failed.map_or(0.0, |f| {
            let turn = tokens.beats(tokens.motion.catch.fail_beats);
            tokens
                .ease(EasingName::Standard)
                .ease(ramp(now.saturating_since(f), turn))
        })
    }

    /// The stay, if it was running at `since`, lengthened by the time held until
    /// `now`.
    pub fn extend(&mut self, since: Timestamp, now: Timestamp) {
        if let Some(until) = &mut self.until
            && *until > since
        {
            *until = *until + now.saturating_since(self.started.max(since));
        }
    }

    /// Drops what has finished at `now`: clips gone round the back, a card under one
    /// that has unfolded, and, once all has gone, the failure (and the card).
    pub fn prune(&mut self, tokens: &Tokens, now: Timestamp) {
        self.clips
            .retain(|c| !(c.slot.target() >= GONE - 1e-9 && c.slot.is_settled(now)));
        let unfold = self.unfold_length(tokens);
        if self.style == Style::Card
            && self.clips.len() > 1
            && self.clips[0].born.is_some_and(|b| now >= b + unfold)
        {
            self.clips.truncate(1);
        }
        if !self.shown(tokens, now) {
            self.pending = None;
            self.until = None;
            if self.style == Style::Card {
                self.clips.clear();
            }
        }
    }

    /// Where `c` stands, places back, and how strongly it is drawn there: where it
    /// is, unless motion is reduced, when it fades out where it was as it fades in
    /// where it goes.
    fn places(&self, tokens: &Tokens, c: &Placed, now: Timestamp) -> [(f64, f64); 2] {
        let target = c.slot.target();
        if self.reduced && (c.from - target).abs() > 1e-9 {
            let u = tokens.ease(EasingName::Standard).ease(ramp(
                now.saturating_since(c.moved),
                tokens.beats(tokens.motion.reduced.fade_beats),
            ));
            [(c.from, 1.0 - u), (target, u)]
        } else if self.reduced {
            [(target, 1.0), (0.0, 0.0)]
        } else {
            [(c.slot.value(now), 1.0), (0.0, 0.0)]
        }
    }

    /// The light trailing `c` round the orbit while it moves, lit by its speed.
    fn trail(&self, tokens: &Tokens, c: &Placed, now: Timestamp, place: &Place) -> Option<Item> {
        if self.reduced {
            return None;
        }
        let o = &tokens.motion.orbit;
        let v = c.slot.velocity(now);
        let strength = (v.abs() / o.trail_speed).min(1.0);
        let s = c.slot.value(now);
        let tail = s - v.signum() * o.trail.min((s - c.from).abs());
        if strength < 0.02 || (s - tail).abs() < 0.02 {
            return None;
        }
        let front = place.card.center();
        Some(Item::Light {
            id: "trail",
            light: Light::Streak {
                path: orbit::arc(tokens, place.anchor, front, tail, s),
                span: (0.0, 1.0),
                width: o.trail_width,
                under: tokens.motion.convergence.under,
            },
            opacity: 0.85 * strength,
        })
    }

    /// The star at `now` over `point`: forming and waiting for the file (gold, with
    /// where its word goes, once the save failed), or opening as `unfolding`.
    fn star(
        &self,
        tokens: &Tokens,
        now: Timestamp,
        point: (f64, f64),
        unfolding: Option<convergence::Unfold>,
    ) -> (Vec<Item>, Option<Word>) {
        let born = self.pending.and_then(|p| p.born).is_some_and(|b| now >= b);
        let star = |size, stretch, tone, opacity| Item::Light {
            id: "star",
            light: convergence::star(tokens, point, size, stretch, tone),
            opacity,
        };
        let Some(p) = self.pending.filter(|_| !born) else {
            let opening = unfolding.filter(|u| u.star > 0.0);
            let items = opening.map(|u| star(1.0, u.stretch, Tone::Accent, u.star));
            return (items.into_iter().collect(), None);
        };
        let since = now.saturating_since(p.press);
        let standard = tokens.ease(EasingName::Standard);
        let (size, seen) = if self.reduced {
            let fade = tokens.beats(tokens.motion.reduced.fade_beats);
            (1.0, standard.ease(ramp(since, fade)))
        } else {
            (convergence::star_size(tokens, since), 1.0)
        };
        let turned = self.turned(tokens, now);
        let items = [(Tone::Accent, 1.0 - turned), (Tone::Warm, turned)]
            .into_iter()
            .filter(|(_, strength)| *strength > 0.0 && size > 0.0)
            .map(|(tone, strength)| star(size, (1.0, 1.0), tone, seen * strength))
            .collect();
        let word = p.failed.map(|_| {
            let below = convergence::star(tokens, point, 1.0, (1.0, 1.0), Tone::Warm)
                .bounds()
                .h
                / 2.0;
            ((point.0, point.1 + below), turned)
        });
        (items, word)
    }

    /// The composition at `now`, standing at `place`.
    #[expect(
        clippy::too_many_lines,
        reason = "its layers, far to near, then the star and the streaks"
    )]
    pub fn frame(&self, tokens: &Tokens, now: Timestamp, place: &Place) -> MomentFrame {
        let card = place.card;
        let point = card.center();
        let presence = self.presence(tokens, now);
        let goes = self.going_at().is_some_and(|u| now > u);
        let gathered = convergence::gathered(tokens, presence, goes, self.reduced);
        // A card under a failure fades, so the gold star and its word stand alone.
        let under_failure = match self.style {
            Style::Card => 1.0 - self.turned(tokens, now),
            Style::Orbit => 1.0,
        };
        let unfold = self.unfold_length(tokens);
        let base_radius = tokens.shape.radius_md * card.w / tokens.motion.catch.card_width;
        let mut layers: Vec<(f64, Vec<Item>)> = Vec::new();
        let mut front = None;
        let mut unfolding = None;
        for (i, c) in self.clips.iter().enumerate() {
            let since = match c.born {
                Some(b) if now < b => continue,
                Some(b) => Some(now.saturating_since(b)),
                None => None,
            };
            if self.style == Style::Card {
                // Only the newest, over the one before while it unfolds; nothing
                // remembered shows.
                let covered = self.clips[0].born.is_some_and(|b| now >= b + unfold);
                if i > 1 || (i == 1 && covered) || c.born.is_none() {
                    continue;
                }
            }
            for (at, weight) in self.places(tokens, c, now) {
                if weight <= 0.0 {
                    continue;
                }
                let (look, center, depth) = match self.style {
                    Style::Orbit => (
                        orbit::look(tokens, at),
                        orbit::place(tokens, place.anchor, point, at),
                        orbit::depth(tokens, at),
                    ),
                    Style::Card => (orbit::look(tokens, 0.0), point, -(i as f64)),
                };
                let u =
                    since.map(|s| convergence::unfold(tokens, s, (card.w, card.h), self.reduced));
                if i == 0 && since.is_some_and(|s| s < unfold) {
                    unfolding = u;
                }
                let (grow, fade, blur, words) = match u {
                    Some(u) if c.over => (1.0, u.opacity, u.blur, u.words),
                    Some(u) => (u.scale, u.opacity, u.blur, u.words),
                    None => (1.0, 1.0, 0.0, 1.0),
                };
                let k = look.scale * grow;
                let rect = Rect::centered(center.0, center.1, card.w * k, card.h * k);
                let radius = base_radius * k;
                let opacity = look.opacity * fade * weight * under_failure;
                let newest = i == 0;
                let words = if newest {
                    words * weight * (1.0 - smooth(at, 0.0, 0.3))
                } else {
                    0.0
                };
                let mut items = Vec::new();
                if self.style == Style::Orbit
                    && let Some(trail) = self.trail(tokens, c, now, place)
                {
                    items.push(trail);
                }
                let picture = picture(tokens, c, look.saturation);
                let id = if newest { "thumb" } else { "older" };
                items.push(match picture {
                    Some(picture) => Item::Image {
                        id,
                        rect,
                        chamfer: 0.0,
                        radius,
                        picture,
                        opacity,
                        blur,
                        clip: None,
                        uv: WHOLE,
                        turn: None,
                        on_picture: false,
                    },
                    None => Item::Thumb {
                        id,
                        rect,
                        radius,
                        blur,
                        opacity,
                        scale: 1.0,
                    },
                });
                if words > 0.0 && c.saved.caption.is_some() {
                    items.push(Item::Light {
                        id: "scrim",
                        light: Light::Scrim {
                            rect,
                            radius,
                            reach: tokens.motion.catch.scrim_reach * k,
                        },
                        opacity: opacity * words,
                    });
                }
                items.push(Item::Light {
                    id: if newest { "card light" } else { "older light" },
                    light: Light::Plate {
                        rect,
                        radius,
                        scale: 1.0,
                        body: 0.0,
                        edge: 1.0,
                        toned: 0.0,
                        brightness: 1.0,
                        tone: Tone::Accent,
                        glint: None,
                    },
                    opacity,
                });
                if newest && c.born.is_some() && weight >= 0.5 {
                    // Its words cannot shrink with it: they go first as it contracts.
                    let k = gathered.scale;
                    let (x, y) = (
                        point.0 + (rect.x - point.0) * k,
                        point.1 + (rect.y - point.1) * k,
                    );
                    front = Some(Front {
                        rect: Rect::new(x, y, rect.w * k, rect.h * k),
                        opacity: opacity * gathered.opacity,
                        words: words * gathered.opacity * smooth(k, 0.88, 1.0),
                    });
                }
                layers.push((depth, items));
            }
        }
        layers.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut items: Vec<Item> = layers.into_iter().flat_map(|(_, i)| i).collect();

        // The star: forming and waiting for the file, or unfolding into the picture.
        let (star, word) = self.star(tokens, now, point, unfolding);
        items.extend(star);
        let word = word.map(|(at, strength)| (at, strength * gathered.opacity));
        for item in &mut items {
            item.scale_about(point, gathered.scale);
            item.fade(gathered.opacity);
        }
        // The glint it goes into.
        if gathered.glint.1 > 0.0 {
            items.push(Item::Light {
                id: "glint",
                light: convergence::star(tokens, point, gathered.glint.0, (1.0, 1.0), Tone::Accent),
                opacity: gathered.glint.1,
            });
        }
        // The streaks, over everything, while they fly in.
        if let Some(p) = self.pending
            && !self.reduced
        {
            let meeting = Meeting {
                at: point,
                room: place.room,
                anchor: place.anchor,
            };
            items.extend(convergence::streaks(
                tokens,
                &meeting,
                now.saturating_since(p.press),
            ));
        }
        MomentFrame {
            items,
            front,
            word,
            presence,
        }
    }
}

/// A clip's muted pictures, one cell per level of [`MUTED`].
type Muted = std::sync::Arc<[std::sync::OnceLock<Picture>; MUTED.len()]>;

/// The largest a clip is drawn, as a share of the front card, while it shows the
/// muted copy at `level`: the copy is made that large, so it is never enlarged and
/// keeps the front's sharpness at any size.
fn largest(tokens: &Tokens, at: usize) -> f64 {
    let steps = 600;
    (0..=steps)
        .map(|i| orbit::look(tokens, GONE * f64::from(i) / f64::from(steps)))
        .filter(|look| level(look.saturation) == Some(at))
        .map(|look| look.scale)
        .fold(0.0, f64::max)
}

/// Which muted copy shows at `saturation`: the nearest, or `None` while the clip
/// is nearly full colour and keeps its own picture.
fn level(saturation: f64) -> Option<usize> {
    if saturation > FULL_COLOUR {
        return None;
    }
    (0..MUTED.len()).min_by(|&a, &b| {
        (MUTED[a] - saturation)
            .abs()
            .total_cmp(&(MUTED[b] - saturation).abs())
    })
}

/// `c`'s picture at `saturation`: its own while nearly full colour, else its
/// muted copy, made now if it is the first time.
fn picture(tokens: &Tokens, c: &Placed, saturation: f64) -> Option<Picture> {
    let whole = c.saved.picture.as_ref()?;
    let Some(at) = level(saturation) else {
        return Some(whole.clone());
    };
    let made = c.muted[at].get_or_init(|| whole.muted(MUTED[at], largest(tokens, at)));
    Some(made.clone())
}

/// A sheet's demo picture: a small sky over ground, its light turned by `n`.
fn demo_picture(n: u8) -> Picture {
    let (w, h) = (96u32, 54u32);
    let hues = [
        ([214, 150, 92], [70, 140, 60]),
        ([235, 180, 120], [130, 90, 160]),
        ([190, 210, 230], [60, 110, 150]),
    ];
    let (sky, ground) = hues[usize::from(n) % hues.len()];
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let horizon = 30 + (x * 6 / w);
            let c = if y < horizon { sky } else { ground };
            let shade = 1.0 - f64::from(y) / f64::from(h) * 0.25;
            let ch = |v: u8| (f64::from(v) * shade) as u8;
            bgra.extend_from_slice(&[ch(c[2]), ch(c[1]), ch(c[0]), 255]);
        }
    }
    Picture {
        key: 0xC0_4E_00 + u64::from(n),
        width: w,
        height: h,
        bgra: bgra.into(),
    }
}

/// The sheets' stage, px.
const SHEET_STAGE: (f64, f64) = (300.0, 190.0);

/// The sheets' demo, filmed: Convergence into a card, or into the orbit with two
/// clips remembered and a second save while the first shows.
pub struct Signature {
    style: Style,
    result: CatchResult,
    reduced: bool,
}

impl Signature {
    /// Convergence into a card ending in `result`.
    pub fn card(result: CatchResult, reduced: bool) -> Self {
        Self {
            style: Style::Card,
            result,
            reduced,
        }
    }

    /// The orbit.
    pub fn orbit(reduced: bool) -> Self {
        Self {
            style: Style::Orbit,
            result: CatchResult::Saved,
            reduced,
        }
    }

    /// The demo's presses and when each file is written, from the start.
    fn script(&self, tokens: &Tokens) -> Vec<(Duration, Duration)> {
        let written = tokens.beats(tokens.motion.catch.result_beats);
        match self.style {
            Style::Card => vec![(Duration::ZERO, written)],
            // The second save comes while the first stays.
            Style::Orbit => {
                let again = written + tokens.beats(2.0);
                vec![(Duration::ZERO, written), (again, again + written)]
            }
        }
    }

    fn hold(tokens: &Tokens) -> Duration {
        tokens.beats(tokens.motion.catch.hold_beats)
    }

    /// The moment as it stands at `t`, every scripted event up to it played.
    fn moment(&self, tokens: &Tokens, t: Duration) -> Moment {
        let mut m = Moment::new(self.style);
        if self.style == Style::Orbit {
            for n in [1, 2] {
                m.remember(
                    tokens,
                    Saved {
                        picture: Some(demo_picture(n)),
                        caption: None,
                        file: None,
                    },
                );
            }
        }
        for (n, (press, written)) in self.script(tokens).into_iter().enumerate() {
            if t >= press {
                m.press(tokens, at(press), self.style, self.reduced);
            }
            if t >= written {
                if self.result == CatchResult::Failed {
                    m.failed(tokens, at(written), Self::hold(tokens));
                } else {
                    let saved = Saved {
                        picture: Some(demo_picture(n as u8)),
                        caption: None,
                        file: None,
                    };
                    m.saved(tokens, at(written), saved, Self::hold(tokens));
                }
            }
        }
        m
    }

    fn place(&self, tokens: &Tokens) -> Place {
        let (cw, ch) = match self.style {
            Style::Card => (
                tokens.motion.catch.card_width,
                tokens.motion.catch.card_height,
            ),
            Style::Orbit => (tokens.motion.orbit.card[0], tokens.motion.orbit.card[1]),
        };
        let inset = tokens.overlay.inset;
        let (w, h) = SHEET_STAGE;
        let card = Rect::new(w - inset - cw, h - inset - ch, cw, ch);
        let (cx, cy) = card.center();
        Place {
            anchor: Anchor {
                right: true,
                bottom: true,
            },
            card,
            room: (w - cx, h - cy),
        }
    }

    fn end(&self, tokens: &Tokens) -> Duration {
        let last = self.script(tokens).last().map_or(Duration::ZERO, |s| s.1);
        let m = self.moment(tokens, last);
        m.ends_at(tokens)
            .map_or(last, |e| e.saturating_since(Timestamp::ZERO))
    }
}

impl NamedMotion for Signature {
    fn name(&self) -> &'static str {
        match (self.style, self.result, self.reduced) {
            (Style::Card, CatchResult::Failed, _) => "convergence-failed",
            (Style::Card, _, false) => "convergence",
            (Style::Card, _, true) => "convergence-reduced",
            (Style::Orbit, _, false) => "orbit",
            (Style::Orbit, _, true) => "orbit-reduced",
        }
    }

    fn tier(&self) -> TierName {
        TierName::Rare
    }

    fn stage(&self) -> (f64, f64) {
        SHEET_STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        self.end(tokens) + tokens.beats(0.125)
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        let result = match self.result {
            CatchResult::Failed => "failed",
            CatchResult::Saved | CatchResult::Short => "saved",
        };
        let lead = |cue: &str, keyframe: Duration| keyframe.saturating_sub(cue_impact(tokens, cue));
        self.script(tokens)
            .into_iter()
            .flat_map(|(press, written)| {
                [
                    CueMark {
                        cue: "press",
                        start: press,
                        keyframe: press,
                    },
                    CueMark {
                        cue: result,
                        start: lead(result, written),
                        keyframe: written,
                    },
                ]
            })
            .collect()
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let frame = self
            .moment(tokens, t)
            .frame(tokens, at(t), &self.place(tokens));
        Scene::new(SHEET_STAGE.0, SHEET_STAGE.1, frame.items)
    }

    fn reduced(&self) -> bool {
        self.reduced
    }

    /// Dense through each press and its file, then the way out; the stays are
    /// still and left out.
    fn sheet_times(&self, tokens: &Tokens) -> Vec<Duration> {
        let mut times = Vec::new();
        let active = tokens.beats(tokens.motion.catch.result_beats + 1.0);
        let script = self.script(tokens);
        let per = if script.len() > 1 { 12 } else { 24 };
        for (press, _) in &script {
            times.extend(uniform(*press, *press + active, per));
        }
        let end = self.end(tokens);
        let going = end.saturating_sub(tokens.beats(tokens.motion.convergence.dissipate_beats));
        times.extend(uniform(going, self.length(tokens), 6));
        times
    }
}

#[cfg(test)]
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "a test picks one kind of item out of a frame"
)]
mod tests {
    use super::{MUTED, Moment, Place, Saved, Signature, Style, demo_picture, largest, level};
    use crate::motions::NamedMotion;
    use crate::motions::catch::CatchResult;
    use crate::motions::convergence::{Anchor, formed};
    use crate::motions::orbit::{GONE, look};
    use crate::scene::{Item, Rect};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::Tokens;
    use std::time::Duration;

    fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    fn place() -> Place {
        Place {
            anchor: Anchor {
                right: true,
                bottom: true,
            },
            card: Rect::new(100.0, 80.0, 160.0, 90.0),
            room: (94.0, 59.0),
        }
    }

    fn saved(n: u8) -> Saved {
        Saved {
            picture: Some(demo_picture(n)),
            caption: Some(("Roblox".into(), 30_000)),
            file: Some(format!("clip{n}.mp4")),
        }
    }

    #[test]
    fn round_the_orbit_a_clip_s_picture_is_never_enlarged() {
        let tokens = Tokens::builtin();
        let clip = saved(1);
        let whole = clip.picture.expect("picture");
        let copies: Vec<_> = (0..MUTED.len())
            .map(|l| whole.muted(MUTED[l], largest(&tokens, l)))
            .collect();
        assert!(copies.iter().all(|c| c.width > 1), "every level is reached");
        for i in 0..=300 {
            let shown = look(&tokens, GONE * f64::from(i) / 300.0);
            let Some(l) = level(shown.saturation) else {
                continue;
            };
            let copy = &copies[l];
            let drawn = f64::from(whole.width) * shown.scale;
            assert!(
                f64::from(copy.width) + 1.0 >= drawn,
                "at {i}: a {}-px copy drawn {drawn:.1} px wide",
                copy.width
            );
        }
    }

    /// Every picture's centre and strength, by id.
    fn cards(m: &Moment, tokens: &Tokens, now: Timestamp) -> Vec<(&'static str, (f64, f64), f64)> {
        m.frame(tokens, now, &place())
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Image {
                    id, rect, opacity, ..
                } => Some((*id, rect.center(), *opacity)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_second_save_moves_the_first_back_from_where_it_stands_with_no_jump() {
        let tokens = Tokens::builtin();
        let hold = Duration::from_secs(3);
        let mut m = Moment::new(Style::Orbit);
        m.press(&tokens, at(0), Style::Orbit, false);
        m.saved(&tokens, at(600), saved(1), hold);
        let before = cards(&m, &tokens, at(1500));
        m.press(&tokens, at(1500), Style::Orbit, false);
        let after = cards(&m, &tokens, at(1500));
        assert_eq!(before, after, "the press changes nothing at its instant");
        let soon = cards(&m, &tokens, at(1516));
        let moved = (soon[0].1.0 - before[0].1.0).hypot(soon[0].1.1 - before[0].1.1);
        assert!(moved > 0.0 && moved < 6.0, "it sets off smoothly: {moved}");
        // Pressed again mid-way: it keeps going, from where it is.
        m.press(&tokens, at(1600), Style::Orbit, false);
        let a = cards(&m, &tokens, at(1600));
        let b = cards(&m, &tokens, at(1608));
        assert!((a[0].1.0 - b[0].1.0).abs() < 6.0);
    }

    #[test]
    fn older_clips_recede_and_only_the_newest_has_words() {
        let tokens = Tokens::builtin();
        let hold = Duration::from_secs(3);
        let mut m = Moment::new(Style::Orbit);
        for (n, t) in [(1, 0), (2, 1500), (3, 3000)] {
            m.press(&tokens, at(t), Style::Orbit, false);
            m.saved(&tokens, at(t + 600), saved(n), hold);
        }
        let frame = m.frame(&tokens, at(4500), &place());
        let scrims = frame.items.iter().filter(|i| i.id() == "scrim").count();
        assert_eq!(scrims, 1, "words on the newest only");
        let shown = cards(&m, &tokens, at(4500));
        let strength = |id| {
            shown
                .iter()
                .filter(|c| c.0 == id)
                .map(|c| c.2)
                .collect::<Vec<_>>()
        };
        let older = strength("older");
        assert_eq!(older.len(), 2);
        assert!(older.iter().any(|o| (o - 0.35).abs() < 1e-6));
        assert!(older.iter().any(|o| (o - 0.15).abs() < 1e-6));
    }

    #[test]
    fn nothing_moves_while_it_stays() {
        let tokens = Tokens::builtin();
        let mut m = Moment::new(Style::Orbit);
        m.press(&tokens, at(0), Style::Orbit, false);
        m.saved(&tokens, at(600), saved(1), Duration::from_secs(3));
        assert_eq!(
            m.frame(&tokens, at(2000), &place()),
            m.frame(&tokens, at(3000), &place())
        );
    }

    #[test]
    fn a_save_during_the_way_out_grows_back_from_where_it_stood() {
        let tokens = Tokens::builtin();
        let mut m = Moment::new(Style::Card);
        m.press(&tokens, at(0), Style::Card, false);
        m.saved(&tokens, at(600), saved(1), Duration::from_secs(1));
        let going = m.until.expect("staying");
        let mid = going + Duration::from_millis(90);
        let p = m.presence(&tokens, mid);
        assert!(p > 0.0 && p < 1.0, "half gone: {p}");
        m.press(&tokens, mid, Style::Card, false);
        assert!((m.presence(&tokens, mid) - p).abs() < 1e-9, "no jump");
        assert!(m.presence(&tokens, mid + Duration::from_millis(400)) > 0.999);
        // The card under the new press stays; the new one unfolds over it.
        m.saved(
            &tokens,
            mid + Duration::from_millis(500),
            saved(2),
            Duration::from_secs(1),
        );
        let both = cards(
            &m,
            &tokens,
            mid + Duration::from_millis(500) + formed(&tokens),
        );
        assert_eq!(both.len(), 2, "the new over the old: {both:?}");
    }

    #[test]
    fn the_way_out_contracts_into_a_faint_glint_and_leaves_nothing() {
        let tokens = Tokens::builtin();
        let mut m = Moment::new(Style::Orbit);
        m.press(&tokens, at(0), Style::Orbit, false);
        m.saved(&tokens, at(600), saved(1), Duration::from_secs(1));
        let end = m.ends_at(&tokens).expect("written");
        let going = m.until.expect("staying");
        let mid = going + (end.saturating_since(going)) * 2 / 3;
        let frame = m.frame(&tokens, mid, &place());
        assert!(frame.items.iter().any(|i| i.id() == "glint"));
        let last = m.frame(&tokens, end, &place());
        assert!(
            last.items.iter().all(|i| i.opacity() < 1e-6),
            "{:?}",
            last.items
        );
        assert!(!m.shown(&tokens, end));
    }

    #[test]
    fn a_failure_turns_the_star_gold_alone_and_the_next_save_takes_the_front() {
        let tokens = Tokens::builtin();
        let centre = place().card.center();
        let mut m = Moment::new(Style::Orbit);
        m.press(&tokens, at(0), Style::Orbit, false);
        m.saved(&tokens, at(600), saved(1), Duration::from_secs(5));
        m.press(&tokens, at(1500), Style::Orbit, false);
        m.failed(&tokens, at(1800), Duration::from_secs(2));
        let later = m.frame(&tokens, at(3000), &place());
        assert!(later.word.is_some_and(|w| w.1 > 0.99));
        // Round the orbit the clip stays back: the front is the gold star's.
        let shown = cards(&m, &tokens, at(3000));
        assert!((shown[0].1.0 - centre.0).abs() > 20.0, "it stayed back");
        // The next save, while the failure shows, takes the front; the first stays
        // one place back, not two.
        m.press(&tokens, at(3200), Style::Orbit, false);
        m.saved(&tokens, at(3500), saved(2), Duration::from_secs(2));
        let both = cards(&m, &tokens, at(5000));
        let first = both.iter().find(|c| c.0 == "older").expect("the first");
        assert!((first.2 - tokens.motion.orbit.opacity[0]).abs() < 1e-6);
        // One card, under a failure: it fades, leaving the gold star alone.
        let mut card = Moment::new(Style::Card);
        card.press(&tokens, at(0), Style::Card, false);
        card.saved(&tokens, at(600), saved(1), Duration::from_secs(5));
        card.press(&tokens, at(1500), Style::Card, false);
        card.failed(&tokens, at(1800), Duration::from_secs(2));
        assert!(cards(&card, &tokens, at(3000)).iter().all(|c| c.2 < 1e-6));
    }

    #[test]
    fn the_sheets_end_with_nothing_shown() {
        let tokens = Tokens::builtin();
        for motion in [
            Signature::card(CatchResult::Saved, false),
            Signature::card(CatchResult::Failed, false),
            Signature::card(CatchResult::Saved, true),
            Signature::orbit(false),
            Signature::orbit(true),
        ] {
            let scene = motion.scene(&tokens, motion.length(&tokens));
            assert!(
                scene.items.iter().all(|i| i.opacity() < 1e-6),
                "{}",
                motion.name()
            );
        }
    }
}
