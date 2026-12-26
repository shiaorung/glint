//! Which keyframes a strip of pictures reads, and how large. Pure.

use glint_core::media::fitted;

/// How many times a strip's picture is read, each way: shrinking it the rest of the way
/// averages enough of the frame to look smooth.
const MORE: u32 = 4;

/// The size to read a `frame` at for a picture fitted within `fit`: never the whole of a
/// large one, of which a strip's picture shows one part in hundreds.
pub fn read_size(frame: (u32, u32), fit: (u32, u32)) -> (u32, u32) {
    let (w, h) = fitted(
        frame,
        (fit.0.saturating_mul(MORE), fit.1.saturating_mul(MORE)),
    );
    if (w, h) == frame {
        frame
    } else {
        // The decoders' own scalers take even sizes.
        (w.next_multiple_of(2), h.next_multiple_of(2))
    }
}

/// Which of `len` keyframes to read when at most `most` are wanted: all of them if
/// there are few enough, else `most` spread evenly from the first to the last, so a
/// strip covers the whole clip whatever its length (for Clips' hover scrub).
pub fn spread(len: usize, most: usize) -> Vec<usize> {
    if len <= most {
        return (0..len).collect();
    }
    match most {
        0 => Vec::new(),
        1 => vec![0],
        _ => (0..most).map(|i| i * (len - 1) / (most - 1)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::{read_size, spread};

    #[test]
    fn a_strip_s_pictures_are_read_near_the_size_they_show_at() {
        // A film's picture of a 1440p clip: 107 by 60, read at 0.4 MB, not 14.7.
        assert_eq!(read_size((2560, 1440), (240, 60)), (428, 240));
        assert_eq!(read_size((1080, 1920), (240, 60)), (136, 240));
        // A frame no larger than that is read as it is.
        assert_eq!(read_size((256, 144), (240, 60)), (256, 144));
        assert_eq!(read_size((321, 181), (321, 181)), (321, 181));
    }

    #[test]
    fn a_strip_covers_the_whole_clip_in_at_most_so_many_pictures() {
        assert_eq!(spread(5, 24), vec![0, 1, 2, 3, 4]);
        let many = spread(300, 24);
        assert_eq!(many.len(), 24);
        assert_eq!((many[0], many[23]), (0, 299));
        assert!(many.windows(2).all(|w| w[0] < w[1]), "{many:?}");
        assert_eq!(spread(25, 24).len(), 24);
        assert_eq!(spread(9, 1), vec![0]);
        assert!(spread(9, 0).is_empty());
    }
}
