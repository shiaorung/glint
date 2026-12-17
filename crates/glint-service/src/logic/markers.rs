//! Where a save's markers land, pure.
//!
//! A save across a game switch is a clip per game, and the break between two games
//! is in neither clip. A marker placed in that break, or after the newest frame the
//! buffer held, would otherwise land in no clip at all.

use std::ops::Range;
use std::time::Duration;

use glint_core::clock::Timestamp;

/// Each part's markers, in ms from its first frame. `parts` are a save's clips,
/// oldest first, each from its first frame to the end of its last, on the clock
/// the markers were placed on; `frame` is one frame's time.
///
/// - A marker inside a part's frames is that part's, where it was placed.
/// - One in the break between two parts, or after the newest frame up to the
///   press, goes to the part it is nearer: on the earlier part's last frame or on
///   the later part's first. A tie goes to the earlier part, since a marker marks
///   what has just happened.
/// - One before the first frame, or after the press, is in no clip.
pub fn place(
    parts: &[Range<Timestamp>],
    frame: Duration,
    pressed: Timestamp,
    markers: &[Timestamp],
) -> Vec<Vec<u64>> {
    let mut placed = vec![Vec::new(); parts.len()];
    for &marker in markers.iter().filter(|m| **m <= pressed) {
        let Some((part, at)) = nearest(parts, frame, marker) else {
            continue;
        };
        let offset = at.saturating_since(parts[part].start).as_millis();
        placed[part].push(u64::try_from(offset).unwrap_or(u64::MAX));
    }
    placed
}

/// The part `marker` belongs to, and where in it.
fn nearest(
    parts: &[Range<Timestamp>],
    frame: Duration,
    marker: Timestamp,
) -> Option<(usize, Timestamp)> {
    let last_frame = |part: &Range<Timestamp>| {
        let nanos = u64::try_from(frame.as_nanos()).unwrap_or(u64::MAX);
        Timestamp::from_nanos(part.end.as_nanos().saturating_sub(nanos)).max(part.start)
    };
    if marker < parts.first()?.start {
        return None;
    }
    for (i, part) in parts.iter().enumerate() {
        if marker >= part.end {
            continue;
        }
        if marker >= part.start {
            return Some((i, marker));
        }
        // In the break after the part before (the first part starts at or before
        // the marker, so there is one).
        let before = &parts[i - 1];
        let nearer_before =
            marker.saturating_since(before.end) <= part.start.saturating_since(marker);
        return Some(if nearer_before {
            (i - 1, last_frame(before))
        } else {
            (i, part.start)
        });
    }
    let newest = parts.len() - 1;
    Some((newest, last_frame(&parts[newest])))
}

#[cfg(test)]
mod tests {
    use super::place;
    use glint_core::clock::Timestamp;
    use std::ops::Range;
    use std::time::Duration;

    const FRAME: Duration = Duration::from_millis(100);

    fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    /// One plays from 1 s to 2 s, then a break, then Two from 3 s to 4 s; the save
    /// was pressed at 4.5 s.
    fn placed(markers: &[u64]) -> Vec<Vec<u64>> {
        let two_games = [at(1000)..at(2000), at(3000)..at(4000)];
        let markers: Vec<Timestamp> = markers.iter().map(|ms| at(*ms)).collect();
        place(&two_games, FRAME, at(4500), &markers)
    }

    #[test]
    fn a_marker_in_a_game_s_frames_stays_where_it_was_placed() {
        assert_eq!(placed(&[1250, 3400]), [vec![250], vec![400]]);
    }

    /// 2.2 s is nearer One's end, so it is on One's last frame; 2.8 s is nearer
    /// Two's first frame; 2.5 s is as near both, and goes to One.
    #[test]
    fn a_marker_in_the_break_goes_to_the_nearer_game() {
        assert_eq!(placed(&[2200, 2500, 2800]), [vec![900, 900], vec![0]]);
    }

    /// After the newest frame and up to the press: on the newest frame. Before the
    /// first frame, or after the press: in no clip.
    #[test]
    fn a_marker_after_the_newest_frame_is_on_it_and_one_outside_the_save_in_none() {
        assert_eq!(placed(&[500, 4200, 4600]), [vec![], vec![900]]);
        let one: [Range<Timestamp>; 1] = [at(1000)..at(2000)];
        assert_eq!(place(&one, FRAME, at(2500), &[at(2300)]), [vec![900]]);
        assert!(place(&[], FRAME, at(2500), &[at(2300)]).is_empty());
    }
}
