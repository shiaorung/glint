//! The guide as it is played: which step shows, the app it is tried in, the star that
//! leads to where it is done (and does it, asked to), where the note stands, and how
//! far the lights stand alone between two chapters. Pure: every place and time comes in.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::{Arrangement, Look};
use glint_core::tokens::{EasingName, Tokens};
use glint_ui::motion::Tween;
use glint_ui::scene::{Picture, Rect};

use super::note::{self, Around, Note};
use super::practice::Practice;
use super::stage::Places;
use super::steps::{Do, STEPS, Setting, Spot, Step};
use crate::app::{App, FirstRun, Mods, Msg, Tab};
use crate::view::{Layout, Target};

/// Where the star is, or is going. Two the same are one place, however it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Goal {
    /// It has not come yet.
    #[default]
    Nowhere,
    /// At a page before the guide: the step, its question, and whether it is answered.
    Page(FirstRun, usize, bool),
    /// Over a chapter's name.
    Chapter,
    /// By the words.
    Home,
    /// At the keys.
    Keys,
    /// At what a step's act is done at.
    Act(usize, usize),
    /// The hand's own way: it is there already.
    Hand,
    /// With a clip, to the chat.
    Chat,
    /// By the clock.
    Tray,
    /// In the middle of the last scene.
    Mark,
}

/// The star on its way, window px.
#[derive(Clone, Copy, Debug, Default)]
pub struct Star {
    from: (f64, f64),
    to: (f64, f64),
    left: Timestamp,
    goal: Goal,
}

impl Star {
    /// One that waits at `at`, to set off from there.
    pub fn resting(at: (f64, f64)) -> Self {
        Self {
            from: at,
            to: at,
            left: Timestamp::ZERO,
            goal: Goal::Mark,
        }
    }

    /// It is to be at `to` for `goal`: it sets off when that is new, and stays with it
    /// while it is not. Its first place, and every one when `reduced`, it is at at once.
    pub fn lead(
        &mut self,
        goal: Goal,
        to: (f64, f64),
        reduced: bool,
        now: Timestamp,
        tokens: &Tokens,
    ) {
        if goal == Goal::Hand || self.goal == Goal::Nowhere || reduced {
            (self.from, self.left) = (to, Timestamp::ZERO);
        } else if goal != self.goal {
            (self.from, self.left) = (self.at(now, tokens), now);
        }
        (self.goal, self.to) = (goal, to);
    }

    /// Whether it has not come yet.
    pub fn is_nowhere(&self) -> bool {
        self.goal == Goal::Nowhere
    }

    /// Where it was `back` before `now`, on the way it is on.
    pub fn at_before(&self, now: Timestamp, back: Duration, tokens: &Tokens) -> (f64, f64) {
        let since = now.saturating_since(self.left).saturating_sub(back);
        self.at(self.left + since, tokens)
    }

    /// How far along it is, 0 to 1.
    pub fn along(&self, now: Timestamp, tokens: &Tokens) -> f64 {
        let length = tokens.beats(tokens.tour.fly_beats).as_secs_f64().max(1e-6);
        let t = now.saturating_since(self.left).as_secs_f64() / length;
        tokens.ease(EasingName::InOut).ease(t.min(1.0))
    }

    /// Where it is: its way bows.
    pub fn at(&self, now: Timestamp, tokens: &Tokens) -> (f64, f64) {
        let k = self.along(now, tokens);
        let (dx, dy) = (self.to.0 - self.from.0, self.to.1 - self.from.1);
        let b = tokens.tour.bow * 4.0 * k * (1.0 - k);
        (self.from.0 + dx * k + dy * b, self.from.1 + dy * k - dx * b)
    }
}

/// The star's hand: which of the step's acts it does, since when, and how many of that
/// act's beats are played.
#[derive(Clone, Copy, Debug)]
struct Hand {
    act: usize,
    since: Timestamp,
    beat: usize,
    /// Where the act is done, window px, once it has begun.
    held: Option<(f64, f64)>,
}

