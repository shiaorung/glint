//! The welcome: what Glint is, a few questions, the settings recommended from them, the
//! save keys, the clips folder, starting with Windows, and the guide. Each step waits to
//! be done; all but those that set Glint up can be skipped. Pure.

use glint_core::clock::Timestamp;
use glint_core::config::{Config, ThemeName};
use glint_core::ipc::{LENT, Request};
use glint_core::tokens::{CubicBezier, EasingName, Tokens};
use glint_ui::motion::Tween;
use glint_ui::scene::Picture;
use glint_ui::welcome::Mark;

use super::{App, Cmd, FirstRun, Key, Mods, Msg, cue, system};
use crate::advice::{self, Answers, Change, Facts, Question, Topic};
use crate::settings::Section;
use crate::tour::stage::{self, Places};
use crate::tour::steps::{Chapter, STEPS, Setting};
use crate::tour::walk::{Goal, Star, Walk};
use crate::view::{Layout, Target};

/// Which of the welcome's steps are gone through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Way {
    /// All of them.
    #[default]
    Whole,
    /// Only those that set Glint up: the rest was skipped.
    Short,
    /// The reading and the questions, opened again from Settings.
    Again,
}

/// Where the welcome stands, beside its step.
#[derive(Clone, Debug)]
pub struct Tour {
    /// Which steps it has.
    pub(super) way: Way,
    /// The answers so far.
    pub answers: Answers,
    /// Which question is asked, by its place.
    pub question: usize,
    /// It is answered: when the next is asked.
    next: Option<Timestamp>,
    /// When it last did: a press on Next right after was meant for the one gone.
    itself: Option<Timestamp>,
    /// What is recommended from them.
    pub changes: Vec<Change>,
    /// The recommendations show as controls.
    pub editing: bool,
    /// The row the keyboard is on.
    pub row: usize,
    /// The keyboard has moved it, so it shows.
    pub keyed: bool,
    /// When the window under it last came or went: it was over, or opened again.
    pub turned: Option<Timestamp>,
    /// The guide, once it has begun.
    pub walk: Option<Box<Walk>>,
    /// The star that leads through all of it, and when it first came.
    pub star: Star,
    /// When the star first came.
    pub came: Timestamp,
    /// Frames of the made-up games, for the pages before the guide.
    pub reel: Vec<Picture>,
    /// The window's size, px, as last known.
    pub size: (f64, f64),
    /// Which scene's colors the lights are in, on their way from the last's.
    pub scene: Tween,
    /// How far the lights are dimmed, for the copy to be read over them.
    pub dimmed: Tween,
    /// How far they are in the light of the theme worn.
    pub themed: Tween,
    /// How many questions the ring says are answered.
    pub ring: Tween,
    /// When the save keys were last asked for.
    lent: Option<Timestamp>,
}

impl Tour {
    /// It from its start, over `config`.
    pub fn new(config: &Config) -> Self {
        let rest = Tween::rest(0.0, CubicBezier([0.0, 0.0, 1.0, 1.0]));
        Self {
            way: Way::default(),
            answers: Answers::from(config),
            question: 0,
            next: None,
            itself: None,
            changes: Vec::new(),
            editing: false,
            row: 0,
            keyed: false,
            turned: None,
            walk: None,
            star: Star::default(),
            came: Timestamp::ZERO,
            reel: Vec::new(),
            size: (0.0, 0.0),
            scene: rest,
            dimmed: rest,
            themed: rest,
            ring: rest,
            lent: None,
        }
    }

    /// The question asked.
    pub(crate) fn asked(&self) -> Question {
        Question::ALL[self.question.min(Question::ALL.len() - 1)]
    }

    /// Whether the question asked is answered, and the next is on its way.
    pub(crate) fn answered(&self) -> bool {
        self.next.is_some()
    }

    /// Whether the guide is at its last scene.
    pub(crate) fn at_end(&self) -> bool {
        let at = self.walk.as_ref().map(|w| w.step().setting);
        at == Some(Setting::End)
    }

