//! A newer Glint got and run, for the shell: the release asked for, its setup brought,
//! its seal checked, and the setup started, which closes this Glint, replaces it and
//! opens the new one, or puts this one back.

use std::path::PathBuf;
use std::time::Duration;

use glint_core::update::{self, Answer};
use glint_share::win::Told;
use glint_share::{http, seal, win};

/// How long GitHub may keep still.
const STILL: Duration = Duration::from_secs(10);
/// A setup is some 30 MB; nothing of Glint's comes near this.
const MOST: usize = 256 << 20;

/// Asks GitHub for `repo`'s latest release: one GET, no identifiers, nothing but the
/// app's name and version in the user agent.
pub fn latest(repo: &str) -> Answer {
    let Some(url) = http::parse_https(&update::api_url(repo)) else {
        return Answer::Nothing;
    };
    let headers = "Accept: application/vnd.github+json\r\n";
    match win::request("GET", &url, headers, &[], STILL) {
        Ok((200, body)) => update::latest(&body).map_or(Answer::Nothing, Answer::Release),
        Ok((status, _)) => {
            tracing::info!(status, "update check: no release read");
            Answer::Nothing
        }
        Err(error) => {
            tracing::info!(%error, "update check: not reached");
            Answer::Unreached
        }
    }
}

/// Where the setup brought is run from.
fn setup() -> PathBuf {
    glint_core::paths::update_dir().join(update::SETUP)
}

/// Brings the setup of `repo`'s latest release, newer than `current`, to be run.
/// Anything but what Glint's maker sealed for that very version is refused, and nothing
/// of it is kept.
pub fn bring(repo: &str, current: &str, told: &mut Told<'_>) -> Result<(), String> {
    let tag = match latest(repo) {
        Answer::Release(tag) if update::newer(&tag, current) => tag,
        answer => return Err(format!("no newer release: {answer:?}")),
    };
    let get = |name: &str, most, told: &mut Told<'_>| {
        let url = http::parse_https(&update::file_url(repo, &tag, name)).ok_or("no address")?;
        win::download(&url, most, STILL, told).map_err(|e| format!("{name}: {e}"))
    };
    let made = get(update::SEAL, 1024, &mut |_, _| true)?;
    let setup = get(update::SETUP, MOST, told)?;
    if !sealed(&update::KEY, &tag, &setup, &made) {
        return Err(format!("{tag} is not sealed by Glint's maker"));
    }
    std::fs::create_dir_all(glint_core::paths::update_dir())
        .and_then(|()| glint_core::fsx::atomic_write(&self::setup(), &setup))
        .map_err(|e| format!("the setup was not written: {e}"))?;
    tracing::info!(tag, bytes = setup.len(), "an update is here");
    Ok(())
}

/// Whether `made`, a seal's file, is that of `setup` as the release `tag`.
fn sealed(key: &seal::PublicKey, tag: &str, setup: &[u8], made: &[u8]) -> bool {
    let said = seal::sha256(setup)
        .ok()
        .and_then(|digest| update::statement(tag, &digest));
    let made = update::unhex::<64>(made);
    said.zip(made)
        .is_some_and(|(said, made)| seal::holds(key, said.as_bytes(), &made))
}

/// Runs the setup that was brought until it ends. It closes this Glint on its way, so this
/// returns only where it did not get that far.
pub fn run() -> Result<(), String> {
    // Not from where this Glint was started: that is the folder it replaces.
    let status = std::process::Command::new(setup())
        .current_dir(glint_core::paths::data_dir())
        .status()
        .map_err(|e| format!("the setup did not start: {e}"))?;
    Err(format!("the setup ended with {status}"))
}

/// Takes away the setup an update left. It may be ending yet.
pub fn tidy() {
    let dir = glint_core::paths::update_dir();
    if !dir.exists() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("glint-tidy".into())
        .spawn(move || {
            for _ in 0..20 {
                if std::fs::remove_dir_all(&dir).is_ok() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An older setup under a newer name, another's, a changed one or none: refused.
    #[test]
    fn only_the_very_setup_sealed_for_that_version_is_taken() {
        let [ours, theirs] = [(); 2].map(|()| seal::new_key().expect("a key"));
        let public: seal::PublicKey = std::array::from_fn(|i| ours[i]);
        let setup = b"MZ a setup";
        let seal_of = |key, tag| {
            let digest = seal::sha256(setup).expect("hashed");
            let said = update::statement(tag, &digest).expect("a version");
            let made = seal::sign(key, said.as_bytes()).expect("signed");
            update::hex(&made).into_bytes()
        };
        let good = seal_of(&ours, "v1.2.2");
        assert!(sealed(&public, "v1.2.2", setup, &good));
        assert!(!sealed(&public, "v1.2.3", setup, &good));
        assert!(!sealed(&public, "v1.2.2", b"MZ a Setup", &good));
        assert!(!sealed(
            &public,
            "v1.2.2",
            setup,
            &seal_of(&theirs, "v1.2.2")
        ));
        assert!(!sealed(&public, "v1.2.2", setup, b""));
        assert!(!sealed(&public, "v1.2.2", setup, &good[1..]));
    }
}
