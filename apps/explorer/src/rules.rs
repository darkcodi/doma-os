//! What the profile says about files and folders: which survive a restart, and which are in the repository.
//!
//! The rules themselves are in `doma_profile`. This puts them into the words and marks of an Explorer window.

use crate::home::Home;
use crate::words;
use doma_profile::{FileRule, FolderState, Setup, file_rule, folder_state};
use std::collections::BTreeMap;
use std::path::Path;

/// Whether something survives a restart, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lasting {
    /// Gone after the next restart.
    Temporary,
    /// Has a rule of its own.
    Kept,
    /// Is in a folder that has the rule. That folder's name.
    With(String),
    /// Files in the repository come back after every restart, wherever they are.
    InRepo,
    /// The profile hasn't been read yet, or can't be.
    Unknown,
    /// Outside the home folder. The profile says nothing about it.
    Elsewhere,
}

impl Lasting {
    /// What tests check for.
    pub fn value(&self) -> &'static str {
        match self {
            Lasting::Temporary => "temporary",
            Lasting::Kept | Lasting::InRepo => "persistent",
            Lasting::With(_) => "inherited",
            Lasting::Unknown | Lasting::Elsewhere => "",
        }
    }

    pub fn words(&self) -> String {
        match self {
            Lasting::Temporary => "Temporary".into(),
            Lasting::Kept | Lasting::InRepo => "Kept".into(),
            Lasting::With(folder) => format!("Kept with {folder}"),
            Lasting::Unknown | Lasting::Elsewhere => String::new(),
        }
    }

    pub fn is_temporary(&self) -> bool {
        *self == Lasting::Temporary
    }
}

/// Whether something is in the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repo {
    No,
    Included,
    Encrypted,
    /// Has an entry of its own that keeps it out, although its folder is in.
    LeftOut,
}

impl Repo {
    pub fn words(self) -> &'static str {
        match self {
            Repo::No | Repo::LeftOut => "",
            Repo::Included => "Included",
            Repo::Encrypted => "Encrypted",
        }
    }

    pub fn is_in(self) -> bool {
        matches!(self, Repo::Included | Repo::Encrypted)
    }

    /// 0 if everybody can read it who gets the repository, 1 if only the owner's computers can, and 2 if it isn't in there.
    fn closed(self) -> u8 {
        match self {
            Repo::Included => 0,
            Repo::Encrypted => 1,
            Repo::No | Repo::LeftOut => 2,
        }
    }

    pub fn is_as_closed(self, other: Repo) -> bool {
        self.closed() == other.closed()
    }

    /// The one of the two that fewer people can read.
    pub fn more_closed(self, other: Repo) -> Repo {
        if other.closed() > self.closed() {
            other
        } else {
            self
        }
    }
}

/// The rules of one profile.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rules {
    pub folders: Vec<String>,
    pub kept_files: Vec<String>,
    pub files: BTreeMap<String, FileRule>,
    /// What the folder helper brings over to every start, such as the history of the terminal.
    pub comes_along: Vec<String>,
    pub cleared_days: u32,
}

impl Rules {
    pub fn of(setup: &Setup) -> Self {
        Rules {
            folders: setup.keep.all(),
            kept_files: setup.keep.files.clone(),
            files: setup.files.clone(),
            comes_along: setup.keep.comes_along(),
            cleared_days: setup.storage.cleared_days,
        }
    }

    /// Whether this path survives a restart. `short` starts with `~/`.
    pub fn lasting(&self, short: &str) -> Lasting {
        self.lasting_for(short, true)
    }

    pub fn lasting_for(&self, short: &str, regular: bool) -> Lasting {
        match folder_state(&self.folders, short) {
            FolderState::Persistent => return Lasting::Kept,
            FolderState::Inherited { from } => return Lasting::With(title(&from)),
            FolderState::Temporary => {}
        }
        match file_rule(&self.files, short) {
            Some((entry, rule)) if rule.include && same(&entry, short) => Lasting::InRepo,
            Some((entry, rule)) if rule.include => Lasting::With(title(&entry)),
            _ => self.brought(short, regular),
        }
    }