    /// The theme worn while the guide shows: its copy's.
    pub(super) fn wears(&self) -> Option<ThemeName> {
        let walk = self.walk.as_ref()?;
        Some(walk.practice.app.config.look.theme)
    }

    /// Whether anything of it moves on its own at `now`, past the lights.
    fn moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        let tweens = [&self.scene, &self.dimmed, &self.themed, &self.ring];
        tweens.iter().any(|t| !t.is_done(now))
            || self.next.is_some()
            || self.star.along(now, tokens) < 1.0
            || self.walk.as_ref().is_some_and(|w| w.moving(now, tokens))
    }
}

/// A page's last words are there this long after it comes, beats.
const PAGE_BEATS: f64 = 6.5;

impl App {
    /// The welcome's steps, in order. Starting with Windows is offered where Windows
    /// says that Glint does not.
    pub(crate) fn steps(&self) -> Vec<FirstRun> {
        let way = self.tour.way;
        let offered =
            self.first_run == Some(FirstRun::Startup) || self.system.startup == Some(false);
        [
            (FirstRun::Hello, way != Way::Short),
            (FirstRun::Ask, way != Way::Short),
            (FirstRun::Advice, way != Way::Short),
            (FirstRun::Hotkey, way != Way::Again),
            (FirstRun::Folder, way != Way::Again),
            (FirstRun::Startup, way != Way::Again && offered),
            (FirstRun::Guide, way != Way::Short),
        ]
        .into_iter()
        .filter_map(|(step, on)| on.then_some(step))
        .collect()
    }

    /// The step the next start goes on with: none while it is only read again.
    pub fn welcome_left(&self) -> Option<FirstRun> {
        self.first_run.filter(|_| self.tour.way != Way::Again)
    }

    /// How much of the window under the welcome shows, 0 to 1: its lights leave it as
    /// the welcome ends, once what is on them has gone, and cover it as it is opened
    /// again.
    pub(crate) fn content_shown(&self, tokens: &Tokens, now: Timestamp) -> f64 {
        let covers = self.first_run.is_some();
        let along = self.tour.turned.map_or(1.0, |at| {
            let length = tokens
                .beats(tokens.tour.cover_beats)
                .as_secs_f64()
                .max(1e-6);
            let wait = if covers { 0.0 } else { length / 2.0 };
            let t = (now.saturating_since(at).as_secs_f64() - wait) / length;
            tokens.ease(EasingName::InOut).ease(t.clamp(0.0, 1.0))
        });
        if covers { 1.0 - along } else { along }
    }

    /// Whether the welcome's lights cover the whole window: it is in the night's
    /// colors.
    pub fn covered(&self, tokens: &Tokens, now: Timestamp) -> bool {
        self.content_shown(tokens, now) <= 0.0
    }

    /// Whether anything of the welcome moves, past its lights.
    pub(super) fn welcome_moving(&self, tokens: &Tokens, now: Timestamp) -> bool {
        // The last word of a page comes this long after it.
        let page = tokens.beats(PAGE_BEATS);
        let turn = tokens.beats(1.5 * tokens.tour.cover_beats);
        let since = |at: Timestamp| now.saturating_since(at);
        self.tour.turned.is_some_and(|at| since(at) < turn)
            || self.first_run.is_some()
                && (since(self.step_at) < page
                    || self.tour.moving(now, tokens)
                    || self.first_run == Some(FirstRun::Hello) && self.ambient())
    }

    /// Whether the save keys were chosen in it, and it has gone on.
    pub(super) fn past_keys(&self) -> bool {
        let keys = |s: &FirstRun| *s == FirstRun::Hotkey;
        let steps = self.steps();
        let after = steps.iter().skip_while(|s| !keys(s)).skip(1);
        after.copied().any(|s| Some(s) == self.first_run)
    }

