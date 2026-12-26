//! **Include in repository**, **Encrypted** and **Earlier versions**.

use super::*;
use crate::disk::inspect::Found;
use crate::words;
use doma_bus::types::Version;
use doma_profile::{Change, Computers, looks_secret};

/// One of the owner's computers in a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computer {
    pub name: String,
    pub this: bool,
    pub ticked: bool,
}

/// The question before something goes into the repository.
#[derive(Debug, Clone, PartialEq)]
pub struct Include {
    pub paths: Vec<PathBuf>,
    /// Empty with a single computer: then there is nothing to ask.
    pub computers: Vec<Computer>,
    pub encrypted: bool,
    /// Whether the owner has touched the switch. After that, nobody else does.
    touched: bool,
    /// Encrypts the files inside of a folder that look like they hold keys, although the folder itself isn't encrypted.
    pub encrypt_found: bool,
    pub found: Option<Found>,
    /// One of the chosen files itself looks like it holds keys.
    pub looks_secret: bool,
    pub turn: u64,
    /// Nothing to ask so far. It only becomes a window if the look inside finds something.
    pub silent: bool,
}

impl Include {
    pub fn name(&self) -> String {
        let names: Vec<String> = self.paths.iter().map(|path| name_of(path)).collect();
        words::those(&names)
    }

    /// Files inside of a chosen folder that look like they hold keys.
    pub fn found_inside(&self) -> Vec<&PathBuf> {
        let found = self.found.iter().flat_map(|found| &found.secret);
        found.filter(|path| !self.paths.contains(path)).collect()
    }

    /// What the owner should know, in sentences.
    pub fn hints(&self) -> Vec<String> {
        let mut hints = Vec::new();
        if self.looks_secret {
            hints.push(match self.paths.len() {
                1 => "This file looks like it holds keys or passwords. Doma suggests encrypting it.".into(),
                _ => "Some of these look like they hold keys or passwords. Doma suggests encrypting them.".to_string(),
            });
        }
        let inside = self.found_inside();
        if !inside.is_empty() && !self.encrypted {
            let names: Vec<String> = inside.iter().map(|path| name_of(path)).collect();
            let looks = if inside.len() == 1 {
                "looks like it holds"
            } else {
                "look like they hold"
            };
            hints.push(format!(
                "{} {looks} keys or passwords.",
                words::names(&names)
            ));
        }
        if let Some(found) = &self.found
            && !found.large.is_empty()
        {
            let names: Vec<String> = found
                .large
                .iter()
                .map(|(path, size)| format!("{} ({})", name_of(path), words::size(*size)))
                .collect();
            let (is, it) = if names.len() == 1 {
                ("is", "it")
            } else {
                ("are", "them")
            };
            hints.push(format!(
                "{} {is} large. Git keeps every version of {it}, and your Git host may refuse {it}.",
                words::names(&names)
            ));
        }
        hints
    }

    /// Whether the question can be answered with yes.
    pub fn is_ready(&self) -> bool {
        self.computers.is_empty() || self.computers.iter().any(|computer| computer.ticked)
    }
}

/// Earlier versions of one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Earlier {
    pub path: PathBuf,
    pub short: String,
    /// `None` while Git is still looking.
    pub versions: Option<Result<Vec<Version>, String>>,
    pub selected: usize,
    /// Whether the file has changes that aren't committed. An older version then gets a name of its own. `None` as long as
    /// nobody has looked.
    pub unsaved: Option<bool>,
    /// The older one is on its way.
    pub busy: bool,
    turn: u64,
}

impl Explorer {
    /// The switch **Include in repository**: on asks what there is to ask, off takes it out.
    pub(super) fn switch_include(&mut self, key: &str) {
        let paths = self.chosen(key);
        if !paths.is_empty() && paths.iter().all(|path| self.state_of(path).1.is_in()) {
            self.set_files(&paths, false, None);
        } else {
            let out: Vec<PathBuf> = paths
                .into_iter()
                .filter(|path| !self.state_of(path).1.is_in())
                .collect();
            self.ask_to_include(Some(key), out, None);
        }
    }