/// A beat of what the hand does.
#[derive(Clone, Copy, Debug)]
enum Beat {
    Down,
    Up,
    Drop,
    Keys,
    Char(char),
    Key,
    Next,
}

/// What a frame of it asks of the app.
#[derive(Clone, Debug, Default)]
pub struct Played {
    /// Cues, to be heard.
    pub cues: Vec<&'static str>,
    /// The step is over: on to the next.
    pub on: bool,
}

/// The guide, being played.
#[derive(Clone, Debug)]
pub struct Walk {
    /// Which step shows.
    pub at: usize,
    /// The app it is tried in.
    pub practice: Practice,
    /// It, as the step began.
    was: Box<App>,
    /// The look the guide began in.
    look: Look,
    /// When the step began.
    pub began: Timestamp,
    /// When it was done.
    pub done: Option<Timestamp>,
    /// The star did it, not the user.
    pub shown: bool,
    /// When the star had done all of it.
    over: Option<Timestamp>,
    hand: Option<Hand>,
    /// How far the app, the game and the friend's chat are there.
    pub copy: Tween,
    /// The game.
    pub game: Tween,
    /// The friend's chat.
    pub friend: Tween,
    /// The look chosen by hand, to be kept.
    pub chosen: Option<Look>,
    /// How far its window has gone to the clock, 0 to 1, as of the last frame.
    pub away: f64,
    /// Since when the lights stand alone, before a chapter, and for how long.
    turned: Option<(Timestamp, Duration)>,
    /// The step has not begun: they still do, as of the last frame.
    pub apart: bool,
    /// The app is still as the step before left it: it changes once they hide it.
    behind: bool,
    /// How far they do, 0 to 1, as of the last frame.
    pub veil: f64,
    /// The note lies across the foot, under the game; else it is small, and goes here.
    wide: bool,
    note: Rect,
    /// It has not been placed for the step shown.
    fresh: bool,
    /// Its corner, on its way there.
    glide: [Tween; 2],
    /// A press that began in the app is still held.
    pub inside: bool,
}

impl Walk {
    /// It from its first step, for `host`.
    pub fn new(host: &App, now: Timestamp, tokens: &Tokens) -> Self {
        let practice = Practice::new(host, host.tour.size, now);
        let rest = Tween::rest(0.0, tokens.ease(EasingName::InOut));
        let mut walk = Self {
            // Before the first.
            at: STEPS.len(),
            was: Box::new(practice.app.clone()),
            look: practice.app.config.look.clone(),
            practice,
            began: now,
            done: None,
            shown: false,
            over: None,
            hand: None,
            copy: rest,
            game: rest,
            friend: rest,
            chosen: None,
            away: 0.0,
            turned: None,
            apart: false,
            behind: false,
            veil: 0.0,
            wide: true,
            note: Rect::default(),
            fresh: true,
            glide: [rest; 2],
            inside: false,
        };
        walk.go(0, now, tokens);
        walk
    }

