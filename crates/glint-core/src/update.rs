//! The update check and an update, as decisions: whether to ask, what to ask, whether
//! the answer is newer than this build, and what its maker has to have sealed for it to
//! be taken. The requests themselves (HTTPS GETs to GitHub Releases, no identifiers) are
//! the app shell's.
//!
//! A build names its releases with `GLINT_RELEASES=owner/repo` at compile time; a
//! build without one never asks. With one, the check is on by default (the config's
//! `system.update_check`) and is answered at most once a day.

use serde::{Deserialize, Serialize};

/// Seconds between two requests.
pub const EVERY_S: u64 = 24 * 60 * 60;

/// What the check remembers between runs (`update.json`, a cache: when it is missing
/// or from another version, the next check simply asks again).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// [`STATE_VERSION`].
    pub version: u32,
    /// When GitHub last answered a request, Unix seconds.
    pub checked: u64,
    /// The newest release's tag it gave, like `v0.9.0` (empty: none known).
    pub latest: String,
    /// The release last offered and answered, so it is not offered again.
    pub answered: String,
}

/// The state file's layout.
pub const STATE_VERSION: u32 = 2;

/// The setup, as a release names it.
pub const SETUP: &str = "glint-setup.exe";
/// Its seal: [`statement`] of it signed by Glint's maker, in hex.
pub const SEAL: &str = "glint-setup.sig";

/// What every release's seal is checked with. The secret half is its maker's alone: an
/// update signed by anything else is not taken, wherever it came from.
pub const KEY: [u8; 64] = [
    0x02, 0x5f, 0x28, 0x1f, 0x0c, 0x6c, 0x94, 0xda, 0xc9, 0x36, 0xe5, 0x1a, 0xe7, 0xd4, 0x52, 0xd3,
    0xf0, 0x29, 0xcb, 0xfe, 0xe0, 0x42, 0x64, 0x3f, 0x6d, 0x58, 0x35, 0x65, 0x32, 0x73, 0x7b, 0x0c,
    0x16, 0xcb, 0xf1, 0xa3, 0xb7, 0xe7, 0x64, 0xa1, 0xed, 0x30, 0xb5, 0xc4, 0xf5, 0x50, 0xa3, 0x7b,
    0x14, 0x95, 0xb6, 0xaf, 0x80, 0x97, 0x37, 0xf6, 0xe8, 0xcf, 0x9d, 0x04, 0x69, 0xf7, 0xdb, 0x1d,
];

/// What came of a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// GitHub was not reached.
    Unreached,
    /// It names no release a person could get.
    Nothing,
    /// The newest release's tag.
    Release(String),
}

/// What to do at start, or when the check is switched on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// A newer version already known from the last answer, to show at once.
    pub known: Option<String>,
    /// Ask GitHub now.
    pub ask: bool,
}

/// Whether `repo` is `owner/name` as GitHub spells them, so it can go into an
/// address as it is.
pub fn valid_repo(repo: &str) -> bool {
    let ok = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && part != "."
            && part != ".."
    };
    matches!(repo.split_once('/'), Some((owner, name)) if ok(owner) && ok(name))
}

/// The API address for `repo`'s latest release.
pub fn api_url(repo: &str) -> String {
    format!("https://api.github.com/repos/{repo}/releases/latest")
}

/// The address of the file `name` of `repo`'s release `tag`.
pub fn file_url(repo: &str, tag: &str, name: &str) -> String {
    format!("https://github.com/{repo}/releases/download/{tag}/{name}")
}

/// What is signed for the release `tag` whose setup has the SHA-256 `digest`. It names
/// the version, so an older setup cannot be handed out as a newer one.
pub fn statement(tag: &str, digest: &[u8]) -> Option<String> {
    let (major, minor, patch) = version(tag)?;
    Some(format!(
        "Glint update {major}.{minor}.{patch} {}",
        hex(digest)
    ))
}

/// `bytes` in lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The `N` bytes `text` has in hex, whatever blank space is around them.
pub fn unhex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let text = text.trim_ascii();
    let digit = |c: u8| char::from(c).to_digit(16);
    let mut out = [0; N];
    if text.len() != 2 * N {
        return None;
    }
    for (byte, [high, low]) in out.iter_mut().zip(text.as_chunks().0) {
        *byte = (digit(*high)? * 16 + digit(*low)?) as u8;
    }
    Some(out)
}

/// The page a person opens to get it.
pub fn page(repo: &str) -> String {
    format!("https://github.com/{repo}/releases/latest")
}

/// The decision at `now` (Unix seconds): nothing without a usable repo or with the
/// check off; otherwise show what the last answer knew, and ask again once a day
/// (or when the clock went back past the last request).
pub fn plan(
    repo: Option<&str>,
    enabled: bool,
    state: Option<&State>,
    now: u64,
    current: &str,
) -> Plan {
    if !enabled || !repo.is_some_and(valid_repo) {
        return Plan::default();
    }
    let state = state.filter(|s| s.version == STATE_VERSION);
    let known = state
        .map(|s| s.latest.as_str())
        .filter(|tag| newer(tag, current))
        .map(str::to_owned);
    let ask = state.is_none_or(|s| now < s.checked || now - s.checked >= EVERY_S);
    Plan { known, ask }
}

