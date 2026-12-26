//! The update check, as decisions: whether to ask, what to ask, and whether
//! the answer is newer than this build. The request itself (one HTTPS GET to GitHub
//! Releases, no identifiers) is the app shell's.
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
}

/// The state file's layout.
pub const STATE_VERSION: u32 = 1;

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

/// The tag of the release in GitHub's answer (`tag_name`), if it reads as one and has a
/// file to download: it is published before its files are up.
pub fn latest(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Asset {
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
    let there = release.assets.iter().any(|a| a.state == "uploaded");
    (there && !release.draft && !release.prerelease && version(&release.tag_name).is_some())
        .then_some(release.tag_name)
}

/// What to remember after asking at `now`: the answer's tag, or the last known one when
/// it named none. Nothing new where GitHub was not reached, so the next start asks again.
pub fn after(previous: Option<&State>, now: u64, answer: &Answer) -> Option<State> {
    let kept = previous
        .filter(|s| s.version == STATE_VERSION)
        .map(|s| s.latest.clone())
        .unwrap_or_default();
    let latest = match answer {
        Answer::Unreached => return None,
        Answer::Nothing => kept,
        Answer::Release(tag) => tag.clone(),
    };
    Some(State {
        version: STATE_VERSION,
        checked: now,
        latest,
    })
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
        let up = r#"{"name":"glint-setup.exe","state":"uploaded","size":27500000}"#;
        let body = release(r#""draft":false,"prerelease":false,"#, up);
        assert_eq!(latest(body.as_bytes()).as_deref(), Some("v0.9.0"));
        for no in [r#""draft":true,"#, r#""prerelease":true,"#] {
            assert_eq!(latest(release(no, up).as_bytes()), None);
        }
        // Published before its file is up: there is nothing to get yet.
        for none in ["", r#"{"name":"glint-setup.exe","state":"open"}"#] {
            assert_eq!(latest(release("", none).as_bytes()), None);
        }
        assert_eq!(latest(br#"{"message":"Not Found"}"#), None);
        assert_eq!(latest(b"<html>"), None);
        let before = State {
            version: STATE_VERSION,
            checked: 5,
            latest: "v0.9.0".into(),
        };
        let next = |before, answer| after(before, 9, &answer).expect("remembered");
        assert_eq!(next(Some(&before), Answer::Nothing).latest, "v0.9.0");
        assert_eq!(next(Some(&before), Answer::Nothing).checked, 9);
        let found = Answer::Release("v1.0.0".into());
        assert_eq!(next(None, found).latest, "v1.0.0");
    }

    /// A laptop opened before its network is up: that ask is not the day's.
    #[test]
    fn an_ask_that_reached_nobody_is_made_again_at_the_next_start() {
        let now = 1_800_000_000;
        let before = State {
            version: STATE_VERSION,
            checked: now - DAY,
            latest: "v0.9.0".into(),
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