    /// The state of something that no rule names.
    fn brought(&self, short: &str, regular: bool) -> Lasting {
        if regular && self.kept_files.iter().any(|file| same(file, short)) {
            return Lasting::Kept;
        }
        let mut above = self.comes_along.iter();
        match above.find(|path| same(path, short) || below(short, path)) {
            Some(path) if same(path, short) => Lasting::Kept,
            Some(path) => Lasting::With(title(path)),
            None => Lasting::Temporary,
        }
    }

    pub fn repo(&self, short: &str) -> Repo {
        match file_rule(&self.files, short) {
            None => Repo::No,
            Some((_, rule)) => match (rule.include, rule.encrypted) {
                (true, true) => Repo::Encrypted,
                (true, false) => Repo::Included,
                (false, _) => Repo::LeftOut,
            },
        }
    }

    /// Whether this path itself has an entry under `[files]`.
    pub fn has_entry(&self, short: &str) -> bool {
        self.files.keys().any(|entry| same(entry, short))
    }

    /// Whether this folder itself has a rule under `[keep]`.
    pub fn has_rule(&self, short: &str) -> bool {
        self.folders
            .iter()
            .chain(&self.kept_files)
            .any(|rule| same(rule, short))
    }

    pub fn kept_files_at(&self, short: &str) -> Vec<String> {
        self.kept_files
            .iter()
            .filter(|file| same(file, short) || below(file, short))
            .cloned()
            .collect()
    }

    /// Only folders can be mounted. Moving or erasing one needs special handling.
    pub fn kept_at(&self, short: &str) -> Vec<String> {
        let at = |rule: &&String| same(rule, short) || below(rule, short);
        self.folders.iter().filter(at).cloned().collect()
    }

    /// The names of kept folders inside a folder that isn't kept itself. It would be wrong to say that everything in it
    /// goes.
    pub fn kept_inside(&self, short: &str) -> Vec<String> {
        let inside = self
            .folders
            .iter()
            .chain(&self.kept_files)
            .filter(|rule| below(rule, short));
        inside.map(|rule| title(rule)).collect()
    }

    /// The entries of files that are this path or in it.
    pub fn entries_at(&self, short: &str) -> Vec<(String, FileRule)> {
        let at = |(entry, _): &(&String, &FileRule)| same(entry, short) || below(entry, short);
        let entries = self.files.iter().filter(at);
        entries
            .map(|(entry, rule)| (entry.clone(), *rule))
            .collect()
    }

    /// Whether anything in the profile names this path or something in it.
    pub fn concerns(&self, short: &str) -> bool {
        !self.kept_at(short).is_empty()
            || !self.kept_files_at(short).is_empty()
            || !self.entries_at(short).is_empty()
    }
}

/// The rules for what is in one folder. Working them out for ten thousand files one by one would take a while, and all but
/// a few files have the state that their folder gives them.
#[derive(Debug, Clone)]
pub struct InFolder {
    /// The rules that name something in this folder. Nothing else can say more than the folder does.
    rules: Option<Rules>,
    /// Ends with a slash. `None` outside the home folder.
    prefix: Option<String>,
    most: (Lasting, Repo),
    /// Whether [`InFolder::most`] comes from a rule under `[keep]`. That one counts before any entry of a file.
    kept: bool,
}

impl InFolder {
    pub fn new(rules: Option<&Rules>, home: &Home, folder: &Path) -> Self {
        let prefix = home
            .short(folder)
            .map(|short| format!("{}/", short.trim_end_matches('/')));
        let nothing = |most| InFolder {
            rules: None,
            prefix: None,
            most: (most, Repo::No),
            kept: false,
        };
        let Some(prefix) = prefix else {
            return nothing(Lasting::Elsewhere);
        };
        let Some(rules) = rules else {
            return nothing(Lasting::Unknown);
        };
        // No rule can name a file like this, so it gets what the folder gives.
        let any = format!("{prefix}\u{1}");
        let own = |rule: &&String| below(rule, &prefix);
        InFolder {
            most: (rules.lasting(&any), rules.repo(&any)),
            kept: folder_state(&rules.folders, &any) != FolderState::Temporary,
            rules: Some(Rules {
                folders: rules.folders.iter().filter(own).cloned().collect(),
                kept_files: rules.kept_files.iter().filter(own).cloned().collect(),
                files: rules
                    .files
                    .iter()
                    .filter(|(entry, _)| own(entry))
                    .map(|(entry, rule)| (entry.clone(), *rule))
                    .collect(),
                comes_along: rules.comes_along.iter().filter(own).cloned().collect(),
                cleared_days: rules.cleared_days,
            }),
            prefix: Some(prefix),
        }
    }