    /// The welcome is at `step`, or over.
    fn step_to(&mut self, step: Option<FirstRun>, now: Timestamp) -> Vec<Cmd> {
        self.first_run = step;
        self.step_at = now;
        (self.tour.row, self.tour.keyed, self.tour.editing) = (0, false, false);
        self.tour.next = None;
        self.advise();
        if step.is_some() {
            return Vec::new();
        }
        self.tour.turned = Some(now);
        let mut out = vec![Cmd::FirstRunDone];
        // A look chosen by hand in the guide is kept.
        let look = self.tour.walk.as_ref().and_then(|w| w.chosen.clone());
        if let Some(look) = look.filter(|l| *l != self.config.look) {
            self.config.look = look.clone();
            out.extend(system::write(vec![Section::Look(look)], cue::CONFIRM));
        }
        out
    }

    /// The welcome goes on to its next question or step, or is over.
    pub(super) fn step_on(&mut self, now: Timestamp) -> Vec<Cmd> {
        if self.first_run == Some(FirstRun::Ask) && self.tour.question + 1 < Question::ALL.len() {
            return self.ask(self.tour.question + 1, now);
        }
        let steps = self.steps().into_iter();
        let next = steps.skip_while(|s| Some(*s) != self.first_run).nth(1);
        if next == Some(FirstRun::Ask) {
            self.tour.question = 0;
        }
        self.step_to(next, now)
    }

    /// The `question`th question is asked.
    fn ask(&mut self, question: usize, now: Timestamp) -> Vec<Cmd> {
        self.tour.question = question;
        self.step_to(Some(FirstRun::Ask), now)
    }

    /// Back to the question, the scene or the step before.
    fn step_back(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let at = self.tour.walk.as_ref().map_or(0, |w| w.at);
        let mut out = vec![Cmd::Cue(cue::SELECT)];
        if self.first_run == Some(FirstRun::Guide) && at > 0 {
            out.extend(self.guide_to(at - 1, now, tokens));
            return out;
        }
        if self.first_run == Some(FirstRun::Ask) && self.tour.question > 0 {
            out.extend(self.ask(self.tour.question - 1, now));
            return out;
        }
        let steps = self.steps();
        let place = steps.iter().position(|s| Some(*s) == self.first_run);
        let Some(before) = place.and_then(|i| steps.get(i.checked_sub(1)?)) else {
            return Vec::new();
        };
        if *before == FirstRun::Ask {
            self.tour.question = Question::ALL.len() - 1;
        }
        out.extend(self.step_to(Some(*before), now));
        out
    }

    /// The guide goes to its step `at`, or past its last: it is over.
    fn guide_to(&mut self, at: usize, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        match self.tour.walk.as_deref_mut().filter(|_| at < STEPS.len()) {
            Some(walk) => {
                walk.go(at, now, tokens);
                Vec::new()
            }
            None => self.step_on(now),
        }
    }

    /// Asked to go on in the guide: the star does what is to be tried, or the next step
    /// comes.
    fn guide_on(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let Some(walk) = self.tour.walk.as_deref_mut() else {
            return self.step_on(now);
        };
        let next = walk.ask(now, tokens).then_some(walk.at + 1);
        let mut out = vec![Cmd::Cue(cue::SELECT)];
        out.extend(next.map_or_else(Vec::new, |at| self.guide_to(at, now, tokens)));
        out
    }

    /// Once a frame while the welcome shows, and while its lights leave.
    pub(super) fn welcome_frame(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let Some(step) = self.first_run else {
            if self.tour.turned.is_some() && self.content_shown(tokens, now) >= 1.0 {
                (self.tour.walk, self.tour.reel) = (None, Vec::new());
            }
            return Vec::new();
        };
        if self.intro.is_some_and(|i| i.skipped.is_none()) {
            // Its first scene waits for the intro, whose mark lends it its star.
            let glint = Mark::intro(&tokens.motion.intro, self.tour.size).glint;
            self.tour.star = Star::resting(glint);
            self.step_at = now;
            return Vec::new();
        }
        let mut out = Vec::new();
        if matches!(step, FirstRun::Hello | FirstRun::Ask) {
            // One a frame, so the window never waits for them.
            self.tour
                .reel
                .extend(crate::tour::picture(self.tour.reel.len()));
        }
        if self.tour.next.is_some_and(|at| now >= at) {
            out.extend(self.step_on(now));
            self.tour.itself = Some(now);
        }
        if step == FirstRun::Guide && self.tour.walk.is_none() {
            self.tour.walk = Some(Box::new(Walk::new(self, now, tokens)));
        }
        out.extend(self.lead(now, tokens));
        self.light(now, tokens);
        out.extend(self.borrow_keys(now));
        out
    }

