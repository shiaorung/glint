//! The welcome.

mod advised;
mod ask;
pub mod guide;
pub mod note;
pub mod practice;
pub mod stage;
pub mod steps;
pub mod walk;

use glint_ui::scene::Picture;
use glint_ui::world::{self, Game};

/// How many frames of the made-up games the pages before the guide show, and how many
/// lines each has.
const REEL: usize = 10;
const REEL_LINES: u32 = 144;
/// After them, the same frame plain, better and best: where, and how many lines.
const REEL_PLAIN: usize = REEL;
const PLAIN: [u32; 3] = [40, 90, 216];

/// The `i`th picture of the pages before the guide; `None` past the last.
pub(crate) fn picture(i: usize) -> Option<Picture> {
    if i < REEL {
        let game = Game::ALL[i % Game::ALL.len()];
        return Some(world::frame(game, 1.4 + i as f64 * 3.7, REEL_LINES));
    }
    let lines = PLAIN.get(i - REEL_PLAIN)?;
    Some(world::frame(Game::Emberline, 2.5, *lines))
}