    /// The step shown.
    pub fn step(&self) -> &'static Step {
        &STEPS[self.at.min(STEPS.len() - 1)]
    }

    /// The app as the step began.
    pub fn was(&self) -> &App {
        &self.was
    }

    /// Goes to step `at`: where a chapter begins, once the lights have stood alone.
    pub fn go(&mut self, at: usize, now: Timestamp, tokens: &Tokens) {
        self.let_go(now, tokens);
        let before = self.at;
        self.at = at.min(STEPS.len() - 1);
        let step = self.step();
        (self.done, self.shown, self.over) = (None, false, None);
        self.fresh = true;
        // Not a step back, nor where it is already.
        let new = before != self.at && before != self.at + 1;
        self.behind = step.chapter.first() == self.at && new;
        self.turned = None;
        self.began = now;
        if self.behind {
            self.part(now, tokens.beats(tokens.tour.chapter_beats), tokens);
        } else {
            self.set(now, tokens);
            self.come(now, tokens.beats(tokens.tour.word_beats), tokens);
        }
        let friend = step.acts.iter().any(|a| matches!(a, Do::Out(_)));
        self.friend(f64::from(u8::from(friend)), now, tokens);
    }

    /// The app goes to where the step is tried.
    fn set(&mut self, now: Timestamp, tokens: &Tokens) {
        let step = self.step();
        self.behind = false;
        self.practice.begin();
        self.practice.closes = step
            .acts
            .iter()
            .any(|a| matches!(a, Do::Click(Spot::At(Target::Close))));
        if self.chosen.is_none() {
            // The look the star showed goes with its step.
            self.practice.app.config.look = self.look.clone();
        }
        if step.acts.iter().any(|a| matches!(a, Do::Press)) {
            self.practice.caught = None;
        }
        self.practice.go(step.setting, now, tokens);
        *self.was = self.practice.app.clone();
    }

    /// The lights stand alone from `at` on for `long`: the step begins as they give way.
    fn part(&mut self, at: Timestamp, long: Duration, tokens: &Tokens) {
        self.turned = Some((at, long));
        self.began = at + long.saturating_sub(tokens.beats(tokens.tour.word_beats));
    }

    /// Whether the lights are still coming before a chapter, over what was there.
    fn coming(&self, now: Timestamp) -> bool {
        self.turned
            .is_some_and(|(at, long)| now.saturating_since(at) < long / 2)
    }

    /// How far the lights stand alone at `now`, 0 to 1.
    fn parted(&self, now: Timestamp, tokens: &Tokens) -> f64 {
        let Some((at, long)) = self.turned else {
            return 0.0;
        };
        let ramp = tokens.beats(tokens.tour.word_beats).as_secs_f64().max(1e-6);
        let since = now.saturating_since(at);
        let left = long.saturating_sub(since).as_secs_f64();
        let k = (since.as_secs_f64().min(left) / ramp).min(1.0);
        tokens.ease(EasingName::InOut).ease(k)
    }

    /// How long the lights have stood alone by `now`, seconds.
    pub fn parting(&self, now: Timestamp) -> f64 {
        let since = |at: Timestamp| now.saturating_since(at).as_secs_f64();
        self.turned.map_or(0.0, |(at, _)| since(at))
    }

    /// Asked to go on while they do: they give way now, or as soon as they are all there,
    /// as the page changes behind them.
    fn give_way(&mut self, now: Timestamp, tokens: &Tokens) {
        let Some((at, long)) = self.turned else {
            return;
        };
        let ramp = tokens.beats(tokens.tour.word_beats);
        let hurried = now.saturating_since(at).max(ramp) + ramp;
        self.part(at, hurried.min(long), tokens);
    }

    /// The app and the game come or go, from `at` on, over `length`.
    fn come(&mut self, at: Timestamp, length: Duration, tokens: &Tokens) {
        let setting = self.step().setting;
        let there = |on: bool| f64::from(u8::from(on));
        let away = self.practice.closed.is_some();
        let game = away || matches!(setting, Setting::Game | Setting::Keys);
        let curve = tokens.ease(EasingName::Standard);
        for (tween, to) in [
            (&mut self.copy, there(setting.in_app())),
            (&mut self.game, there(game && setting != Setting::End)),
        ] {
            if (tween.target() - to).abs() > 0.0 {
                tween.go(at, to, length, curve);
            }
        }
    }

    /// The friend's chat comes or goes.
    fn friend(&mut self, to: f64, now: Timestamp, tokens: &Tokens) {
        if (self.friend.target() - to).abs() > 0.0 {
            let curve = tokens.ease(EasingName::Standard);
            self.friend
                .go(now, to, tokens.beats(tokens.tour.word_beats), curve);
        }
    }

    /// The note, where it goes to in a window `size` big.
    pub fn note(&self, size: (f64, f64), tokens: &Tokens) -> Note {
        if self.wide {
            Note::wide(size, tokens)
        } else {
            Note::small((self.note.x, self.note.y), tokens)
        }
    }

    /// How far from there it is yet, px.
    pub fn gliding(&self, now: Timestamp) -> (f64, f64) {
        if self.wide {
            return (0.0, 0.0);
        }
        let [x, y] = self.glide.each_ref().map(|t| t.value(now) - t.target());
        (x, y)
    }

    /// How far the app shows at `now`, 0 to 1, and how far the made-up game does.
    pub fn shown(&self, now: Timestamp) -> [f64; 2] {
        let open = 1.0 - self.veil;
        let copy = self.copy.value(now) * (1.0 - self.away.powi(3));
        [copy * open, self.game.value(now) * open]
    }

    /// The picture of the clip carried out of the copy, or let go over the chat.
    pub fn carried_picture(&self) -> Option<Picture> {
        let app = &self.practice.app;
        let entry = app.clips.index.entries.first()?;
        let thumb = app.clips.thumbs.get(entry.thumbnail.as_ref()?)?;
        thumb.clone()
    }

    /// Where the clip carried is: at the star that carries it, or the user's `pointer`.
    pub fn carrier(&self, pointer: (f64, f64)) -> Option<(f64, f64)> {
        self.hand.is_none().then_some(pointer)
    }

    /// Asked to go on: the star does what the step is about, or, that done or under
    /// way, the next step comes. Whether it does.
    pub fn ask(&mut self, now: Timestamp, tokens: &Tokens) -> bool {
        if now < self.began {
            self.give_way(now, tokens);
            return false;
        }
        let first = self.next_act(0);
        if self.done.is_some() || self.hand.is_some() || self.over.is_some() {
            return true;
        }
        let Some(act) = first else { return true };
        self.shown = true;
        self.hand = Some(Hand {
            act,
            since: now,
            beat: 0,
            held: None,
        });
        false
    }

    /// The hand lets go of what it does.
    fn let_go(&mut self, now: Timestamp, tokens: &Tokens) {
        if self.hand.take().is_some_and(|h| h.held.is_some()) {
            for msg in [Msg::Held(Mods::default()), Msg::Release] {
                self.practice.tell(msg, now, tokens);
            }
            self.practice.carried.clear();
        }
    }

    /// Something the user did in the app.
    pub fn tell(&mut self, msg: Msg, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        if matches!(msg, Msg::Press | Msg::Key(..)) {
            self.let_go(now, tokens);
            // Done, it stays while the user goes on trying.
            self.done = self.done.map(|_| now);
        }
        // While the star's hand is in it, the user's pointer only waits.
        if self.hand.is_some() && matches!(msg, Msg::Pointer(..) | Msg::PointerLeft) {
            return Vec::new();
        }
        let cues = self.practice.tell(msg, now, tokens);
        let look = &self.practice.app.config.look;
        if *look != self.look {
            self.chosen = Some(look.clone());
        }
        cues
    }

    /// Whether the save keys are what is waited for.
    pub fn waits(&self) -> bool {
        self.done.is_none() && self.step().acts.iter().any(|a| matches!(a, Do::Press))
    }

    /// The save keys, over the game.
    pub fn press(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        self.practice.press(now, tokens)
    }

    /// A clip carried out of the app is let go, over the chat or not.
    pub fn drop(&mut self, over: bool, now: Timestamp) -> bool {
        let carried = !std::mem::take(&mut self.practice.carried).is_empty();
        if carried && over {
            self.practice.sent = Some(now);
        }
        carried && over
    }

    /// The first act from the `from`th on that is left to do.
    fn next_act(&self, from: usize) -> Option<usize> {
        let acts = self.step().acts;
        (from..acts.len()).find(|i| !self.over_with(&acts[*i], acts.get(i + 1)))
    }

    /// Whether `act`, with `next` after it, needs no doing: it is done already, or only
    /// led to what shows.
    fn over_with(&self, act: &Do, next: Option<&Do>) -> bool {
        let app = &self.practice.app;
        match act {
            Do::Pick(Spot::At(Target::Card(i))) => {
                let entry = app.clips.index.entries.get(*i);
                entry.is_some_and(|e| app.clips.picked.contains(&e.id))
            }
            Do::Click(Spot::At(Target::Field(_))) => app.menu.is_some(),
            Do::Click(Spot::Film(_)) => {
                let editor = app.editor.as_ref();
                editor.is_some_and(|e| e.selection().is_some())
            }
            Do::Click(Spot::At(Target::Search)) => app.clips.field.is_some(),
            Do::Click(Spot::At(Target::Tab(tab))) => app.tab == *tab,
            Do::Click(Spot::At(Target::Page(page))) => app.system.page == *page,
            // The other layouts have every place in view.
            Do::Click(Spot::At(Target::Island)) => {
                let there = next.is_some_and(|next| self.over_with(next, None));
                let island = app.config.window.arrangement == Arrangement::Island;
                there || app.island.open || !island
            }
            Do::Key(..) if next.is_some() => app.palette.open,
            _ => false,
        }
    }

    /// Where the star points: the act to do and its place, window px.
    fn pointed(&self, layout: &Layout) -> Option<(usize, Spot, Rect)> {
        let acts = self.step().acts;
        let from = self.next_act(0)?;
        let place = |i: usize| {
            let spot = acts.get(i)?.spot()?;
            Some((i, spot, spot.rect(&self.practice.app, layout)?))
        };
        // Past a rest, once what it uncovers shows.
        match (&acts[from], place(from + 1)) {
            (Do::Rest(_), Some(next)) => Some(next),
            _ => place(from),
        }
    }

    /// The control the star points at, window px, while the step waits to be done.
    pub fn target(&self, tokens: &Tokens) -> Option<Rect> {
        let led = self.done.is_some() || self.hand.is_some() || self.over.is_some();
        if led || !self.step().setting.in_app() {
            return None;
        }
        let layout = self.practice.layout(tokens);
        self.pointed(&layout).map(|(.., r)| r)
    }

    /// Once a frame. `star` goes where it leads.
    pub fn frame(
        &mut self,
        star: &mut Star,
        places: &Places,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Played {
        let step = self.step();
        self.practice.size = places.size;
        if self.behind && !self.coming(now) {
            self.set(now, tokens);
            // The least a change can take: it is not seen.
            self.come(now, Duration::from_nanos(1), tokens);
        }
        let mut out = Played {
            cues: self.practice.frame(step.setting, now, tokens),
            on: false,
        };
        self.veil = self.parted(now, tokens);
        self.apart = now < self.began;
        let since = |at: Timestamp| now.saturating_since(at).as_secs_f64();
        self.away = self.practice.closed.map_or(0.0, |at| {
            let length = tokens.beats(tokens.tiers.rare.max_beats).as_secs_f64();
            let t = since(at) / length.max(1e-6);
            tokens.ease(EasingName::Standard).ease(t.min(1.0))
        });
        if self.apart {
            let goal = (Goal::Chapter, places.chapter);
            star.lead(goal.0, goal.1, self.practice.app.reduced, now, tokens);
            self.settle(places, now, tokens);
            return out;
        }
        out.cues.extend(self.play(now, tokens));
        let held = self.inside || self.hand.is_some();
        let long = tokens.beats(tokens.tour.held_beats).as_secs_f64();
        // What the star did shows a moment later, or, were it not taken, is let be.
        let past = self.over.is_some_and(|at| since(at) >= long);
        if self.done.is_none() && !held && (past || (step.done)(&self.practice, &self.was)) {
            self.done = Some(now);
        }
        // What is only looked at is looked at a while.
        let looks = matches!(step.acts.last(), Some(Do::Rest(_)));
        let dwell = if step.setting == Setting::Game || looks {
            long
        } else {
            tokens.beats(tokens.tour.dwell_beats).as_secs_f64()
        };
        out.on = self.done.is_some_and(|at| !held && since(at) >= dwell);
        // Its window gone, the game is what there is.
        self.come(now, tokens.beats(tokens.tour.word_beats), tokens);
        self.settle(places, now, tokens);
        let (goal, to) = self.lead(star, places, now, tokens);
        star.lead(goal, to, self.practice.app.reduced, now, tokens);
        out
    }

    /// Whether anything of it moves on its own at `now`, past the lights.
    pub fn moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        let plays = matches!(self.step().setting, Setting::Game | Setting::Keys);
        plays && self.practice.plays(now, tokens)
            || self.hand.is_some()
            || self.done.is_some()
            || self.over.is_some()
            || ![self.copy, self.game, self.friend]
                .iter()
                .all(|t| t.is_done(now))
            || self.glide.iter().any(|t| !t.is_done(now))
            || self.veil > 0.0
            || now < self.began
            || (self.practice.closed.is_some() && self.away < 1.0)
            || self.practice.busy()
            || self.practice.app.animating(tokens, now)
    }

    /// The note goes beside what the step speaks of, off all it needs and all that is
    /// open; not while anything is dragged.
    fn settle(&mut self, places: &Places, now: Timestamp, tokens: &Tokens) {
        let step = self.step();
        let drags = |h: &Hand| {
            let act = step.acts.get(h.act);
            h.held.is_some() && matches!(act, Some(Do::Drag(..) | Do::Out(_)))
        };
        // As the lights come it goes from where it was; under them it is moved.
        if self.inside
            || self.hand.as_ref().is_some_and(drags)
            || self.coming(now)
            || step.setting == Setting::End
        {
            return;
        }
        let was_wide = std::mem::replace(&mut self.wide, !step.setting.in_app());
        if self.wide {
            return;
        }
        let around = self.around(places, tokens);
        let was = (!self.fresh).then_some(self.note);
        let gap = tokens.tour.star + tokens.space.xs;
        let r = note::place(Note::size(tokens), &around, gap, was);
        let hidden = was_wide || self.veil > 0.0 || self.practice.app.reduced;
        let length = if hidden {
            Duration::ZERO
        } else {
            tokens.beats(tokens.tour.fly_beats)
        };
        let curve = tokens.ease(EasingName::InOut);
        for (tween, to) in self.glide.iter_mut().zip([r.x, r.y]) {
            if (tween.target() - to).abs() > 0.0 || hidden {
                tween.go(now, to, length, curve);
            }
        }
        (self.note, self.fresh) = (r, false);
    }

    /// What the note is placed by: what the step speaks of, every place it is done at,
    /// what is open over the page, and what is on the page.
    fn around(&self, places: &Places, tokens: &Tokens) -> Around {
        let app = &self.practice.app;
        let layout = self.practice.layout(tokens);
        let (c, s) = (layout.chrome.content, &tokens.space);
        let room = Rect::new(c.x + s.lg, c.y + s.xs, c.w - 2.0 * s.lg, c.h - s.xs - s.lg);
        if app.tab == Tab::Clips && self.practice.closed.is_some() {
            // Under the game its window has gone to.
            return Around {
                room,
                clear: vec![places.game],
                ..Around::default()
            };
        }
        let step = self.step();
        let mut clear: Vec<Rect> = (step.acts.iter())
            .filter_map(|a| a.spot()?.rect(app, &layout))
            .collect();
        if step.acts.iter().any(|a| matches!(a, Do::Out(_))) {
            clear.push(places.chat);
        }
        let mut full = Vec::new();
        match app.tab {
            Tab::Clips => {
                if let Some(p) = &layout.clips.player {
                    let head = Rect::new(c.x, c.y, c.w, p.video.y - c.y);
                    clear.extend([p.handle, head]);
                    clear.extend(p.panel.as_ref().filter(|_| p.panel_open).map(|p| p.rect));
                    full.push(p.picture);
                } else {
                    let cards = layout.regions().iter();
                    let cards = cards.filter(|(_, t)| matches!(t, Target::Card(_)));
                    full.extend(cards.map(|(r, _)| *r));
                }
                clear.extend(app.clips.toast.as_ref().map(|_| layout.clips.toast));
            }
            Tab::Studio => {
                clear.push(layout.studio.sheet);
                clear.extend(layout.studio.lens);
                clear.extend(layout.studio.popover.as_ref().map(|p| p.rect));
                full.push(layout.canvas);
            }
            Tab::System => {
                clear.push(layout.system.sidebar);
                full.extend(&layout.system.cards);
            }
        }
        clear.extend(layout.menu.as_ref().map(|m| m.rect));
        clear.extend(layout.palette.iter().flat_map(|p| [p.capsule, p.list]));
        Around {
            room,
            of: self.pointed(&layout).map(|(.., r)| r),
            clear,
            full,
        }
    }

    /// Where the star leads: to where the step is done, or it stays by the words.
    fn lead(
        &self,
        star: &Star,
        places: &Places,
        now: Timestamp,
        tokens: &Tokens,
    ) -> (Goal, (f64, f64)) {
        let step = self.step();
        let hand = self.hand.filter(|h| h.held.is_some());
        let sends = !self.practice.carried.is_empty() || self.practice.sent.is_some();
        let pointed = if step.setting.in_app() {
            self.pointed(&self.practice.layout(tokens))
        } else {
            None
        };
        if sends && self.hand.is_some() {
            (Goal::Chat, places.chat.center())
        } else if let Some(at) = hand.and_then(|h| self.hand_at(h, now, tokens)) {
            (Goal::Hand, at)
        } else if step.setting == Setting::End {
            (Goal::Mark, super::guide::last_place(places, tokens))
        } else if self.practice.closed.is_some() {
            (Goal::Tray, (places.tray.x, places.tray.y))
        } else if self.done.is_some() || self.over.is_some() {
            // It rests where it was done.
            (star.goal, star.to)
        } else if step.acts.iter().any(|a| matches!(a, Do::Press)) {
            let r = self.note(places.size, tokens).keys;
            (Goal::Keys, (r.x + r.w, r.y))
        } else if let Some((i, spot, r)) = pointed {
            // Doing it, it goes to the very place; waiting, it stands beside it.
            let very = spot.point(r);
            let at = if self.hand.is_some() {
                very
            } else {
                places.beside(r, very, tokens)
            };
            (
                Goal::Act(self.at, i * 2 + usize::from(self.hand.is_some())),
                at,
            )
        } else {
            (Goal::Home, self.note(places.size, tokens).star)
        }
    }

    /// Where the hand is, window px, while it is at something.
    fn hand_at(&self, h: Hand, now: Timestamp, tokens: &Tokens) -> Option<(f64, f64)> {
        let (x, y) = h.held?;
        let act = self.step().acts.get(h.act)?;
        let t = now.saturating_since(h.since).as_secs_f64();
        let [fly, press, drag, _] = paces(tokens);
        let k = tokens
            .ease(EasingName::InOut)
            .ease(((t - fly - press) / drag).clamp(0.0, 1.0));
        let (w, height) = self.practice.size;
        Some(match act {
            Do::Drag(spot, dx, dy) => {
                let along = match spot {
                    Spot::On(..) => spot.rect(&self.practice.app, &self.practice.layout(tokens)),
                    _ => None,
                };
                let w = along.map_or(w, |r| r.w);
                (x + dx * w * k, y + dy * height * k)
            }
            Do::Out(_) => (x + 0.05 * w * k, y - 0.02 * height * k),
            Do::Rest(spot) => {
                let layout = self.practice.layout(tokens);
                let r = spot.rect(&self.practice.app, &layout)?;
                (r.x + r.w * (0.12 + 0.76 * k), y)
            }
            _ => (x, y),
        })
    }

    /// The star does the step's next act.
    fn play(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        let mut cues = Vec::new();
        let Some(mut h) = self.hand else {
            return cues;
        };
        let Some(act) = self.step().acts.get(h.act) else {
            self.hand = None;
            return cues;
        };
        let t = now.saturating_since(h.since).as_secs_f64();
        let [fly, ..] = paces(tokens);
        let layout = self.practice.layout(tokens);
        let place = act.spot().and_then(|s| {
            let r = s.rect(&self.practice.app, &layout)?;
            Some(s.point(r))
        });
        if act.spot().is_some() && h.held.is_none() && t >= fly {
            if place.is_none() {
                // What it was to be done at does not show: it is let be.
                self.next(h, now);
                return cues;
            }
            h.held = place;
            self.hand = Some(h);
        }
        if let Some((x, y)) = self.hand_at(h, now, tokens)
            && self.practice.carried.is_empty()
        {
            cues.extend(self.practice.tell(Msg::Pointer(x, y), now, tokens));
        }
        let beats = beats(act, tokens);
        while let Some((_, beat)) = beats.get(h.beat).filter(|(at, _)| *at <= t) {
            h.beat += 1;
            self.hand = Some(h);
            cues.extend(match beat {
                Beat::Down => {
                    if matches!(act, Do::Pick(_)) {
                        let ctrl = Mods {
                            ctrl: true,
                            ..Mods::default()
                        };
                        self.practice.tell(Msg::Held(ctrl), now, tokens);
                    }
                    self.practice.tell(Msg::Press, now, tokens)
                }
                Beat::Up => {
                    let cues = self.practice.tell(Msg::Release, now, tokens);
                    self.practice.tell(Msg::Held(Mods::default()), now, tokens);
                    cues
                }
                Beat::Drop => {
                    self.drop(true, now);
                    self.practice.tell(Msg::Release, now, tokens)
                }
                Beat::Keys => self.practice.press(now, tokens),
                Beat::Char(c) => self.practice.tell(Msg::Text(c.to_string()), now, tokens),
                Beat::Key => {
                    if let Do::Key(key, mods) = *act {
                        self.practice.tell(Msg::Key(key, mods), now, tokens)
                    } else {
                        Vec::new()
                    }
                }
                Beat::Next => {
                    self.next(h, now);
                    return cues;
                }
            });
        }
        cues
    }

    /// The hand goes on to the act after `h`'s, or has done them all.
    fn next(&mut self, h: Hand, now: Timestamp) {
        self.hand = self.next_act(h.act + 1).map(|act| Hand {
            act,
            since: now,
            beat: 0,
            held: None,
        });
        if self.hand.is_none() {
            self.over = Some(now);
        }
    }
}