    /// The switch **Encrypted**. Turning it on includes the file as well.
    pub(super) fn switch_encrypted(&mut self, key: &str) {
        let paths = self.chosen(key);
        let states: Vec<Repo> = paths.iter().map(|path| self.state_of(path).1).collect();
        if paths.is_empty() {
        } else if states.iter().all(|state| *state == Repo::Encrypted) {
            self.set_files(&paths, true, Some(false));
        } else if states.iter().all(|state| state.is_in()) {
            self.set_files(&paths, true, Some(true));
        } else {
            self.ask_to_include(Some(key), paths, Some(true));
        }
    }

    pub(super) fn set_files(&mut self, paths: &[PathBuf], include: bool, encrypted: Option<bool>) {
        let changes: Vec<Change> = paths
            .iter()
            .filter_map(|path| self.home.short(path))
            .map(|path| Change::SetFile {
                path,
                include: Some(include),
                encrypted,
                computers: Computers::All,
            })
            .collect();
        self.apply(paths, changes);
    }

    fn apply(&mut self, paths: &[PathBuf], changes: Vec<Change>) {
        if !changes.is_empty() {
            let names: Vec<String> = paths.iter().map(|path| name_of(path)).collect();
            self.ask(Ask::Apply {
                changes,
                about: words::those(&names),
            });
        }
    }

    pub(super) fn ask_to_include(
        &mut self,
        key: Option<&str>,
        paths: Vec<PathBuf>,
        encrypted: Option<bool>,
    ) {
        if paths.is_empty() {
            return;
        }
        if self.status_is_old {
            self.ask(Ask::Status);
        }
        // The name alone says enough for the usual places. The look inside comes a moment later.
        let by_name = paths.iter().any(|path| {
            let short = self.home.short(path);
            short.is_some_and(|short| looks_secret(&short, &[]).is_some())
        });
        let computers = self.computers_to_ask(&[]);
        let turn = self.turn();
        let include = Include {
            silent: computers.is_empty() && !by_name,
            computers,
            encrypted: encrypted.unwrap_or(by_name),
            touched: encrypted.is_some(),
            encrypt_found: true,
            found: None,
            looks_secret: by_name,
            turn,
            paths: paths.clone(),
        };
        self.windows
            .retain(|window| !matches!(window.what, Show::Include(_)));
        self.windows.push(Window {
            key: "include".into(),
            parent: key.map(String::from),
            what: Show::Include(Box::new(include)),
        });
        self.ask(Ask::Inspect { paths, turn });
    }

    /// The computers a question is about, with the ticks they had before.
    fn computers_to_ask(&self, before: &[Computer]) -> Vec<Computer> {
        if self.computers.len() < 2 {
            return Vec::new();
        }
        let this = self.this_computer.as_deref();
        let mut computers: Vec<Computer> = self
            .computers
            .iter()
            .map(|name| Computer {
                name: name.clone(),
                this: Some(name.as_str()) == this,
                ticked: before
                    .iter()
                    .find(|c| c.name == *name)
                    .is_none_or(|c| c.ticked),
            })
            .collect();
        // This one first, because it is the one with the file.
        computers.sort_by_key(|computer| !computer.this);
        computers
    }

    /// The list of computers came or changed while the question is open.
    pub(super) fn computers_known(&mut self) {
        let Some(before) = self.windows.iter().find_map(|window| match &window.what {
            Show::Include(include) => Some(include.computers.clone()),
            _ => None,
        }) else {
            return;
        };
        let computers = self.computers_to_ask(&before);
        for window in &mut self.windows {
            if let Show::Include(include) = &mut window.what {
                include.silent &= computers.is_empty();
                include.computers.clone_from(&computers);
            }
        }
    }

    pub(super) fn inspected(&mut self, turn: u64, found: Found) {
        for window in &mut self.windows {
            let Show::Include(include) = &mut window.what else {
                continue;
            };
            if include.turn != turn {
                continue;
            }
            include.looks_secret |= found.secret.iter().any(|path| include.paths.contains(path));
            if include.looks_secret && !include.touched {
                include.encrypted = true;
            }
            include.found = Some(found.clone());
        }
        self.include_without_a_question();
    }