    /// A directory or link that replaced a regular file doesn't inherit that file's rule.
    pub fn exclude_non_files(&mut self, entries: &[crate::disk::read::Entry]) {
        let (Some(rules), Some(prefix)) = (&mut self.rules, &self.prefix) else {
            return;
        };
        if rules.kept_files.is_empty() {
            return;
        }
        let excluded: std::collections::HashSet<_> = entries
            .iter()
            .filter(|entry| entry.folder || entry.link.is_some())
            .filter_map(|entry| entry.text())
            .collect();
        rules.kept_files.retain(|file| {
            !file
                .strip_prefix(prefix)
                .is_some_and(|name| excluded.contains(name))
        });
    }

    /// The state of a file with this name in the folder. `None` for a name that isn't text.
    pub fn of(&self, name: Option<&str>) -> (Lasting, Repo) {
        let (Some(rules), Some(prefix), Some(name)) = (&self.rules, &self.prefix, name) else {
            return self.most.clone();
        };
        let short = format!("{prefix}{name}");
        let repo = match rules.repo(&short) {
            Repo::No => self.most.1,
            own => own,
        };
        if name.contains('/') {
            // It is further below, so the folders on the way have a say.
            let lasting = match rules.lasting(&short) {
                Lasting::Temporary => self.most.0.clone(),
                own => own,
            };
            return (lasting, repo);
        }
        let lasting = if folder_state(&rules.folders, &short) == FolderState::Persistent
            || self.most.0.is_temporary()
                && !repo.is_in()
                && !rules.brought(&short, true).is_temporary()
        {
            Lasting::Kept
        } else if self.kept || !rules.has_entry(&short) {
            self.most.0.clone()
        } else if repo.is_in() {
            Lasting::InRepo
        } else {
            Lasting::Temporary
        };
        (lasting, repo)
    }

    /// The state of the folder's contents, where nothing says otherwise.
    pub fn most(&self) -> &Lasting {
        &self.most.0
    }
}

