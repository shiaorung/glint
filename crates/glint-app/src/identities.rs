//! Each library game's display name and icon, as the shell
//! resolved them ([`crate::identify`]). The views ask here by the game's name as the
//! library has it, and its executable's; a game not resolved yet shows its own name
//! and no icon. A folder named for an engine may hold several games, so its games
//! are known apart by executable; any other by its name alone. Pure.

use std::collections::{BTreeMap, BTreeSet};

use glint_core::identity::Evidence;
use glint_core::library::Index;
use glint_ui::scene::Picture;

/// A game as the library knows it: its name and its executable's file name (empty
/// when unknown).
pub type Pair = (String, String);

/// One game resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    /// The game's name as the library has it.
    pub game: String,
    /// Its executable's file name; empty when unknown.
    pub exe: String,
    /// The name to show.
    pub name: String,
    /// What decided it.
    pub evidence: Evidence,
    /// Its icon, premultiplied BGRA, about [`crate::identify::ICON_PX`] square;
    /// `None` when it has none of its own.
    pub icon: Option<Picture>,
}

/// What is known of one game, from the strongest evidence among its executables.
#[derive(Clone, Debug, PartialEq)]
struct Known {
    name: String,
    evidence: Evidence,
    icon: Option<(Evidence, Picture)>,
}

/// The games resolved, and the ones asked for.
#[derive(Clone, Debug, Default)]
pub struct Identities {
    /// By the game's name as the library has it, then by executable: one
    /// executable, empty, for a game known by its name alone; each its own in an
    /// engine's folder.
    known: BTreeMap<String, BTreeMap<String, Known>>,
    /// Each name shown and its icon from the strongest evidence that has one,
    /// whichever folder it came from: a heading's icon.
    icons: BTreeMap<String, (Evidence, Picture)>,
    /// Each game's executables asked for, so each is asked for once.
    asked: BTreeMap<String, BTreeSet<String>>,
    /// Bumped whenever what is known of a game changes.
    revision: u64,
}

impl Identities {
    /// Changes whenever what is known of a game changes: what is derived from the
    /// names (an order by name, a search) is stale when it differs.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The name to show for `game`, played through `exe`: its canonical name once
    /// resolved, else itself.
    pub fn name<'a>(&'a self, game: &'a str, exe: &str) -> &'a str {
        self.get(game, exe).map_or(game, |k| k.name.as_str())
    }

    /// The icon of the game shown as `name`, once resolved, when it has one: one
    /// heading's, however many folders its clips are in.
    pub fn icon(&self, name: &str) -> Option<&Picture> {
        self.icons.get(name).map(|(_, p)| p)
    }

    /// What is known of `game` played through `exe`: in an engine's folder by its
    /// executable, else by its name alone.
    fn get(&self, game: &str, exe: &str) -> Option<&Known> {
        let by = self.known.get(game)?;
        by.get(exe).or_else(|| by.get(""))
    }

    /// Takes a resolved game. A game played through several executables keeps the
    /// name from the strongest evidence, and the icon from the strongest that has
    /// one; a tie keeps what came first. In an engine's folder each executable is
    /// a game of its own.
    pub fn take(&mut self, identity: Identity) {
        let Identity {
            game,
            exe,
            name,
            evidence,
            icon,
        } = identity;
        let exe = if glint_core::identity::is_generic(&game) {
            exe
        } else {
            String::new()
        };
        let by = self.known.entry(game).or_default();
        let before = by.get(&exe).cloned();
        let known = by.entry(exe).or_insert_with(|| Known {
            name: name.clone(),
            evidence,
            icon: None,
        });
        if evidence < known.evidence {
            known.name = name;
            known.evidence = evidence;
        }
        if let Some(picture) = icon
            && known.icon.as_ref().is_none_or(|(e, _)| evidence < *e)
        {
            known.icon = Some((evidence, picture));
        }
        if before.as_ref() != Some(known) {
            self.revision += 1;
            self.icons.clear();
            for known in self.known.values().flat_map(BTreeMap::values) {
                if let Some((evidence, picture)) = &known.icon
                    && self
                        .icons
                        .get(&known.name)
                        .is_none_or(|(e, _)| evidence < e)
                {
                    self.icons
                        .insert(known.name.clone(), (*evidence, picture.clone()));
                }
            }
        }
    }

    /// The games in `index` not asked for yet, each once, in order; `None` when
    /// there are none. They count as asked from here on.
    pub fn ask(&mut self, index: &Index) -> Option<Vec<Pair>> {
        self.ask_for(
            index
                .entries
                .iter()
                .map(|e| (e.game.as_str(), e.exe.as_str())),
        )
    }

    /// The games captured (`known`, by their name and executable) not asked for
    /// yet: Studio's chooser shows them by name and icon, clips or none.
    pub fn ask_seen(&mut self, known: &[glint_core::profiles::Seen]) -> Option<Vec<Pair>> {
        let named = known.iter().filter(|s| !s.name.is_empty());
        self.ask_for(named.map(|s| (s.name.as_str(), s.exe.as_str())))
    }

