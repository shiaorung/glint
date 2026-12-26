//! When an encoder keeps failing, Windows' software one takes over. Pure.
//!
//! An encoder that opens and then fails (a driver that takes no more frames, a card
//! that keeps resetting) is made again after each failure, and recording never gets
//! anywhere. After a few such failures in a row the software encoder records
//! instead, in H.264, until something says the hardware may work again: an
//! encoder setting changed, the buffers were let go after the last game, or a game
//! came an hour later. Going back sooner would empty the buffer each time.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::{Encode, EncoderChoice};
use glint_core::media::Codec;

/// Failures in a row before the software encoder takes over.
pub const FAILURES: u32 = 3;
/// An encoder that ran this long works: a failure after it is the first of a new row.
pub const WORKED: Duration = Duration::from_secs(60);
/// How long after the software encoder took over a game asks for the hardware again.
/// With the desktop captured between games the buffers are never let go, so without
/// this the software encoder would stay until Glint starts again.
pub const ASK_AGAIN: Duration = Duration::from_secs(3600);

/// The encoder's failures in a row, and whether the software one took over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fallback {
    failures: u32,
    started: Option<Timestamp>,
    /// When the software encoder took over, while it has.
    software: Option<Timestamp>,
    /// What the last capture was started with.
    ran_software: bool,
}

impl Fallback {
    /// An encoder opened at `now`.
    pub fn started(&mut self, now: Timestamp) {
        self.started = Some(now);
    }

    /// The encoder is recording at `now`: once it has for [`WORKED`], the row of
    /// failures before it is over.
    pub fn recording(&mut self, now: Timestamp) {
        let ran = self.started.map(|at| now.saturating_since(at));
        if ran.is_some_and(|ran| ran >= WORKED) {
            self.failures = 0;
        }
    }

    /// The encoder failed at `now`: whether the software one takes over with this.
    pub fn failed(&mut self, now: Timestamp) -> bool {
        self.recording(now);
        self.failures += 1;
        let over = self.software.is_none() && self.failures >= FAILURES;
        if over {
            self.software = Some(now);
        }
        over
    }

    /// The hardware is asked again from the next start.
    pub fn again(&mut self) {
        self.failures = 0;
        self.software = None;
    }

    /// Another game is captured from `now`: [`ASK_AGAIN`] after the software encoder
    /// took over, the hardware is asked again.
    pub fn next_game(&mut self, now: Timestamp) {
        let taken = self.software.map(|at| now.saturating_since(at));
        if taken.is_some_and(|taken| taken >= ASK_AGAIN) {
            self.again();
        }
    }

    /// Whether the next capture is started with another kind of encoder than the last,
    /// which empties the buffer.
    pub fn changes(&self) -> bool {
        self.software.is_some() != self.ran_software
    }

    /// Capture starts: `encode` as it is recorded with, and whether that is another
    /// kind of encoder than last time, whose pictures cannot share a file with what
    /// is buffered.
    pub fn start(&mut self, encode: &mut Encode) -> bool {
        self.started = None;
        let software = self.software.is_some();
        if software {
            encode.encoder = EncoderChoice::Software;
            encode.codec = Codec::H264;
        }
        std::mem::replace(&mut self.ran_software, software) != software
    }
}