    /// While the guide waits for the save keys the service lends them to this window,
    /// asked again every second.
    pub(super) fn borrow_keys(&mut self, now: Timestamp) -> Vec<Cmd> {
        let walk = self.tour.walk.as_ref();
        let waits = self.first_run == Some(FirstRun::Guide) && walk.is_some_and(|w| w.waits());
        let due = |at: Timestamp| now.saturating_since(at) >= LENT / 3;
        if !waits || !self.focused || !self.connected || !self.tour.lent.is_none_or(due) {
            return Vec::new();
        }
        self.tour.lent = Some(now);
        vec![Cmd::Ask(Request::LendKeys)]
    }

    /// The star goes where the page or the guide leads.
    fn lead(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let size = self.tour.size;
        let mut star = self.tour.star;
        let first = star.is_nowhere();
        let walk = self.tour.walk.as_deref_mut();
        let mut out = Vec::new();
        let mut on = None;
        if let Some(walk) = walk.filter(|_| self.first_run == Some(FirstRun::Guide)) {
            let places = Places::new(size, tokens);
            let played = walk.frame(&mut star, &places, now, tokens);
            out.extend(played.cues.into_iter().map(Cmd::Cue));
            on = played.on.then_some(walk.at + 1);
        } else if let Some(step) = self.first_run {
            let goal = Goal::Page(step, self.tour.question, self.tour.answered());
            let to = stage::star_place(self, size, tokens);
            star.lead(goal, to, self.reduced, now, tokens);
        }
        self.tour.star = star;
        if first {
            self.tour.came = now;
        }
        if let Some(at) = on {
            out.extend(self.guide_to(at, now, tokens));
        }
        out
    }

    /// The lights take the colors of the scene shown.
    fn light(&mut self, now: Timestamp, tokens: &Tokens) {
        let questions = Question::ALL.len() as f64;
        let given = self.tour.question as f64 + f64::from(u8::from(self.tour.answered()));
        let walk = self.tour.walk.as_deref();
        let step = walk.map(|w| w.step());
        let chapter = step.map_or(0, |s| {
            Chapter::ALL
                .iter()
                .position(|c| *c == s.chapter)
                .unwrap_or(0)
        });
        let scene = match self.first_run {
            Some(FirstRun::Hello) | None => 0.0,
            Some(FirstRun::Ask) => 1.0 + given / questions,
            Some(FirstRun::Advice) => 2.0,
            Some(FirstRun::Hotkey) => 3.0,
            Some(FirstRun::Folder) => 3.4,
            Some(FirstRun::Startup) => 3.8,
            Some(FirstRun::Guide) => 5.0 + chapter as f64,
        };
        let apart = walk.is_some_and(|w| now < w.began);
        let behind = step.is_some_and(|s| s.setting != Setting::End) && !apart;
        let themed = step.is_some_and(|s| s.chapter == Chapter::System)
            && self.tour.wears().is_some_and(|t| t != ThemeName::default());
        let curve = tokens.ease(EasingName::InOut);
        let length = if self.reduced {
            std::time::Duration::ZERO
        } else {
            tokens.beats(tokens.tiers.rare.max_beats)
        };
        let there = |on: bool| f64::from(u8::from(on));
        let asked = self.first_run == Some(FirstRun::Ask);
        let ring = if asked {
            given
        } else {
            self.tour.ring.target()
        };
        for (tween, to) in [
            (&mut self.tour.scene, scene),
            (&mut self.tour.dimmed, there(behind)),
            (&mut self.tour.themed, there(themed)),
            (&mut self.tour.ring, ring),
        ] {
            if (tween.target() - to).abs() > 0.0 {
                tween.go(now, to, length, curve);
            }
        }
    }

