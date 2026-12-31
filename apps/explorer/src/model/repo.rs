//! **Include in repository** and **Encrypted**.

use super::*;
use crate::disk::inspect::Found;
use crate::words;
use doma_profile::{Change, Computers, looks_secret};

/// The question before something goes into the repository.
#[derive(Debug, Clone, PartialEq)]
pub struct Include {
    pub paths: Vec<PathBuf>,
    pub encrypted: bool,
    /// Whether the owner has touched the switch. After that, nobody else does.
    touched: bool,
    /// Encrypts the files inside of a folder that look like they hold keys, although the folder itself isn't encrypted.
    pub encrypt_found: bool,
    pub found: Option<Found>,
    /// One of the chosen files itself looks like it holds keys.
    pub looks_secret: bool,
    /// Only some programs may open one of them.
    pub is_protected: bool,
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
        if self.is_protected {
            hints.push(match self.paths.len() {
                1 => "This is protected, so only an encrypted copy goes into your repository. A program that takes the key of this computer can open it.".into(),
                _ => "Some of these are protected, so only encrypted copies of them go into your repository. A program that takes the key of this computer can open them.".to_string(),
            });
        } else if self.looks_secret {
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

    pub(super) fn apply(&mut self, paths: &[PathBuf], changes: Vec<Change>) {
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
        let is_protected = paths.iter().any(|path| self.has_protected(path));
        let turn = self.turn();
        let include = Include {
            silent: !by_name && !is_protected,
            encrypted: encrypted.unwrap_or(by_name || is_protected),
            touched: encrypted.is_some(),
            encrypt_found: true,
            found: None,
            looks_secret: by_name,
            is_protected,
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

    /// Nothing to say: a click is enough. Until that is known, there is only a moment to wait.
    pub(super) fn include_without_a_question(&mut self) {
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
            "include.confirm" => {
                let include = include.clone();
                self.close(key);
                self.include(&include);
            }
            "include.cancel" => self.close(key),
            _ => {}
        }
    }

    fn include(&mut self, include: &Include) {
        let switch = |path: String, encrypted| Change::SetFile {
            path,
            include: Some(true),
            encrypted: Some(encrypted),
            computers: Computers::All,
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
        self.protection_follows(from, to);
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

    /// The same for several that stay in their folder, so what is around them says the same as before.
    pub(super) fn entries_follow_all(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        let (mut away, mut there, mut paths) = (Vec::new(), Vec::new(), Vec::new());
        for (at, (from, to)) in pairs.iter().enumerate() {
            self.protection_follows(from, to);
            let (Some(old), Some(new)) = (self.home.short(from), self.home.short(to)) else {
                continue;
            };
            if self
                .rules
                .as_ref()
                .is_some_and(|rules| !rules.concerns(&old))
            {
                continue;
            }
            // One may have the old name of another. So all of them leave first, and none is taken for another.
            let Some(between) = self.home.short(&between(from, at)) else {
                continue;
            };
            away.push(Change::Moved {
                from: old,
                to: between.clone(),
            });
            there.push(Change::Moved {
                from: between,
                to: new,
            });
            paths.push(to.clone());
        }
        away.extend(there);
        self.apply(&paths, away);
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

    /// The profile couldn't be changed, so the repository has a copy in plain text of something that it hasn't like that.
    pub(super) fn copies_stayed_open(&mut self, copies: Vec<PathBuf>, why: &str) {
        let names: Vec<String> = copies.iter().map(|path| name_of(path)).collect();
        let (is, it) = if copies.len() == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        self.alert(
            None,
            Alert {
                title: "In your repo".into(),
                icon: "warn",
                text: format!("{} {is} in your repo without encryption.", words::names(&names)),
                more: format!(
                    "What you copied is encrypted there or stays out of it, but the copy is like everything around it. {}",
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

    /// A file that the repository didn't have in plain text got into a folder that it has like that.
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
                text: format!("{name} is in your repo without encryption."),
                more: format!(
                    "It {was} before. Everything in {folder} is in your repo, and whoever can read the repo can read it."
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
        let mut changes: Vec<_> = entries
            .into_iter()
            .map(|(path, _)| Change::SetFile {
                path,
                include: None,
                encrypted: None,
                computers: Computers::All,
            })
            .collect();
        changes.extend(
            rules
                .kept_files_at(&short)
                .into_iter()
                .map(|path| Change::KeepFile {
                    path,
                    keep: false,
                    computers: Computers::All,
                }),
        );
        self.apply(&[path.to_owned()], changes);
        for folder in kept {
            self.ask_to_stop_keeping(folder);
        }
    }
}