/// `Projects` for `~/Projects`, and `Home` for `~/`.
fn title(short: &str) -> String {
    let name = short.trim_end_matches('/').rsplit('/').next();
    match name {
        None | Some("~" | "") => "Home".into(),
        Some(name) => name.into(),
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// Whether `path` is inside `folder`, and not the folder itself.
fn below(path: &str, folder: &str) -> bool {
    path.trim_end_matches('/')
        .strip_prefix(folder.trim_end_matches('/'))
        .is_some_and(|rest| rest.starts_with('/'))
}

/// `, gone after the next restart`, with what stays.
pub fn what_goes(kept_inside: &[String]) -> String {
    match kept_inside {
        [] => "gone after the next restart".into(),
        kept => format!("gone after the next restart, except {}", words::names(kept)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        let file = |include, encrypted| FileRule { include, encrypted };
        Rules {
            kept_files: Vec::new(),
            folders: ["~/Documents", "~/Projects", "~/Sample/Projects", "~/.ssh"]
                .map(String::from)
                .to_vec(),
            files: BTreeMap::from([
                ("~/studio-notes.txt".into(), file(true, false)),
                ("~/recovery-codes.txt".into(), file(true, true)),
                ("~/Projects".into(), file(true, false)),
                ("~/Projects/contract.pdf".into(), file(true, true)),
                ("~/Projects/film/raw".into(), file(false, false)),
                ("~/loose".into(), file(true, false)),
                ("~/loose/out.txt".into(), file(false, false)),
            ]),
            comes_along: vec!["~/.bash_history".into(), "~/.mozilla".into()],
            cleared_days: 7,
        }
    }

    #[test]
    fn says_what_the_mock_says() {
        let r = rules();
        let all = [
            ("~/Documents", "persistent", "Kept", ""),
            ("~/Projects", "persistent", "Kept", "Included"),
            (
                "~/Projects/film",
                "inherited",
                "Kept with Projects",
                "Included",
            ),
            (
                "~/Projects/contract.pdf",
                "inherited",
                "Kept with Projects",
                "Encrypted",
            ),
            (
                "~/Projects/film/raw/1.mov",
                "inherited",
                "Kept with Projects",
                "",
            ),
            ("~/studio-notes.txt", "persistent", "Kept", "Included"),
            ("~/recovery-codes.txt", "persistent", "Kept", "Encrypted"),
            ("~/Scratch", "temporary", "Temporary", ""),
            ("~/.bash_history", "persistent", "Kept", ""),
            ("~/.mozilla/a", "inherited", "Kept with .mozilla", ""),
            ("~/Sample", "temporary", "Temporary", ""),
            ("~/Sample/Projects", "persistent", "Kept", ""),
            ("~/loose/in.txt", "inherited", "Kept with loose", "Included"),
        ];
        for (path, value, words, repo) in all {
            let lasting = r.lasting(path);
            assert_eq!(
                (lasting.value(), &*lasting.words()),
                (value, words),
                "{path}"
            );
            assert_eq!(r.repo(path).words(), repo, "{path}");
        }
    }

    /// The quick way has to say the same as the thorough one, for every kind of folder.
    #[test]
    fn a_folder_at_once_says_the_same_as_one_by_one() {
        let home = Home::new("/h");
        let r = rules();
        let names = [
            "a",
            "Projects",
            "Projectsx",
            "film",
            "raw",
            "contract.pdf",
            "studio-notes.txt",
            "loose",
            "out.txt",
            ".ssh",
            ".config",
            "doma",
            "Sample",
            "recovery-codes.txt",
            ".bash_history",
            ".mozilla",
        ];
        for folder in [
            "/h",
            "/h/Projects",
            "/h/Projects/film",
            "/h/Projects/film/raw",
            "/h/Sample",
            "/h/loose",
            "/h/Scratch",
            "/h/.config",
            "/h/.ssh",
            "/h/.config/doma",
        ] {
            let folder = Path::new(folder);
            let quick = InFolder::new(Some(&r), &home, folder);
            for name in names {
                let short = home.short(&folder.join(name)).unwrap();
                let (lasting, repo) = quick.of(Some(name));
                assert_eq!(lasting, r.lasting(&short), "{short}");
                assert_eq!(repo, r.repo(&short), "{short}");
            }
        }
    }

    #[test]
    fn outside_and_unread_say_nothing() {
        let home = Home::new("/h");
        let stick = InFolder::new(Some(&rules()), &home, Path::new("/run/media/x"));
        assert_eq!(stick.of(Some("a")), (Lasting::Elsewhere, Repo::No));
        let early = InFolder::new(None, &home, Path::new("/h"));
        assert_eq!(early.of(Some("a")), (Lasting::Unknown, Repo::No));
        assert_eq!(early.of(Some("a")).0.words(), "");
        // Not text: what its folder says.
        let kept = InFolder::new(Some(&rules()), &home, Path::new("/h/Projects"));
        assert_eq!(kept.of(None).0.value(), "inherited");
    }

    #[test]
    fn finds_what_a_move_concerns() {
        let r = rules();
        assert_eq!(r.kept_at("~/Sample"), ["~/Sample/Projects"]);
        assert_eq!(r.kept_inside("~/Sample"), ["Projects"]);
        assert_eq!(r.entries_at("~/Projects").len(), 3);
        assert!(r.concerns("~/Projects/film") && !r.concerns("~/Projects/fil"));
        assert!(r.has_entry("~/Projects/") && !r.has_entry("~/Projects/film"));
        assert_eq!(
            what_goes(&r.kept_inside("~/Sample")),
            "gone after the next restart, except Projects"
        );
    }

    #[test]
    fn a_whole_kept_home_is_called_home() {
        let r = Rules {
            folders: vec!["~/".into()],
            ..Rules::default()
        };
        assert_eq!(r.lasting("~/x").words(), "Kept with Home");
    }
}
