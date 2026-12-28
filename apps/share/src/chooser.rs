//! Choosing a file, a folder or a place to save, in a small dialog of its own.
//!
//! It only knows names. Whoever shows it asks for the folder it wants to see ([`Step::Look`]) and gives it the answer.

use crate::ask::{Entry, Failure, Load};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// Something that is there: files, folders or both.
    There {
        files: bool,
        folders: bool,
        many: bool,
    },
    /// A name that isn't taken yet, for something new.
    New,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chooser {
    pub title: String,
    /// The text of the button: **Open**, **Save** or **Add**.
    pub verb: String,
    pub what: What,
    /// `~/Documents`, or an absolute path outside of the home folder.
    pub folder: String,
    entries: Load<Vec<Entry>>,
    pub chosen: BTreeSet<String>,
    pub name: String,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Up,
    /// Double-click or `Return` on something.
    Open(String),
    Choose(BTreeSet<String>),
    Name(String),
    Hidden(bool),
    Confirm,
    Cancel,
}

/// What has to happen after an action.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Stay,
    /// Look into `folder`, and give the answer to [`Chooser::seen`].
    Look,
    Chosen(Vec<String>),
    Cancelled,
}

impl Chooser {
    pub fn new(title: &str, verb: &str, what: What, folder: &str) -> Chooser {
        Chooser {
            title: title.into(),
            verb: verb.into(),
            what,
            folder: folder.trim_end_matches('/').into(),
            entries: Load::Loading,
            chosen: BTreeSet::new(),
            name: String::new(),
            hidden: false,
        }
    }

    pub fn named(mut self, name: &str) -> Chooser {
        self.name = name.into();
        self
    }

    pub fn seen(&mut self, entries: Result<Vec<Entry>, Failure>) {
        self.entries = match entries {
            Ok(mut entries) => {
                entries.sort_by_cached_key(|e| (!e.folder, e.name.to_lowercase(), e.name.clone()));
                Load::Ready(entries)
            }
            Err(failure) => Load::Failed(failure),
        };
    }

    /// Folders first, then what can be chosen. What can't be chosen here isn't shown.
    pub fn entries(&self) -> Load<Vec<&Entry>> {
        match &self.entries {
            Load::Loading => Load::Loading,
            Load::Failed(failure) => Load::Failed(failure.clone()),
            Load::Ready(entries) => {
                let fits = |e: &&Entry| {
                    e.folder || matches!(self.what, What::New | What::There { files: true, .. })
                };
                let shown = |e: &&Entry| self.hidden || !e.name.starts_with('.');
                Load::Ready(entries.iter().filter(fits).filter(shown).collect())
            }
        }
    }

    fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.ready()?.iter().find(|e| e.name == name)
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.folder)
    }

    pub fn can_go_up(&self) -> bool {
        !self.folder.is_empty()
    }

    fn go(&mut self, folder: String) -> Step {
        self.folder = folder;
        self.chosen.clear();
        self.entries = Load::Loading;
        Step::Look
    }

    /// Why **Save** can't be pressed yet.
    pub fn trouble(&self) -> Option<&'static str> {
        if self.what != What::New {
            return None;
        }
        let name = self.name.trim();
        if name.is_empty() {
            Some("Give it a name.")
        } else if name.contains('/') || name == "." || name == ".." || name.contains('\0') {
            Some("A name can’t contain a slash.")
        } else if self.entry(name).is_some() {
            // Doma never replaces a file here.
            Some("There is already something with this name.")
        } else {
            None
        }
    }

    pub fn can_confirm(&self) -> bool {
        match self.what {
            What::New => self.trouble().is_none(),
            // Without a choice, it is the folder that is open.
            What::There { folders, .. } => {
                folders && self.entries.ready().is_some() || !self.chosen.is_empty()
            }
        }
    }

    pub fn act(&mut self, act: Act) -> Step {
        match act {
            Act::Up => match self.folder.rsplit_once('/') {
                Some((above, _)) => {
                    let above = above.to_string();
                    self.go(above)
                }
                // Above the home folder is the folder with all of them.
                None if self.folder == "~" => self.go("/home".into()),
                None => Step::Stay,
            },
            Act::Open(name) => match self.entry(&name) {
                Some(entry) if entry.folder => {
                    let folder = self.path(&name);
                    self.go(folder)
                }
                Some(_) if self.what == What::New => {
                    self.name = name;
                    Step::Stay
                }
                Some(_) => Step::Chosen(vec![self.path(&name)]),
                None => Step::Stay,
            },
            Act::Choose(names) => {
                if let (What::New, Some(name)) = (&self.what, names.first())
                    && self.entry(name).is_some_and(|e| !e.folder)
                {
                    self.name = name.clone();
                }
                self.chosen = match self.what {
                    What::There { many: true, .. } => names,
                    _ => names.into_iter().take(1).collect(),
                };
                Step::Stay
            }
            Act::Name(name) => {
                self.name = name;
                Step::Stay
            }
            Act::Hidden(hidden) => {
                self.hidden = hidden;
                if !hidden {
                    self.chosen.retain(|name| !name.starts_with('.'));
                }
                Step::Stay
            }
            Act::Cancel => Step::Cancelled,
            Act::Confirm => self.confirm(),
        }
    }

    fn confirm(&mut self) -> Step {
        if !self.can_confirm() {
            return Step::Stay;
        }
        match self.what {
            What::New => Step::Chosen(vec![self.path(self.name.trim())]),
            What::There { folders, .. } => {
                // A folder that can't be the answer is a place to go on looking.
                if let (false, Some(name)) = (folders, self.chosen.first())
                    && self.chosen.len() == 1
                    && self.entry(name).is_some_and(|e| e.folder)
                {
                    return self.act(Act::Open(name.clone()));
                }
                if self.chosen.is_empty() {
                    let open = match self.folder.as_str() {
                        "" => "/",
                        // Everywhere else in Doma, a path in the home folder starts with `~/`, and this is the shortest.
                        "~" => "~/",
                        folder => folder,
                    };
                    return Step::Chosen(vec![open.into()]);
                }
                Step::Chosen(self.chosen.iter().map(|name| self.path(name)).collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::Code;

    fn entry(name: &str, folder: bool) -> Entry {
        Entry {
            name: name.into(),
            folder,
            size: 1,
        }
    }

    fn home(what: What) -> Chooser {
        let mut chooser = Chooser::new("Open", "Open", what, "~/");
        chooser.seen(Ok(vec![
            entry("notes.txt", false),
            entry("Projects", true),
            entry(".ssh", true),
            entry("documents", true),
            entry("Doma.toml", false),
        ]));
        chooser
    }

    const ANY: What = What::There {
        files: true,
        folders: true,
        many: true,
    };
    const FILES: What = What::There {
        files: true,
        folders: false,
        many: false,
    };

    fn names(chooser: &Chooser) -> Vec<String> {
        let entries = chooser.entries();
        let entries = entries.ready().expect("loaded");
        entries.iter().map(|e| e.name.clone()).collect()
    }
    fn choose(chooser: &mut Chooser, names: &[&str]) {
        let names = names.iter().map(|n| n.to_string()).collect();
        assert_eq!(chooser.act(Act::Choose(names)), Step::Stay);
    }

    #[test]
    fn folders_come_first_and_hidden_ones_on_request() {
        let mut chooser = home(ANY);
        assert_eq!(
            names(&chooser),
            ["documents", "Projects", "Doma.toml", "notes.txt"]
        );
        chooser.act(Act::Hidden(true));
        assert_eq!(names(&chooser)[0], ".ssh");
    }

    #[test]
    fn walks_down_and_up() {
        let mut chooser = home(ANY);
        assert_eq!(chooser.act(Act::Open("Projects".into())), Step::Look);
        assert_eq!(chooser.folder, "~/Projects");
        assert!(chooser.entries().is_loading());
        assert_eq!(
            chooser.act(Act::Open("film".into())),
            Step::Stay,
            "not loaded"
        );
        assert_eq!(chooser.act(Act::Up), Step::Look);
        assert_eq!(chooser.act(Act::Up), Step::Look);
        assert_eq!(chooser.folder, "/home");
        assert_eq!(chooser.act(Act::Up), Step::Look);
        assert_eq!(chooser.folder, "");
        assert_eq!(chooser.act(Act::Up), Step::Stay);
    }

    #[test]
    fn a_file_is_opened_or_confirmed() {
        let mut chooser = home(FILES);
        assert!(!chooser.can_confirm());
        assert_eq!(chooser.act(Act::Confirm), Step::Stay);
        choose(&mut chooser, &["Doma.toml", "notes.txt"]);
        assert_eq!(
            chooser.act(Act::Confirm),
            Step::Chosen(vec!["~/Doma.toml".into()]),
            "only one"
        );
        assert_eq!(
            chooser.act(Act::Open("notes.txt".into())),
            Step::Chosen(vec!["~/notes.txt".into()])
        );
        choose(&mut chooser, &["Projects"]);
        assert_eq!(chooser.act(Act::Confirm), Step::Look, "a folder is opened");
    }

    #[test]
    fn several_can_be_chosen_or_the_folder_itself() {
        let mut chooser = home(ANY);
        choose(&mut chooser, &["Projects", "notes.txt"]);
        assert_eq!(
            chooser.act(Act::Confirm),
            Step::Chosen(vec!["~/Projects".into(), "~/notes.txt".into()])
        );
        choose(&mut chooser, &[]);
        assert_eq!(chooser.act(Act::Confirm), Step::Chosen(vec!["~/".into()]));
    }

    #[test]
    fn a_new_name_never_replaces_anything() {
        let mut chooser = home(What::New).named("my-desktop.doma");
        assert_eq!(chooser.trouble(), None);
        choose(&mut chooser, &["notes.txt"]);
        assert_eq!(chooser.name, "notes.txt");
        assert!(chooser.trouble().is_some());
        assert_eq!(chooser.act(Act::Confirm), Step::Stay);
        for bad in ["", "  ", "a/b", ".."] {
            chooser.act(Act::Name(bad.into()));
            assert!(!chooser.can_confirm(), "{bad:?}");
        }
        chooser.act(Act::Name(" mine.doma ".into()));
        assert_eq!(
            chooser.act(Act::Confirm),
            Step::Chosen(vec!["~/mine.doma".into()])
        );
    }

    #[test]
    fn a_folder_that_cant_be_read_says_so() {
        let mut chooser = home(ANY);
        chooser.act(Act::Open("Projects".into()));
        chooser.seen(Err(Failure::new(
            Code::Refused,
            "You can’t open this folder.",
        )));
        assert!(!chooser.can_confirm());
        assert_eq!(
            chooser.entries().failure().map(|f| f.text.as_str()),
            Some("You can’t open this folder.")
        );
    }
}