    /// One computer and nothing to say: a click is enough. Until both are known, there is only a moment to wait.
    pub(super) fn include_without_a_question(&mut self) {
        if !self.knows_computers {
            return;
        }
        let mut go_on = None;
        for window in &mut self.windows {
            let Show::Include(include) = &mut window.what else {
                continue;
            };
            if include.silent && include.found.is_some() {
                if include.hints().is_empty() {
                    go_on = Some(window.key.clone());
                } else {
                    include.silent = false;
                }
            }
        }
        if let Some(key) = go_on {
            self.click_include(&key, "include.confirm");
        }
    }

    pub(super) fn click_include(&mut self, key: &str, id: &str) {
        let Some(Show::Include(include)) = self.window_mut(key).map(|window| &mut window.what)
        else {
            return;
        };
        match id {
            "include.encrypted" => {
                include.encrypted = !include.encrypted;
                include.touched = true;
            }
            "include.encrypt-found" => include.encrypt_found = !include.encrypt_found,
            "include.confirm" if include.is_ready() => {
                let include = include.clone();
                self.close(key);
                self.include(&include);
            }
            "include.cancel" => self.close(key),
            id => {
                let name = id.strip_prefix("include.computer.");
                for computer in include
                    .computers
                    .iter_mut()
                    .filter(|c| Some(c.name.as_str()) == name)
                {
                    computer.ticked = !computer.ticked;
                }
            }
        }
    }

    fn include(&mut self, include: &Include) {
        let computers = if include.computers.iter().all(|computer| computer.ticked) {
            Computers::All
        } else {
            let ticked = include.computers.iter().filter(|computer| computer.ticked);
            Computers::Only(ticked.map(|computer| computer.name.clone()).collect())
        };
        let switch = |path: String, encrypted| Change::SetFile {
            path,
            include: Some(true),
            encrypted: Some(encrypted),
            computers: computers.clone(),
        };
        let mut changes: Vec<Change> = include
            .paths
            .iter()
            .filter_map(|path| self.home.short(path))
            .map(|path| switch(path, include.encrypted))
            .collect();
        if !include.encrypted && include.encrypt_found {
            let inside = include.found_inside();
            changes.extend(
                inside
                    .into_iter()
                    .filter_map(|path| self.home.short(path))
                    .map(|path| switch(path, true)),
            );
        }
        self.apply(&include.paths, changes);
    }

    // Moving files along with their rules.

    /// The profile's entries follow a file that got another name or place.
    pub(super) fn entries_follow(&mut self, from: &Path, to: &Path) {
        let (Some(old), Some(new)) = (self.home.short(from), self.home.short(to)) else {
            self.entries_leave(from);
            return;
        };
        let before = self.state_of(from).1;
        // Without a profile to look at, the service finds out whether there is something to do.
        if self.rules.as_ref().is_none_or(|rules| rules.concerns(&old)) {
            let changes = vec![Change::Moved {
                from: old.clone(),
                to: new.clone(),
            }];
            self.apply(&[to.to_owned()], changes);
        }
        let has_own = self
            .rules
            .as_ref()
            .is_some_and(|rules| rules.has_entry(&old));
        let after = self.state_of(to).1;
        if !has_own && matches!(before, Repo::Encrypted | Repo::LeftOut) && after == Repo::Included
        {
            self.warn_of_reading(to, before);
        }
    }