/// The tag of the release in GitHub's answer (`tag_name`), if it reads as one and has
/// its setup and the seal to download: it is published before its files are up.
pub fn latest(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        state: String,
    }
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
        #[serde(default)]
        assets: Vec<Asset>,
    }
    let release: Release = serde_json::from_slice(body).ok()?;
    let there = |name: &str| {
        let mut assets = release.assets.iter();
        assets.any(|a| a.name == name && a.state == "uploaded")
    };
    (there(SETUP)
        && there(SEAL)
        && !release.draft
        && !release.prerelease
        && version(&release.tag_name).is_some())
    .then_some(release.tag_name)
}

/// What to remember after asking at `now`: the answer's tag, or the last known one when
/// it named none. Nothing new where GitHub was not reached, so the next start asks again.
pub fn after(previous: Option<&State>, now: u64, answer: &Answer) -> Option<State> {
    let mut next = kept(previous);
    next.checked = now;
    match answer {
        Answer::Unreached => return None,
        Answer::Nothing => {}
        Answer::Release(tag) => next.latest.clone_from(tag),
    }
    Some(next)
}

/// What was remembered, or nothing yet.
fn kept(previous: Option<&State>) -> State {
    let previous = previous.filter(|s| s.version == STATE_VERSION);
    previous.cloned().unwrap_or_else(|| State {
        version: STATE_VERSION,
        ..State::default()
    })
}

/// Whether the release `tag` is still to be offered: once each, until it is answered.
pub fn to_offer(previous: Option<&State>, tag: &str) -> bool {
    kept(previous).answered != tag
}

/// What to remember once the release `tag` was offered and answered.
pub fn answered(previous: Option<&State>, tag: &str) -> State {
    State {
        answered: tag.to_owned(),
        ..kept(previous)
    }
}

