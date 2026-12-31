//! **Extract here**, **Extract to** and **Compress**. They are work like copying: with progress, a stop and an Undo.

use super::undo::{Done, Placed};
use super::*;
use crate::disk::archive::Refused;
use crate::disk::back::Like;
use crate::kinds;
use crate::rules::Repo;
use crate::words;
use doma_profile::{Change, Computers};

impl Explorer {
    /// The archives among what is selected. Empty if there is anything else.
    fn chosen_archives(&self, key: &str) -> Vec<PathBuf> {
        let Some(folder) = self.folder(key) else {
            return Vec::new();
        };
        let chosen = folder.chosen();
        let all = chosen
            .iter()
            .all(|entry| !entry.folder && kinds::is_archive(&entry.shown_name()));
        match all {
            true => self.chosen(key),
            false => Vec::new(),
        }
    }

    pub(super) fn extract_items(&self, key: &str) -> Vec<Item> {
        if self.chosen_archives(key).is_empty() {
            return Vec::new();
        }
        vec![
            Item::line(),
            Item::new("explorer.extract-here", "Extract here", ""),
            Item::new("explorer.extract-to", "Extract to…", ""),
        ]
    }

    /// Everything that is selected, each beside itself.
    pub(super) fn extract_here(&mut self, key: &str) {
        for archive in self.chosen_archives(key) {
            self.extract_beside(archive, Some(key));
        }
    }

    fn extract_beside(&mut self, archive: PathBuf, key: Option<&str>) {
        if let Some(into) = archive.parent().map(Path::to_owned) {
            self.extract(archive, into, None, key);
        }
    }

    pub(super) fn extract(
        &mut self,
        archive: PathBuf,
        into: PathBuf,
        password: Option<Password>,
        key: Option<&str>,
    ) {
        let work = self.turn();
        self.works.insert(
            work,
            Work {
                kind: WorkKind::Extract,
                names: vec![name_of(&archive)],
                into: into.clone(),
                parent: key.map(String::from),
                ..Work::default()
            },
        );
        self.ask(Ask::Extract {
            work,
            archive,
            into,
            password,
            closed: Box::new(self.closed()),
        });
        self.wait_for(work);
    }

    /// Makes one ZIP of everything that is selected, in the folder of the window.
    pub(super) fn compress(&mut self, key: &str) {
        let items = self.chosen(key);
        let Some(into) = self.folder(key).map(|folder| folder.path.clone()) else {
            return;
        };
        let name = match items.as_slice() {
            [] => return,
            // The ending of a file says nothing about the ZIP. That of a folder is no ending.
            [one] if self.folder_is(key, one) => name_of(one),
            [one] => kinds::stem(&name_of(one)).0.to_owned(),
            _ => self.name_of_place(&Place::Folder(into.clone())),
        };
        let work = self.turn();
        self.works.insert(
            work,
            Work {
                kind: WorkKind::Compress,
                names: items.iter().map(|item| name_of(item)).collect(),
                into: into.clone(),
                parent: Some(key.to_owned()),
                ..Work::default()
            },
        );
        self.ask(Ask::Compress {
            work,
            items,
            into,
            name: format!("{name}.zip"),
        });
        self.wait_for(work);
    }

    fn folder_is(&self, key: &str, path: &Path) -> bool {
        let folder = self.folder(key);
        folder.is_some_and(|folder| {
            let mut chosen = folder.chosen().into_iter();
            chosen.any(|entry| entry.folder && folder.path.join(&entry.name) == path)
        })
    }

    /// A double-click on an archive that no app opens. The first time, it is a question. It stays one if something protected would lie open
    /// afterwards, because any program can have Explorer open a file.
    pub(super) fn open_archive(&mut self, archive: &Path) {
        if self.habits().extracts && self.closed().stays_closed_beside(archive) {
            return self.extract_beside(archive.to_owned(), None);
        }
        let name = name_of(archive);
        self.alert(
            None,
            Alert {
                title: name.clone(),
                icon: "question",
                text: format!("Extract {name} here?"),
                more: "What is in it goes into a folder beside the archive. From then on, a double-click on an archive does that without asking."
                    .into(),
                buttons: vec![
                    AlertButton::plain("Cancel", Then::Nothing),
                    AlertButton::main("Extract", Then::Extract(archive.to_owned())),
                ],
            },
        );
    }

