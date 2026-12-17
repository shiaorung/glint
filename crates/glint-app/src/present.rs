//! Whether a redraw reaches the GPU.
//!
//! The shell keeps the scene it presented last. A redraw whose scene equals it, with
//! nothing animating, changes nothing on screen and is not drawn. A video frame is
//! the exception: the player hands each new frame under the same picture key, so a
//! scene that names it stays equal while its pixels are new.

use glint_ui::scene::Scene;

/// Whether the frame presented last, `shown`, still stands for `scene`: the two are
/// equal, nothing is animating, and no new video frame was handed under a picture
/// key since (`new_video`).
pub fn stands(shown: Option<&Scene>, scene: &Scene, animating: bool, new_video: bool) -> bool {
    !animating && !new_video && shown == Some(scene)
}