/// `major.minor.patch` of a tag like `v1.2.3` or `1.2.3`; a pre-release (`-rc.1`) or
/// anything else does not read.
pub fn version(tag: &str) -> Option<(u64, u64, u64)> {
    let core = tag.strip_prefix(['v', 'V']).unwrap_or(tag);
    let mut parts = core.split('.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

/// Whether `tag` is a later version than `current` (this build's, like `0.8.0`).
pub fn newer(tag: &str, current: &str) -> bool {
    match (version(tag), version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = EVERY_S;

    #[test]
    fn versions_compare_by_number_and_odd_tags_are_never_newer() {
        assert!(newer("v0.10.0", "0.9.9"));
        assert!(newer("1.0.0", "0.99.0"));
        assert!(!newer("v0.9.0", "0.9.0"));
        assert!(!newer("v0.8.1", "0.9.0"));
        assert!(
            !newer("v1.0.0-rc.1", "0.9.0"),
            "a pre-release is not offered"
        );
        assert!(!newer("nightly", "0.9.0"));
        assert!(!newer("v1.2", "0.9.0"));
        assert!(!newer("v1.2.3.4", "0.9.0"));
    }

    #[test]
    fn a_repo_is_owner_and_name_and_nothing_that_bends_an_address() {
        assert!(valid_repo("someone/glint"));
        assert!(valid_repo("some-one/glint.app_2"));
        for bad in [
            "", "glint", "a/b/c", "a/", "/b", "a/..", "a b/c", "a/b?x=1", "a/b#c",
        ] {
            assert!(!valid_repo(bad), "{bad}");
        }
        assert_eq!(
            api_url("someone/glint"),
            "https://api.github.com/repos/someone/glint/releases/latest"
        );
        assert_eq!(
            page("someone/glint"),
            "https://github.com/someone/glint/releases/latest"
        );
    }

    #[test]
    fn it_asks_at_most_once_a_day_and_only_when_it_may() {
        let now = 1_800_000_000;
        let state = State {
            version: STATE_VERSION,
            checked: now - DAY / 2,
            latest: "v0.9.0".into(),
            ..State::default()
        };
        // No repo, a bad one, or the switch off: nothing, not even what is known.
        assert_eq!(plan(None, true, None, now, "0.8.0"), Plan::default());
        assert_eq!(plan(Some("x"), true, None, now, "0.8.0"), Plan::default());
        assert_eq!(
            plan(Some("a/b"), false, Some(&state), now, "0.8.0"),
            Plan::default()
        );
        // Never asked: ask.
        assert!(plan(Some("a/b"), true, None, now, "0.8.0").ask);
        // Asked half a day ago: show what it said, do not ask.
        let p = plan(Some("a/b"), true, Some(&state), now, "0.8.0");
        assert_eq!(
            p,
            Plan {
                known: Some("v0.9.0".into()),
                ask: false
            }
        );
        // Already on it: nothing to show.
        assert_eq!(
            plan(Some("a/b"), true, Some(&state), now, "0.9.0").known,
            None
        );
        // A day on, or the clock went back: ask again.
        assert!(plan(Some("a/b"), true, Some(&state), now + DAY, "0.8.0").ask);
        assert!(plan(Some("a/b"), true, Some(&state), now - DAY, "0.8.0").ask);
        // A state from another layout is not trusted.
        let other = State {
            version: 99,
            ..state
        };
        assert_eq!(
            plan(Some("a/b"), true, Some(&other), now, "0.8.0"),
            Plan {
                known: None,
                ask: true
            }
        );
    }

    #[test]
    fn the_answer_gives_its_tag_and_one_without_keeps_the_last_one() {
        let release = |of: &str, assets: &str| {
            format!(r#"{{"tag_name":"v0.9.0","name":"Glint 0.9",{of}"assets":[{assets}]}}"#)
        };
        let up = r#"{"name":"glint-setup.exe","state":"uploaded","size":27500000},
            {"name":"glint-setup.sig","state":"uploaded","size":128}"#;
        let body = release(r#""draft":false,"prerelease":false,"#, up);
        assert_eq!(latest(body.as_bytes()).as_deref(), Some("v0.9.0"));
        for no in [r#""draft":true,"#, r#""prerelease":true,"#] {
            assert_eq!(latest(release(no, up).as_bytes()), None);
        }
        // Published before its file is up: there is nothing to get yet.
        let unsealed = up.split_once(",\n").expect("two").0;
        let coming = up.replacen("uploaded", "open", 1);
        for none in ["", unsealed, &coming] {
            assert_eq!(latest(release("", none).as_bytes()), None);
        }
        assert_eq!(latest(br#"{"message":"Not Found"}"#), None);
        assert_eq!(latest(b"<html>"), None);
        let before = State {
            version: STATE_VERSION,
            checked: 5,
            latest: "v0.9.0".into(),
            ..State::default()
        };
        let next = |before, answer| after(before, 9, &answer).expect("remembered");
        assert_eq!(next(Some(&before), Answer::Nothing).latest, "v0.9.0");
        assert_eq!(next(Some(&before), Answer::Nothing).checked, 9);
        let found = Answer::Release("v1.0.0".into());
        assert_eq!(next(None, found).latest, "v1.0.0");
    }

    /// A release is offered once: answered, not again, whatever else is asked meanwhile;
    /// the next one is.
    #[test]
    fn a_release_is_offered_until_it_is_answered() {
        assert!(to_offer(None, "v1.3.0"));
        let found = after(None, 5, &Answer::Release("v1.3.0".into())).expect("remembered");
        assert!(to_offer(Some(&found), "v1.3.0"));
        let left = answered(Some(&found), "v1.3.0");
        assert_eq!((left.checked, left.latest.as_str()), (5, "v1.3.0"));
        let asked = after(Some(&left), 9, &Answer::Nothing).expect("remembered");
        assert!(!to_offer(Some(&asked), "v1.3.0"));
        assert!(to_offer(Some(&asked), "v1.4.0"));
    }

    #[test]
    fn what_is_sealed_names_the_version_and_the_setup() {
        let digest = [0xAB; 32];
        let said = statement("v1.2.3", &digest).expect("a version");
        assert_eq!(said, format!("Glint update 1.2.3 {}", "ab".repeat(32)));
        assert_eq!(statement("1.2.3", &digest).as_ref(), Some(&said));
        assert_ne!(statement("v1.2.4", &digest).as_ref(), Some(&said));
        assert_eq!(statement("v1.2.3-rc.1", &digest), None);
        assert_eq!(unhex(hex(&digest).as_bytes()), Some(digest));
        assert_eq!(unhex(b" 00fF\n"), Some([0, 255]));
        for bad in [&b"00f"[..], b"00fg", b"00ff00", b"", b"+1ff"] {
            assert_eq!(unhex::<2>(bad), None);
        }
        assert_eq!(
            file_url("someone/glint", "v1.2.3", SETUP),
            "https://github.com/someone/glint/releases/download/v1.2.3/glint-setup.exe"
        );
    }

    /// A laptop opened before its network is up: that ask is not the day's.
    #[test]
    fn an_ask_that_reached_nobody_is_made_again_at_the_next_start() {
        let now = 1_800_000_000;
        let before = State {
            version: STATE_VERSION,
            checked: now - DAY,
            latest: "v0.9.0".into(),
            ..State::default()
        };
        let asks = |state: Option<&State>, at| plan(Some("a/b"), true, state, at, "0.8.0").ask;
        assert!(asks(Some(&before), now));
        let next = after(Some(&before), now, &Answer::Unreached).unwrap_or(before);
        assert!(asks(Some(&next), now + 60));
        // Reached a minute later, that one is.
        let next = after(Some(&next), now + 60, &Answer::Nothing).expect("remembered");
        assert!(!asks(Some(&next), now + 120));
        assert_eq!(next.latest, "v0.9.0", "what was known stays known");
    }
}