    /// What is done in the app the guide is tried in goes to it: what that asks for, and
    /// whether the message was all its own.
    pub(super) fn guide_hears(
        &mut self,
        msg: &Msg,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> (Vec<Cmd>, bool) {
        self.tour.size = layout.size;
        let page = layout.welcome.as_ref();
        let Some(page) = page.filter(|_| self.first_run == Some(FirstRun::Guide)) else {
            return (Vec::new(), false);
        };
        let Some(mut walk) = self.tour.walk.take() else {
            return (Vec::new(), false);
        };
        walk.practice.app.maximized = self.maximized;
        let (cues, taken) = self.pass_on(&mut walk, msg, page, now, layout, tokens);
        let mut out: Vec<Cmd> = cues.into_iter().map(Cmd::Cue).collect();
        // What it asks of its window is asked of this one. Being moved, it is told of no
        // release.
        walk.inside &= !walk.practice.window.contains(&Cmd::DragWindow);
        out.append(&mut walk.practice.window);
        self.tour.walk = Some(walk);
        (out, taken)
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "every other message is the window's own"
    )]
    fn pass_on(
        &self,
        walk: &mut Walk,
        msg: &Msg,
        page: &stage::WelcomeLayout,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> (Vec<&'static str>, bool) {
        let places = &page.places;
        let over = |x, y| layout.hit(x, y) == Target::Practice;
        let (x, y) = self.pointer;
        match *msg {
            Msg::Pointer(x, y) => {
                let told = if walk.inside || over(x, y) {
                    Msg::Pointer(x, y)
                } else {
                    Msg::PointerLeft
                };
                (walk.tell(told, now, tokens), false)
            }
            Msg::PointerLeft | Msg::Held(_) => (walk.tell(msg.clone(), now, tokens), false),
            Msg::Press if over(x, y) => {
                walk.inside = true;
                (walk.tell(Msg::Press, now, tokens), true)
            }
            Msg::Release if walk.inside => {
                walk.inside = false;
                let c = places.chat;
                let on = x >= c.x && x < c.x + c.w && y >= c.y && y < c.y + c.h;
                let sent = walk.drop(on, now);
                let mut cues = walk.tell(Msg::Release, now, tokens);
                cues.extend(sent.then_some(cue::CONFIRM));
                (cues, true)
            }
            Msg::Context | Msg::Scroll(_) | Msg::Wheel(_) | Msg::Sideways(_) if over(x, y) => {
                (walk.tell(msg.clone(), now, tokens), true)
            }
            Msg::Text(_) if walk.practice.writing() => (walk.tell(msg.clone(), now, tokens), true),
            Msg::Key(key, mods) if now >= walk.began && self.passes_key(walk, key, mods) => {
                (walk.tell(msg.clone(), now, tokens), true)
            }
            _ => (Vec::new(), false),
        }
    }

    /// Whether the key is that app's: every one while words are typed or something is
    /// open there, else those the guide has no use for.
    fn passes_key(&self, walk: &Walk, key: Key, mods: Mods) -> bool {
        let step = walk.step();
        if !step.setting.in_app() || walk.practice.closed.is_some() {
            return false;
        }
        let guide = match key {
            Key::Enter | Key::Escape => true,
            // They turn a page where there is nothing to do with them.
            Key::Left | Key::Right => step.acts.is_empty(),
            _ => false,
        };
        let opened = walk.practice.covered() && (key != Key::Enter || walk.practice.writing());
        opened || !guide && !(mods.alt && self.is_save(key, mods))
    }

    /// Whether these are the save keys.
    fn is_save(&self, key: Key, mods: Mods) -> bool {
        Self::as_hotkey(key, mods).is_some_and(|k| k == self.hotkey)
    }

    /// The save keys, pressed in the guide: where it waits for them they are heard.
    fn guide_press(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let walk = self.tour.walk.as_mut().filter(|w| w.waits());
        let cues = walk.map(|w| w.press(now, tokens)).unwrap_or_default();
        cues.into_iter().map(Cmd::Cue).collect()
    }

    /// The step is done, with `heard` where another follows.
    fn done(&mut self, heard: &'static str, now: Timestamp) -> Vec<Cmd> {
        let mut out = self.step_on(now);
        if self.first_run.is_some() {
            out.push(Cmd::Cue(heard));
        }
        out
    }

    /// The questions are passed over with what is recommended from them, or the guide;
    /// on the first page, all that is only read or asked: what is left sets Glint up.
    fn skip(&mut self, now: Timestamp) -> Vec<Cmd> {
        match self.first_run {
            Some(FirstRun::Ask | FirstRun::Advice) => {
                self.first_run = Some(FirstRun::Advice);
                self.step_on(now)
            }
            Some(FirstRun::Hello) if self.tour.way != Way::Again => {
                self.tour.way = Way::Short;
                self.step_to(Some(FirstRun::Hotkey), now)
            }
            _ => self.step_to(None, now),
        }
    }

    /// The recommendations, while they are what shows and are not being changed.
    pub(super) fn advise(&mut self) {
        if self.first_run == Some(FirstRun::Advice) && !self.tour.editing {
            let facts = Facts::of(&self.pc, self.status.as_ref());
            self.tour.changes = advice::recommend(&self.config, &facts, self.tour.answers);
        }
    }

    /// The recommendations are taken as they show.
    fn proceed(&mut self, now: Timestamp) -> Vec<Cmd> {
        let sections = advice::make(&mut self.config, &self.tour.changes);
        self.studio.config_height = self.config.encode.height;
        let mut out = system::write(sections, cue::CONFIRM);
        out.extend(self.step_on(now));
        out
    }

    /// The step shown is done, or refused.
    pub(super) fn confirm_step(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let just = tokens.beats(tokens.tour.fly_beats);
        if (self.tour.itself).is_some_and(|at| now.saturating_since(at) < just) {
            return Vec::new();
        }
        match self.first_run {
            Some(FirstRun::Hotkey) => self.confirm_hotkey(now),
            Some(FirstRun::Folder) => self.done(cue::CONFIRM, now),
            Some(FirstRun::Advice) => self.proceed(now),
            Some(FirstRun::Hello | FirstRun::Ask) => self.done(cue::SELECT, now),
            Some(FirstRun::Startup) => self.step_on(now),
            Some(FirstRun::Guide) => self.guide_on(now, tokens),
            None => Vec::new(),
        }
    }

    /// What one of the welcome's own controls does, or `None` when `target` is not one.
    pub(super) fn welcome_target(
        &mut self,
        target: Target,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        match target {
            Target::Confirm => return Some(self.confirm_step(now, tokens)),
            Target::Back => return Some(self.step_back(now, tokens)),
            Target::Press => return Some(self.guide_press(now, tokens)),
            Target::Chapter(chapter) => {
                self.guide_to(chapter.first(), now, tokens);
            }
            Target::Skip => return Some(self.skip(now)),
            Target::Edit => self.tour.editing = !self.tour.editing,
            Target::Answer(question, i) => {
                self.tour.answers.choose(question, i);
                self.tour.keyed = false;
                self.tour.next = Some(now + tokens.beats(tokens.tour.fly_beats));
            }
            Target::Become(topic, i) => self.become_nth(topic, i),
            Target::Guide => {
                let size = self.tour.size;
                self.tour = Tour::new(&self.config);
                (self.tour.way, self.tour.turned) = (Way::Again, Some(now));
                self.tour.size = size;
                // Its words wait for the lights to be there.
                self.step_to(
                    Some(FirstRun::Hello),
                    now + tokens.beats(tokens.tour.cover_beats),
                );
                return Some(vec![Cmd::LookAtPc, Cmd::Cue(cue::SELECT)]);
            }
            _ => return None,
        }
        Some(vec![Cmd::Cue(cue::SELECT)])
    }

    /// The `i`th of what `topic` is offered at is what it will become.
    fn become_nth(&mut self, topic: Topic, i: usize) {
        let change = self.tour.changes.iter_mut().find(|c| c.topic == topic);
        if let Some(change) = change {
            change.to = change.options.get(i).copied().unwrap_or(change.to);
        }
    }

    /// The rows of choices shown: how many answers each has, and which is chosen.
    fn choices(&self) -> Vec<(usize, usize)> {
        match self.first_run {
            Some(FirstRun::Ask) => {
                let q = self.tour.asked();
                vec![(q.words().len(), self.tour.answers.chosen(q))]
            }
            Some(FirstRun::Advice) if self.tour.editing => {
                let changes = self.tour.changes.iter();
                changes.map(|c| (c.options.len(), c.chosen())).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The `i`th choice of row `row` is taken, and stays to be looked at.
    fn take_choice(&mut self, row: usize, i: usize) -> Vec<Cmd> {
        if self.first_run == Some(FirstRun::Ask) {
            let asked = self.tour.asked();
            self.tour.answers.choose(asked, i);
        } else if let Some(topic) = self.tour.changes.get(row).map(|c| c.topic) {
            self.become_nth(topic, i);
        }
        vec![Cmd::Cue(cue::SELECT)]
    }

    /// A key while the welcome shows: Enter does the step, Escape skips what is only
    /// read, and the arrows walk its choices.
    pub(super) fn welcome_key(
        &mut self,
        step: FirstRun,
        key: Key,
        mods: Mods,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        match (step, key) {
            (FirstRun::Hotkey, Key::Enter) if self.save_keys_taken() => {
                vec![Cmd::Cue(cue::FAILED)]
            }
            (_, Key::Enter) => self.confirm_step(now, tokens),
            (FirstRun::Guide, _) if self.is_save(key, mods) => self.guide_press(now, tokens),
            (FirstRun::Guide, Key::Left) => self.step_back(now, tokens),
            (FirstRun::Guide, Key::Right) => self.guide_on(now, tokens),
            (FirstRun::Hotkey, _) => match Self::as_hotkey(key, mods) {
                Some(text) => {
                    self.hotkey = text;
                    vec![Cmd::Cue(cue::SELECT)]
                }
                None => Vec::new(),
            },
            (FirstRun::Folder, Key::Letter('O')) if mods.ctrl => vec![Cmd::PickFolder],
            (FirstRun::Startup, Key::Space) => self.activate(Target::Startup, now, layout, tokens),
            (FirstRun::Folder | FirstRun::Startup, _) => Vec::new(),
            (_, Key::Escape) => self.skip(now),
            (FirstRun::Advice, Key::Letter('E')) if !self.tour.changes.is_empty() => self
                .welcome_target(Target::Edit, now, tokens)
                .unwrap_or_default(),
            (_, Key::Up | Key::Down | Key::Left | Key::Right | Key::Tab) => {
                self.walk_choices(key, mods)
            }
            _ => Vec::new(),
        }
    }

    /// Up, Down and Tab go to another row of choices, Left and Right to the next
    /// answer; the first key shows where the keyboard is.
    fn walk_choices(&mut self, key: Key, mods: Mods) -> Vec<Cmd> {
        let rows = self.choices();
        let Some(&(answers, chosen)) = rows.get(self.tour.row) else {
            return Vec::new();
        };
        let shown = std::mem::replace(&mut self.tour.keyed, true);
        let row = self.tour.row;
        let to = match key {
            Key::Left => chosen.checked_sub(1),
            Key::Right => Some(chosen + 1).filter(|i| *i < answers),
            _ if !shown => return Vec::new(),
            Key::Up => {
                self.tour.row = row.saturating_sub(1);
                return Vec::new();
            }
            Key::Tab if mods.shift => {
                self.tour.row = (row + rows.len() - 1) % rows.len();
                return Vec::new();
            }
            Key::Tab => {
                self.tour.row = (row + 1) % rows.len();
                return Vec::new();
            }
            _ => {
                self.tour.row = (row + 1).min(rows.len() - 1);
                return Vec::new();
            }
        };
        to.map(|i| self.take_choice(row, i)).unwrap_or_default()
    }
}
