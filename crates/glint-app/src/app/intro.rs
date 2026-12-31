//! The intro's decisions. Pure.
//!
//! The intro starts on the first frame drawn, so a slow start never eats its streak.
//! It doubles as the loading screen: the finished mark holds until the service's
//! first answer (or the longest hold), then goes as the greeting is written. Any key
//! or press skips it at any time: it does nothing else, and what shows of the intro
//! fades out over the app, which takes input from then on.
//!
//! The cue is played from the frame tick, which can be up to a frame late. The
//! motion's clock is held back by exactly that much, so the glint is always struck
//! on the sound.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::{EasingName, Tokens};
use glint_ui::motions::{IntroFrame, intro_frames};

use super::{App, Cmd, Msg, cue};

/// The intro while it plays.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Intro {
    /// Its first frame (`None`: not drawn yet).
    pub start: Option<Timestamp>,
    /// When its cue was played.
    pub cued: Option<Timestamp>,
    /// When the app was ready: the service's first answer.
    pub ready: Option<Timestamp>,
    /// When it was skipped.
    pub skipped: Option<Timestamp>,
}

impl App {
    /// Plays the intro from the next frame (every launch).
    pub fn begin_intro(&mut self) {
        self.intro = Some(Intro::default());
    }

    /// Where the intro's motion is at `now`, and when (on the motion's clock) the app
    /// was ready, if it is: the service answered, or the longest hold is over.
    fn intro_time(&self, tokens: &Tokens, now: Timestamp) -> (Duration, Option<Duration>) {
        let Some(Intro {
            start: Some(start),
            cued,
            ready,
            skipped,
        }) = self.intro
        else {
            return (Duration::ZERO, None);
        };
        let cue_start = intro_frames::cue_start(tokens, self.reduced);
        let since = now.saturating_since(start);
        let (t, lag) = match cued {
            Some(c) => {
                let lag = c.saturating_since(start).saturating_sub(cue_start);
                (since.saturating_sub(lag), lag)
            }
            // Skipped before its cue, which never plays: the motion fades as it goes.
            None if skipped.is_some() => (since, Duration::ZERO),
            // Not cued yet: the motion waits at the cue's start for the tick that plays it.
            None => (since.min(cue_start), Duration::ZERO),
        };
        let cap = intro_frames::cap(tokens, self.reduced);
        let ready = ready
            .map(|r| r.saturating_since(start).saturating_sub(lag))
            .or((t >= cap).then_some(cap));
        (t, ready)
    }

    /// The intro at `now`: what the window draws ([`IntroFrame::DONE`] when none plays).
    pub fn intro_frame(&self, tokens: &Tokens, now: Timestamp) -> IntroFrame {
        if self.intro.is_none() {
            return IntroFrame::DONE;
        }
        let (t, ready) = self.intro_time(tokens, now);
        // On the first start the mark never goes to a greeting: the welcome comes
        // through it, and its glint flies on as the star that leads.
        let first = self.first_run.is_some();
        let mut frame = intro_frames::frame(tokens, t, ready.filter(|_| !first), self.reduced);
        let gone = self.intro.is_some_and(|i| i.skipped.is_some());
        if let Some(mark) = frame
            .mark
            .as_mut()
            .filter(|_| first && gone && !self.reduced)
        {
            mark.glint = 0.0;
        }
        frame
    }

    /// How much of the intro shows, 1 until it is skipped and then going to 0.
    pub fn intro_shown(&self, tokens: &Tokens, now: Timestamp) -> f64 {
        let Some(at) = self.intro.and_then(|i| i.skipped) else {
            return 1.0;
        };
        let length = tokens.beats(tokens.motion.intro.skip_beats).as_secs_f64();
        let gone = now.saturating_since(at).as_secs_f64() / length;
        1.0 - tokens.ease(EasingName::Even).ease(gone.min(1.0))
    }

    /// Once a frame: the intro starts on its first frame, plays its cue on time, and
    /// is dropped once it is over.
    pub(super) fn intro_tick(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let reduced = self.reduced;
        let Some(intro) = &mut self.intro else {
            return Vec::new();
        };
        let start = *intro.start.get_or_insert(now);
        let mut out = Vec::new();
        if intro.cued.is_none()
            && intro.skipped.is_none()
            && now.saturating_since(start) >= intro_frames::cue_start(tokens, reduced)
        {
            intro.cued = Some(now);
            out.push(Cmd::Cue(cue::INTRO));
        }
        // On the first start the welcome greets, once the mark is whole.
        if self.first_run.is_some() {
            let (t, ready) = self.intro_time(tokens, now);
            let whole = intro_frames::settled(tokens, reduced);
            if let Some(intro) = &mut self.intro
                && ready.is_some_and(|ready| t >= whole.max(ready))
            {
                intro.skipped.get_or_insert(now);
            }
        }
        if self.intro_frame(tokens, now).done || self.intro_shown(tokens, now) <= 0.0 {
            self.intro = None;
        }
        out
    }

    /// `msg` during the intro. The service's first answer makes the app ready (and
    /// is taken as usual). A key or press skips the intro and is taken, as are the rest
    /// of the keyboard, wheel and button until then, so nothing under the mark acts on
    /// them. Returns whether `msg` was taken.
    pub(super) fn intro_takes(&mut self, msg: &Msg, now: Timestamp) -> bool {
        let Some(intro) = (self.intro.as_mut()).filter(|i| i.skipped.is_none()) else {
            return false;
        };
        match msg {
            Msg::Status(_) => {
                intro.ready.get_or_insert(now);
                false
            }
            Msg::Press | Msg::Context | Msg::Key(..) => {
                // One made before its first frame was meant for something else.
                if intro.start.is_some() {
                    intro.skipped = Some(now);
                }
                true
            }
            Msg::Release | Msg::Scroll(_) | Msg::Wheel(_) | Msg::Sideways(_) | Msg::Text(_) => true,
            _ => false,
        }
    }
}