    /// The games of `pairs` (name, executable) not asked for yet, each once, in
    /// order; `None` when there are none. They count as asked from here on.
    fn ask_for<'a>(
        &mut self,
        pairs: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Option<Vec<Pair>> {
        let mut new = BTreeSet::new();
        for (game, exe) in pairs {
            let asked = self.asked.get(game).is_some_and(|exes| exes.contains(exe));
            if !asked {
                new.insert((game.to_owned(), exe.to_owned()));
            }
        }
        for (game, exe) in &new {
            self.asked
                .entry(game.clone())
                .or_default()
                .insert(exe.clone());
        }
        (!new.is_empty()).then(|| new.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::identity::Source;
    use glint_core::library::Entry;

    fn entry(game: &str, exe: &str) -> Entry {
        Entry {
            game: game.into(),
            exe: exe.into(),
            ..Entry::default()
        }
    }

    fn picture(key: u64) -> Picture {
        Picture {
            key,
            width: 1,
            height: 1,
            bgra: std::sync::Arc::from([0u8, 0, 0, 255].as_slice()),
        }
    }

    fn identity(game: &str, name: &str, evidence: Evidence, icon: Option<u64>) -> Identity {
        Identity {
            game: game.into(),
            exe: format!("{game}.exe"),
            name: name.into(),
            evidence,
            icon: icon.map(picture),
        }
    }

    #[test]
    fn a_game_shows_its_own_name_until_it_is_resolved() {
        let mut games = Identities::default();
        assert_eq!(games.name("left4dead2", "left4dead2.exe"), "left4dead2");
        assert_eq!(games.icon("left4dead2"), None);
        let resolved = identity(
            "left4dead2",
            "Left 4 Dead 2",
            Evidence::Install(Source::Steam),
            Some(7),
        );
        games.take(resolved.clone());
        assert_eq!(games.name("left4dead2", "left4dead2.exe"), "Left 4 Dead 2");
        assert_eq!(games.icon("Left 4 Dead 2").map(|p| p.key), Some(7));
        assert_eq!(games.name("Other", "Other.exe"), "Other");
        // What is derived from the names knows when they changed, and only then.
        let revision = games.revision();
        assert_eq!(revision, 1);
        games.take(resolved);
        assert_eq!(games.revision(), revision, "the same answer again");
        games.take(identity("Other", "Other Game", Evidence::Version, None));
        assert_eq!(games.revision(), revision + 1);
    }

    #[test]
    fn the_strongest_evidence_names_a_game_played_through_two_executables() {
        let mut games = Identities::default();
        games.take(identity("G", "G Raw", Evidence::Raw, None));
        games.take(identity("G", "G Version", Evidence::Version, Some(1)));
        games.take(identity(
            "G",
            "G Named",
            Evidence::Named(Source::Epic),
            Some(2),
        ));
        assert_eq!(games.name("G", "G.exe"), "G Version");
        assert_eq!(games.icon("G Version").map(|p| p.key), Some(1));
        games.take(identity(
            "G",
            "G Steam",
            Evidence::Install(Source::Steam),
            None,
        ));
        assert_eq!(games.name("G", "G.exe"), "G Steam");
        assert_eq!(
            games.icon("G Steam").map(|p| p.key),
            Some(1),
            "kept: none came with it"
        );
    }

    /// in a folder named for an engine, each executable is a game of
    /// its own, named apart; any other folder is one game, however many
    /// executables it was played through.
    #[test]
    fn an_engine_s_folder_holds_a_game_per_executable() {
        let mut games = Identities::default();
        let named = |game: &str, exe: &str, name: &str| Identity {
            game: game.into(),
            exe: exe.into(),
            name: name.into(),
            evidence: Evidence::Version,
            icon: None,
        };
        games.take(named("Unreal Engine", "Shooter.exe", "Shooter Game"));
        games.take(named("Unreal Engine", "Racer.exe", "Racer"));
        games.take(named("Unreal Engine", "", "Unreal Engine"));
        assert_eq!(games.name("Unreal Engine", "Shooter.exe"), "Shooter Game");
        assert_eq!(games.name("Unreal Engine", "Racer.exe"), "Racer");
        assert_eq!(games.name("Unreal Engine", ""), "Unreal Engine");
        assert_eq!(games.name("Unreal Engine", "Other.exe"), "Unreal Engine");
        games.take(named("Roblox", "RobloxPlayerBeta.exe", "Roblox"));
        games.take(named("Roblox", "RobloxStudio.exe", "Roblox Studio"));
        assert_eq!(games.name("Roblox", "anything.exe"), "Roblox", "one game");
    }

    #[test]
    fn each_game_and_executable_is_asked_for_once() {
        let mut games = Identities::default();
        let mut index = Index::default();
        assert_eq!(games.ask(&index), None);
        index.entries = vec![
            entry("b", "b.exe"),
            entry("a", "a.exe"),
            entry("b", "b.exe"),
            entry("a", ""),
        ];
        assert_eq!(
            games.ask(&index),
            Some(vec![
                ("a".into(), String::new()),
                ("a".into(), "a.exe".into()),
                ("b".into(), "b.exe".into()),
            ])
        );
        assert_eq!(games.ask(&index), None);
        index.entries.push(entry("c", "c.exe"));
        assert_eq!(games.ask(&index), Some(vec![("c".into(), "c.exe".into())]));
    }
}