    /// What others couldn't read, they can't read in a copy either. So a copy takes along what says that a file is encrypted
    /// or stays out, wherever its new place alone would put it into the repository for everybody.
    pub(super) fn copies_stay_closed(&mut self, copies: Vec<(PathBuf, PathBuf)>) {
        let Some(rules) = &self.rules else {
            // Looked at again as soon as somebody knows.
            self.unchecked.extend(copies);
            return;
        };
        let mut new = rules.clone();
        let mut changes = Vec::new();
        let mut closed = Vec::new();
        for (from, to) in &copies {
            let (Some(old), Some(place)) = (self.home.short(from), self.home.short(to)) else {
                continue;
            };
            let around = rules.repo(&place);
            if !around.is_in() {
                continue;
            }
            // What was never in the repository goes along with its new folder, like everything in there.
            let itself = Some(old.clone()).filter(|old| rules.repo(old) != Repo::No);
            let inside = rules.entries_at(&old).into_iter().map(|(entry, _)| entry);
            for path in itself.into_iter().chain(inside) {
                let Some(rest) = path.trim_end_matches('/').strip_prefix(&*old) else {
                    continue;
                };
                let target = format!("{place}{rest}");
                let wanted = around.more_closed(rules.repo(&path));
                if new.repo(&target).is_as_closed(wanted) {
                    continue;
                }
                let rule = doma_profile::FileRule {
                    include: wanted.is_in(),
                    encrypted: wanted == Repo::Encrypted,
                };
                new.files.insert(target.clone(), rule);
                closed.extend(self.home.long(&target));
                changes.push(Change::SetFile {
                    path: target,
                    include: Some(rule.include),
                    encrypted: rule.include.then_some(rule.encrypted),
                    computers: Computers::All,
                });
            }
        }
        if changes.is_empty() {
            return;
        }
        let names: Vec<String> = closed.iter().map(|path| name_of(path)).collect();
        self.closing.push((words::those(&names), closed.clone()));
        self.apply(&closed, changes);
    }

    pub(super) fn take_closing(&mut self, about: &str) -> Option<Vec<PathBuf>> {
        let at = self.closing.iter().position(|(name, _)| name == about)?;
        Some(self.closing.remove(at).1)
    }

    /// The profile couldn't be changed, so others can read a copy of something that they can't.
    pub(super) fn copies_stayed_open(&mut self, copies: Vec<PathBuf>, why: &str) {
        let names: Vec<String> = copies.iter().map(|path| name_of(path)).collect();
        let (goes, it) = if copies.len() == 1 {
            ("goes", "it")
        } else {
            ("go", "them")
        };
        self.alert(
            None,
            Alert {
                title: "In your repo".into(),
                icon: "warn",
                text: format!("{} {goes} along when you share.", words::names(&names)),
                more: format!(
                    "Others can't read what you copied, but they can read the copy, like everything around it. {}",
                    sentence(why)
                ),
                buttons: vec![
                    AlertButton::plain("Leave it", Then::Nothing),
                    AlertButton::plain(
                        &format!("Take {it} out"),
                        Then::SetFiles(copies.clone(), false),
                    ),
                    AlertButton::main(&format!("Encrypt {it}"), Then::SetFiles(copies, true)),
                ],
            },
        );
    }

    /// A file that others couldn't read got into a folder that they can.
    fn warn_of_reading(&mut self, path: &Path, before: Repo) {
        let name = name_of(path);
        let was = if before == Repo::Encrypted {
            "was encrypted"
        } else {
            "wasn't in your repo"
        };
        let folder = path
            .parent()
            .map(|folder| self.home.whereabouts(folder))
            .unwrap_or_default();
        self.alert(
            None,
            Alert {
                title: "In your repo".into(),
                icon: "warn",
                text: format!("{name} goes along when you share."),
                more: format!(
                    "It {was} before. Everything in {folder} is in your repo, for others to read."
                ),
                buttons: vec![
                    AlertButton::plain("Leave it", Then::Nothing),
                    AlertButton::plain("Take it out", Then::SetFiles(vec![path.to_owned()], false)),
                    AlertButton::main("Encrypt it", Then::SetFiles(vec![path.to_owned()], true)),
                ],
            },
        );
    }

    /// Something left the home folder or went into the Trash, so its entries would name a file that is gone.
    pub(super) fn entries_leave(&mut self, path: &Path) {
        let (Some(rules), Some(short)) = (&self.rules, self.home.short(path)) else {
            return;
        };
        let entries = rules.entries_at(&short);
        let kept = rules.kept_at(&short);
        let changes = entries
            .into_iter()
            .map(|(path, _)| Change::SetFile {
                path,
                include: None,
                encrypted: None,
                computers: Computers::All,
            })
            .collect();
        self.apply(&[path.to_owned()], changes);
        for folder in kept {
            self.ask(Ask::StopKeeping(folder));
        }
    }

    // Earlier versions.

