//! Which keyframes a strip of pictures reads. Pure.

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
    use super::spread;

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
