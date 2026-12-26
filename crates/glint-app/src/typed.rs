//! What every text field of the app does with what is typed: a draft, and whether it
//! shows chosen (`fresh`), so the next key replaces it whole.

/// The most characters taken from the clipboard at once: longer than any name,
/// short enough that a page of text pasted by mistake costs nothing.
const PASTED_MOST: usize = 200;

/// `typed` goes after `text`, or in its place while it shows chosen. Whether there
/// was anything to put: keys that make no letter leave it as it is.
pub fn put(text: &mut String, fresh: &mut bool, typed: &str) -> bool {
    let printable = typed.chars().filter(|c| !c.is_control());
    if printable.clone().next().is_none() {
        return false;
    }
    if std::mem::take(fresh) {
        text.clear();
    }
    text.extend(printable);
    true
}

/// Backspace: the last letter goes, or all of it while it shows chosen.
pub fn back(text: &mut String, fresh: &mut bool) {
    if std::mem::take(fresh) {
        text.clear();
    } else {
        text.pop();
    }
}

/// Ctrl+Backspace: the last word goes, with the space after it, or all of it while
/// it shows chosen.
pub fn back_word(text: &mut String, fresh: &mut bool) {
    if std::mem::take(fresh) {
        text.clear();
        return;
    }
    let kept = text
        .trim_end()
        .trim_end_matches(|c: char| !c.is_whitespace());
    text.truncate(kept.len());
}

/// The clipboard's text as a field of one line takes it: its first line with
/// anything on it, without the space round it.
pub fn pasted(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or_default().chars().take(PASTED_MOST).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chosen_text_is_replaced_and_words_go_one_at_a_time() {
        let (mut text, mut fresh) = ("The clutch".to_owned(), true);
        assert!(!put(&mut text, &mut fresh, "\u{8}"), "no letter");
        assert!(fresh && text == "The clutch");
        assert!(put(&mut text, &mut fresh, "ace on dust"));
        assert_eq!((text.as_str(), fresh), ("ace on dust", false));
        back(&mut text, &mut fresh);
        assert_eq!(text, "ace on dus");
        for left in ["ace on ", "ace ", "", ""] {
            back_word(&mut text, &mut fresh);
            assert_eq!(text, left);
        }
        for clear in [back, back_word] {
            let (mut text, mut fresh) = ("The clutch".to_owned(), true);
            clear(&mut text, &mut fresh);
            assert_eq!((text.as_str(), fresh), ("", false));
        }
    }

    #[test]
    fn a_paste_is_one_line_and_never_a_page() {
        assert_eq!(pasted("\r\n  The clutch \r\nsecond line"), "The clutch");
        assert_eq!(pasted(" \n\t"), "");
        assert_eq!(pasted(&"é".repeat(5_000)).chars().count(), PASTED_MOST);
    }
}