    pub(super) fn show_earlier(&mut self, key: &str) {
        let Some(path) = self.chosen(key).into_iter().next() else {
            return;
        };
        let Some(short) = self.home.short(&path) else {
            return;
        };
        let turn = self.turn();
        self.ask(Ask::Status);
        self.ask(Ask::Versions {
            path: short.clone(),
            turn,
        });
        self.windows
            .retain(|window| !matches!(window.what, Show::Earlier(_)));
        self.windows.push(Window {
            key: "earlier".into(),
            parent: Some(key.to_owned()),
            what: Show::Earlier(Earlier {
                unsaved: None,
                path,
                short,
                versions: None,
                selected: 0,
                busy: false,
                turn,
            }),
        });
    }

    /// Whether a file has changes that nobody has committed. The status names the copies in the repository.
    fn has_changes(&self, short: &str) -> bool {
        let rest = short.strip_prefix("~/").unwrap_or(short);
        let (plain, encrypted) = (format!("home/{rest}"), format!("home/{rest}.age"));
        self.uncommitted
            .iter()
            .any(|file| file == short || file.ends_with(&plain) || file.ends_with(&encrypted))
    }

    /// The changes that aren't committed are known, or known again. An open window says what they mean for its file.
    pub(super) fn changes_known(&mut self) {
        let Some(short) = self.earlier_of().map(String::from) else {
            return;
        };
        let has = self.has_changes(&short);
        for window in &mut self.windows {
            if let Show::Earlier(earlier) = &mut window.what {
                earlier.unsaved = Some(has);
            }
        }
    }

    /// Something was edited or committed while the window is open.
    pub(super) fn look_for_changes(&mut self) {
        if self.earlier_of().is_some() {
            self.ask(Ask::Status);
        }
    }

    fn earlier_of(&self) -> Option<&str> {
        self.windows.iter().find_map(|window| match &window.what {
            Show::Earlier(earlier) => Some(earlier.short.as_str()),
            _ => None,
        })
    }

    pub(super) fn has_versions(&mut self, turn: u64, result: Result<Vec<Version>, String>) {
        for window in &mut self.windows {
            if let Show::Earlier(earlier) = &mut window.what
                && earlier.turn == turn
            {
                earlier.versions = Some(result.clone().map_err(|why| sentence(&why)));
            }
        }
    }

    pub(super) fn click_earlier(&mut self, key: &str, id: &str) {
        let Some(Show::Earlier(earlier)) = self.window_mut(key).map(|window| &mut window.what)
        else {
            return;
        };
        match id {
            "earlier.restore" => {
                let Some(Ok(versions)) = &earlier.versions else {
                    return;
                };
                if let Some(version) = versions.get(earlier.selected).filter(|_| !earlier.busy) {
                    let ask = Ask::BringBack {
                        path: earlier.short.clone(),
                        version: version.id.clone(),
                    };
                    earlier.busy = true;
                    self.ask(ask);
                }
            }
            "earlier.cancel" => self.close(key),
            id => {
                if let Some(at) = id
                    .strip_prefix("earlier.version.")
                    .and_then(|at| at.parse().ok())
                {
                    earlier.selected = at;
                }
            }
        }
    }

    /// A double-click on a row of a list that has no folder behind it.
    pub fn open_row(&mut self, key: &str, row: usize) {
        self.select(key, [OsString::from(row.to_string())]);
        if matches!(
            self.window(key).map(|window| &window.what),
            Some(Show::Earlier(_))
        ) {
            self.click(key, "earlier.restore");
        }
    }

    pub(super) fn has_brought_back(&mut self, path: &str, result: Result<String, String>) {
        let keys: Vec<String> = self
            .windows
            .iter()
            .filter(
                |window| matches!(&window.what, Show::Earlier(earlier) if earlier.short == path),
            )
            .map(|window| window.key.clone())
            .collect();
        match result {
            Ok(new) => {
                for key in keys {
                    self.close(&key);
                }
                if let Some(new) = self.home.long(&new) {
                    self.appears(&new);
                }
            }
            Err(why) => {
                for window in &mut self.windows {
                    if let Show::Earlier(earlier) = &mut window.what {
                        earlier.busy = false;
                    }
                }
                let name = keep::short_name(path);
                self.sorry(
                    &format!("Earlier versions of {name}"),
                    format!("{name} is as it was."),
                    &sentence(&why),
                );
            }
        }
    }
}
