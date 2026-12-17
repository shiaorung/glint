//! The lean checks: two failure modes clippy cannot see, because each spans
//! files. Both are common in code written in a hurry.
//!
//! - **Copies:** a helper written again instead of shared. A run of [`RUN`] or more
//!   identical product lines found in two places is a copy. Their total may not grow
//!   past [`COPIED_LINES_BUDGET`], a ratchet: lower it when copies go.
//! - **Unused items:** a `pub` item whose name appears nowhere else in the workspace.
//!   rustc's dead-code lint cannot see these, because `pub` hides them.
//!
//! Product code is a crate's `src`, up to the file's first `#[cfg(test)]`. Uses are
//! counted everywhere: product, tests, examples and xtask.

use std::collections::HashMap;
use std::path::Path;

/// Identical lines, after trimming and skipping blanks, comments and lone brackets,
/// that make a copy.
pub(crate) const RUN: usize = 6;

/// Product lines inside copied runs, at most (2,465 before the lean pass, 1,972 after it
/// and the Clips redesign, 1,930 once one pair of sRGB transfer functions served all,
/// 1,898 once every item's kinds were matched in one place and the page drawn once,
/// 1,886 once the MP4 preset's seed went with it).
pub(crate) const COPIED_LINES_BUDGET: usize = 1838;

/// Public items allowed to go unused, each with its reason.
pub(crate) const UNUSED_ALLOWED: &[(&str, &str)] = &[];

/// One `.rs` file: its path relative to the workspace root, and its text.
pub(crate) type File = (String, String);

/// Every `.rs` file in `crates/` and `xtask/`, build folders skipped.
pub(crate) fn files(root: &Path) -> Vec<File> {
    let mut out = Vec::new();
    let mut stack = vec![root.join("crates"), root.join("xtask")];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            if let Ok(entries) = std::fs::read_dir(&path) {
                stack.extend(entries.flatten().map(|e| e.path()));
            }
        } else if path.extension().is_some_and(|e| e == "rs")
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            out.push((rel.to_string_lossy().replace('\\', "/"), text));
        }
    }
    out.sort();
    out
}

/// The product part of a file: empty for tests, examples and xtask, else the text
/// up to the first `#[cfg(test)]`.
fn product<'a>(file: &str, text: &'a str) -> &'a str {
    let in_src = file.starts_with("crates/") && file.contains("/src/");
    if !in_src {
        return "";
    }
    text.find("#[cfg(test)]").map_or(text, |at| &text[..at])
}

/// A line as copies compare it, or `None` if it never counts toward one.
fn normalized(line: &str) -> Option<&str> {
    let line = line.trim();
    let bracket = |c: char| "{}()[];,".contains(c);
    (!line.is_empty() && !line.starts_with("//") && !line.chars().all(bracket)).then_some(line)
}

/// One copied run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Copy {
    /// File, relative to the workspace root.
    pub file: String,
    /// First and last line of the run, 1-based.
    pub lines: (usize, usize),
    /// Counted lines in it.
    pub size: usize,
}

/// Every copied run in the product code, largest first.
pub(crate) fn copies(files: &[File]) -> Vec<Copy> {
    let rows: Vec<(&str, Vec<(usize, &str)>)> = files
        .iter()
        .map(|(file, text)| {
            let kept = product(file, text)
                .lines()
                .enumerate()
                .filter_map(|(n, line)| normalized(line).map(|l| (n + 1, l)))
                .collect();
            (file.as_str(), kept)
        })
        .collect();
    let mut seen: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for (f, (_, kept)) in rows.iter().enumerate() {
        for start in 0..kept.len().saturating_sub(RUN - 1) {
            let key: Vec<&str> = kept[start..start + RUN].iter().map(|(_, l)| *l).collect();
            seen.entry(key.join("\n")).or_default().push((f, start));
        }
    }
    let mut copied: Vec<Vec<bool>> = rows.iter().map(|(_, k)| vec![false; k.len()]).collect();
    for places in seen.values().filter(|p| p.len() > 1) {
        for &(f, start) in places {
            copied[f][start] = true;
        }
    }
    let mut out = Vec::new();
    for ((file, kept), starts) in rows.iter().zip(&copied) {
        // Windows starting on consecutive lines merge into one run.
        let mut first = None;
        for i in 0..=starts.len() {
            match (starts.get(i).copied().unwrap_or(false), first) {
                (true, None) => first = Some(i),
                (false, Some(f)) => {
                    let last = i - 1 + RUN - 1;
                    out.push(Copy {
                        file: (*file).to_owned(),
                        lines: (kept[f].0, kept[last].0),
                        size: last - f + 1,
                    });
                    first = None;
                }
                (true, Some(_)) | (false, None) => {}
            }
        }
    }
    out.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.file.cmp(&b.file)));
    out
}

