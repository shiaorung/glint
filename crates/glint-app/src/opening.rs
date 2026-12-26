//! A clip opening: it stands at its start until its first picture is there and its
//! card has landed on the stage, so it never sets off unseen and jumps in part-way.
//! The first picture comes over the thumbnail, and while it is long in coming a ring
//! turns over it. One that never comes holds the sound back no longer than
//! `motion.card_to_player.wait_beats`.
//!
//! Pure: when it opened, when its picture came and the time come in.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;

/// When the card has landed on the stage, after it was pressed: its controls come
/// in then.
pub fn landing(tokens: &Tokens) -> Duration {
    tokens.beats(tokens.tiers.common.max_beats * 0.5)
}

/// Whether the clip opened `since` ago sets off, its first picture there or not.
pub fn sets_off(since: Duration, pictured: bool, tokens: &Tokens) -> bool {
    let longest = tokens.beats(tokens.motion.card_to_player.wait_beats);
    since >= longest || pictured && since >= landing(tokens)
}

/// How far a clip's first picture, there since `pictured`, has come over its
/// thumbnail at `now`, 0 to 1.
pub fn shown(pictured: Option<Timestamp>, now: Timestamp, tokens: &Tokens) -> f64 {
    pictured.map_or(0.0, |at| faded(now.saturating_since(at), tokens))
}

fn faded(since: Duration, tokens: &Tokens) -> f64 {
    let length = tokens.beats(tokens.motion.card_to_player.picture_beats);
    (since.as_secs_f64() / length.as_secs_f64().max(1e-6)).clamp(0.0, 1.0)
}

/// How much of the ring shows over a clip opened `since` ago whose picture has not
/// come, 0 to 1: nothing at first, as most come sooner, and gone as the clip sets
/// off without one.
pub fn ring(since: Duration, tokens: &Tokens) -> f64 {
    let k = &tokens.motion.card_to_player;
    let come = faded(since.saturating_sub(tokens.beats(k.ring_beats)), tokens);
    let left = faded(tokens.beats(k.wait_beats).saturating_sub(since), tokens);
    come.min(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_waits_for_its_picture_and_its_landing_and_never_for_long() {
        let tokens = Tokens::builtin();
        let ms = Duration::from_millis;
        let land = landing(&tokens);
        assert!(!sets_off(land / 2, true, &tokens), "still on its way");
        assert!(sets_off(land, true, &tokens));
        assert!(!sets_off(land * 2, false, &tokens), "nothing to show yet");
        let longest = tokens.beats(tokens.motion.card_to_player.wait_beats);
        assert!(sets_off(longest, false, &tokens), "its sound plays anyway");
        // The ring: not for a clip that comes soon, whole for a slow one, gone by
        // the end.
        assert_eq!(ring(land, &tokens), 0.0);
        assert_eq!(ring(longest / 2, &tokens), 1.0);
        assert_eq!(ring(longest, &tokens), 0.0);
        let almost = longest.saturating_sub(ms(10));
        assert!(ring(almost, &tokens) < 0.2, "it fades out");
    }
}