    pub(super) fn extract_from_now_on(&mut self, archive: PathBuf, key: Option<&str>) {
        self.habits_mut().extracts = true;
        self.extract_beside(archive, key);
    }

    /// What **Undo** takes back of it.
    pub(super) fn made(kind: WorkKind, done: &Outcome) -> Option<Done> {
        let (from, to) = done.landed.first()?;
        let like: Option<Like> = done
            .like
            .iter()
            .find(|(path, _)| path == to)
            .map(|(_, l)| *l);
        let placed = Placed {
            from: from.clone(),
            ..Placed::new(to.clone(), like)
        };
        Some(match kind {
            WorkKind::Extract => Done::Extracted(placed),
            _ => Done::Compressed(placed),
        })
    }

    /// Nothing came out of it.
    pub(super) fn was_refused(&mut self, work: &Work, archive: PathBuf, why: Refused) {
        let parent = work.parent.clone();
        let (title, those) = (work.title(), words::those(&work.names));
        let does = match work.kind {
            WorkKind::Compress => "compressed",
            _ => "extracted",
        };
        let were = if work.names.len() == 1 {
            "wasn't"
        } else {
            "weren't"
        };
        match why {
            Refused::Stopped => {}
            Refused::Password { wrong } => {
                let turn = self.turn();
                let what = Show::Unlock(Unlock {
                    what: Locked::Archive {
                        archive,
                        into: work.into.clone(),
                    },
                    title: those,
                    password: Password::default(),
                    problem: wrong.then(|| "That isn't its password.".into()),
                    busy: false,
                });
                let parent = parent.filter(|key| self.window(key).is_some());
                self.windows.push(Window {
                    key: format!("unlock-{turn}"),
                    parent,
                    what,
                });
            }
            Refused::Rar => self.alert(
                parent.as_deref(),
                Alert {
                    title,
                    icon: "warn",
                    text: format!("Doma can't extract {those}."),
                    more: "RAR is the format of one company, and Explorer doesn't know it.".into(),
                    buttons: vec![
                        AlertButton::plain("Open Software", Then::Software),
                        AlertButton::main("OK", Then::Nothing),
                    ],
                },
            ),
            Refused::Because(why) => {
                let text = format!("{those} {were} {does}.");
                self.alert(parent.as_deref(), Alert::note(title, text, sentence(&why)));
            }
        }
    }

    /// A ZIP is no more open than the most closed thing in it, as a copy is.
    pub(super) fn zip_stays_closed(&mut self, items: &[PathBuf], zip: &Path) {
        let (Some(rules), Some(place)) = (&self.rules, self.home.short(zip)) else {
            return;
        };
        let around = rules.repo(&place);
        if !around.is_in() {
            return;
        }
        let mut wanted = around;
        for item in items.iter().filter_map(|item| self.home.short(item)) {
            let inside = rules.entries_at(&item).into_iter().map(|(entry, _)| entry);
            for path in inside.chain([item.clone()]) {
                let own = rules.repo(&path);
                if own != Repo::No {
                    wanted = wanted.more_closed(own);
                }
            }
        }
        if around.is_as_closed(wanted) {
            return;
        }
        let change = Change::SetFile {
            path: place,
            include: Some(wanted.is_in()),
            encrypted: wanted.is_in().then_some(wanted == Repo::Encrypted),
            computers: Computers::All,
        };
        let closed = vec![zip.to_owned()];
        self.closing.push((name_of(zip), closed.clone()));
        self.apply(&closed, vec![change]);
    }
}
