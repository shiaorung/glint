//! The intro's decisions. Pure.
//!
//! The intro starts on the first frame drawn, so a slow start never eats its streak.
//! It doubles as the loading screen: the finished mark holds until the service's
//! first answer (or the longest hold), then goes as the greeting is written. Until
//! then input is taken and does nothing; after, any key or press skips the rest.
//!
//! The cue is played from the frame tick, which can be up to a frame late. The
//! motion's clock is held back by exactly that much, so the glint is always struck
//! on the sound.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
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
        intro_frames::frame(tokens, t, ready, self.reduced)
    }

    /// Whether a key or press would skip the intro now.
    pub fn intro_ready(&self, tokens: &Tokens, now: Timestamp) -> bool {
        self.intro.is_some() && self.intro_time(tokens, now).1.is_some()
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
            && now.saturating_since(start) >= intro_frames::cue_start(tokens, reduced)
        {
            intro.cued = Some(now);
            out.push(Cmd::Cue(cue::INTRO));
        }
        if self.intro_frame(tokens, now).done {
            self.intro = None;
        }
        out
    }

    /// `msg` during the intro. The service's first answer makes the app ready (and
    /// is taken as usual). A key or press skips the intro once the app is ready, and
    /// is taken either way, as are the rest of the keyboard, wheel and button, so
    /// nothing under the mark acts on them. Returns whether `msg` was taken.
    pub(super) fn intro_takes(&mut self, msg: &Msg, now: Timestamp, tokens: &Tokens) -> bool {
        match msg {
            Msg::Status(_) => {
                if let Some(intro) = &mut self.intro {
                    intro.ready.get_or_insert(now);
                }
                false
            }
            Msg::Press | Msg::Key(..) => {
                if self.intro_ready(tokens, now) {
                    self.intro = None;
                }
                true
            }
            Msg::Release
            | Msg::Context
            | Msg::Scroll(_)
            | Msg::Wheel(_)
            | Msg::Sideways(_)
            | Msg::Text(_) => true,
            _ => false,
        }
    }
}