/// The name a line declares as a `pub` item, if it does (`pub use` and `pub mod`
/// declare nothing here).
pub(crate) fn declared(line: &str) -> Option<&str> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let (first, rest) = words.split_first()?;
    if *first != "pub" && !first.starts_with("pub(") {
        return None;
    }
    // `const` is a qualifier before `fn` and a kind before a name.
    let mut after_const = false;
    for (i, word) in rest.iter().enumerate() {
        match *word {
            "async" | "unsafe" | "extern" | "\"C\"" => after_const = false,
            "const" => after_const = true,
            "fn" | "struct" | "enum" | "trait" | "type" | "static" => {
                return rest[i + 1..]
                    .iter()
                    .find(|w| **w != "mut")
                    .and_then(|w| ident(w));
            }
            _ if after_const => return ident(word),
            _ => return None,
        }
    }
    None
}

/// The identifier at the start of `text`, if one is there.
fn ident(text: &str) -> Option<&str> {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    (end > 0).then(|| &text[..end])
}

/// One unused item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unused {
    /// File, relative to the workspace root.
    pub file: String,
    /// 1-based line of its declaration.
    pub line: usize,
    /// Its name.
    pub name: String,
}

/// Every `pub` item in the product code whose name appears only where it is declared.
pub(crate) fn unused(files: &[File]) -> Vec<Unused> {
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for (_, text) in files {
        for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            if !word.is_empty() {
                *uses.entry(word).or_default() += 1;
            }
        }
    }
    let mut out = Vec::new();
    for (file, text) in files {
        for (n, line) in product(file, text).lines().enumerate() {
            let Some(name) = declared(line) else { continue };
            let allowed = UNUSED_ALLOWED.iter().any(|(a, _)| *a == name);
            if !allowed && uses.get(name).copied().unwrap_or(0) <= 1 {
                out.push(Unused {
                    file: file.clone(),
                    line: n + 1,
                    name: name.to_owned(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Copy, File, RUN, copies, declared, unused};

    fn file(name: &str, text: &str) -> File {
        (name.to_owned(), text.to_owned())
    }

    fn body(tag: &str) -> String {
        (0..RUN).map(|i| format!("let {tag}{i} = {i};\n")).collect()
    }

    #[test]
    fn a_run_in_two_files_is_a_copy_and_one_alone_is_not() {
        let same = body("a");
        let files = [
            file("crates/x/src/a.rs", &format!("fn f() {{\n{same}}}\n")),
            file("crates/y/src/b.rs", &format!("// note\n{same}")),
            file("crates/z/src/c.rs", &body("c")),
        ];
        let found = copies(&files);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(
            found[0],
            Copy {
                file: "crates/x/src/a.rs".to_owned(),
                lines: (2, 1 + RUN),
                size: RUN,
            }
        );
        assert_eq!(found[1].lines, (2, 1 + RUN));
    }

    #[test]
    fn tests_examples_and_brackets_never_make_a_copy() {
        let same = body("a");
        let in_tests = format!("#[cfg(test)]\nmod tests {{\n{same}}}\n");
        let brackets = "}\n".repeat(RUN * 2);
        let files = [
            file("crates/x/src/a.rs", &in_tests),
            file("crates/x/tests/t.rs", &same),
            file("crates/x/examples/e.rs", &same),
            file("crates/x/src/b.rs", &brackets),
            file("crates/x/src/c.rs", &brackets),
        ];
        assert!(copies(&files).is_empty());
    }

    #[test]
    fn declared_reads_every_kind_of_item_and_nothing_else() {
        let cases = [
            ("pub fn go(x: u8) {", Some("go")),
            ("pub(crate) struct Shape<T> {", Some("Shape")),
            ("pub enum Verdict {", Some("Verdict")),
            ("pub const fn half(x: f64) -> f64 {", Some("half")),
            ("pub const LIMIT: u32 = 3;", Some("LIMIT")),
            ("pub static NAMES: &[&str] = &[];", Some("NAMES")),
            ("pub static mut COUNT: u32 = 0;", Some("COUNT")),
            ("pub unsafe extern \"C\" fn hook() {", Some("hook")),
            ("pub(super) type Pair = (u8, u8);", Some("Pair")),
            ("pub trait Clock {", Some("Clock")),
            ("pub use crate::x::Y;", None),
            ("pub mod tests;", None),
            ("fn private() {", None),
            ("pub x: f64,", None),
        ];
        for (line, want) in cases {
            assert_eq!(declared(line), want, "{line}");
        }
    }

    #[test]
    fn an_item_named_anywhere_else_is_used() {
        let files = [
            file(
                "crates/x/src/a.rs",
                "pub fn lonely() {}\npub fn shared() {}\n",
            ),
            file("crates/x/tests/t.rs", "shared();\n"),
        ];
        let names: Vec<String> = unused(&files).into_iter().map(|u| u.name).collect();
        assert_eq!(names, ["lonely"]);
    }
}