/// How long the hand flies, holds a press, drags, and types a letter, seconds.
fn paces(tokens: &Tokens) -> [f64; 4] {
    let t = &tokens.tour;
    [t.fly_beats, t.press_beats, t.drag_beats, t.type_beats].map(|b| tokens.beats(b).as_secs_f64())
}

/// What the hand does and when, seconds from when it set off.
fn beats(act: &Do, tokens: &Tokens) -> Vec<(f64, Beat)> {
    let [fly, press, drag, letter] = paces(tokens);
    let rest = fly / 2.0;
    match act {
        Do::Press => vec![(fly, Beat::Keys), (fly + rest, Beat::Next)],
        Do::Click(_) | Do::Pick(_) => vec![
            (fly, Beat::Down),
            (fly + press, Beat::Up),
            (fly + press + rest, Beat::Next),
        ],
        Do::Rest(_) => vec![(fly + press + drag + rest, Beat::Next)],
        Do::Drag(..) => vec![
            (fly, Beat::Down),
            (fly + press + drag, Beat::Up),
            (fly + press + drag + rest, Beat::Next),
        ],
        Do::Out(_) => vec![
            (fly, Beat::Down),
            (fly + press + drag + fly, Beat::Drop),
            (fly + press + drag + fly + rest, Beat::Next),
        ],
        Do::Type(words) => {
            let at = |i: usize| rest + letter * i as f64;
            let mut out: Vec<(f64, Beat)> = words
                .chars()
                .enumerate()
                .map(|(i, c)| (at(i), Beat::Char(c)))
                .collect();
            out.push((at(words.len()) + rest, Beat::Next));
            out
        }
        Do::Key(..) => vec![(rest, Beat::Key), (fly, Beat::Next)],
    }
}
