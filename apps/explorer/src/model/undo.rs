//! What **Undo** takes back: new names, moves, copies, new folders, and what went to the Trash or came out of it.
//!
//! It is always the last step, wherever that was. A step that can't be taken back is remembered, too: **Undo** says so then,
//! instead of offering the step before, which is about something else.

use super::work::Whence;
use super::*;
use crate::disk::back::{Like, Older, Thing};
use crate::words;

/// Steps that can be taken back.
const MOST: usize = 20;

const NEW_FOLDER: &str = "Undo new folder";
const EXTRACT: &str = "Undo extract";
const COMPRESS: &str = "Undo compress";
pub(super) const ERASING: &str = "Can't undo erasing";
pub(super) const BRINGING_BACK: &str = "Can't undo bringing back";

/// Something that was done to files, and is over.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Done {
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    Moved(Vec<Placed>),
    /// New names for several at once, from where, to where.
    RenamedAll(Vec<(PathBuf, PathBuf)>),
    Copied(Vec<Placed>),
    Shortcuts(Vec<Placed>),
    NewFolder(PathBuf),
    NewFile(PathBuf),
    /// What came out of an archive, and an archive that was made.
    Extracted(Placed),
    Compressed(Placed),
    Trashed(Vec<Trashed>),
    /// Out of the Trash, and where it is now.
    PutBack(Vec<PathBuf>),
    /// It can't be taken back, and neither can anything before it. In the words of the menu.
    Final(&'static str),
}

/// One thing that was moved or copied.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Placed {
    pub from: PathBuf,
    pub to: PathBuf,
    /// What had its place.
    pub older: Option<Older>,
    /// The rules of its place before a move, if it brought others along.
    pub rules: Option<Option<String>>,
    /// What a copy looked like.
    pub like: Option<Like>,
}

/// What can be taken back.
#[derive(Debug, Default)]
pub(super) struct Undo {
    done: Vec<Done>,
    /// These are on their way out of the Trash again, so that isn't something new.
    back: Vec<Trashed>,
    /// The same for a new name, from and to.
    renaming: Option<(PathBuf, PathBuf)>,
    /// The same for the names of several.
    pub renaming_all: bool,
}

impl Explorer {
    /// Remembers what was done.
    pub(super) fn did(&mut self, done: Done) {
        let empty = match &done {
            Done::Moved(files) | Done::Copied(files) | Done::Shortcuts(files) => files.is_empty(),
            Done::Trashed(files) => files.is_empty(),
            Done::RenamedAll(files) => files.is_empty(),
            Done::PutBack(files) => files.is_empty(),
            Done::Renamed { .. }
            | Done::NewFolder(_)
            | Done::NewFile(_)
            | Done::Extracted(_)
            | Done::Compressed(_)
            | Done::Final(_) => false,
        };
        if empty {
            return;
        }
        if matches!(done, Done::Final(_)) {
            self.undo.done.clear();
        } else if self.undo.done.len() >= MOST {
            self.undo.done.remove(0);
        }
        self.undo.done.push(done);
    }

    /// What **Undo** says, and whether it can.
    pub fn undo_words(&self) -> (&'static str, bool) {
        // Another step on top of one that isn't finished would find files where they don't belong.
        let takes_back = |work: &Work| work.undoes.is_some() || work.whence == Whence::Undo;
        let busy = self.undo.renaming.is_some()
            || self.undo.renaming_all
            || !self.undo.back.is_empty()
            || self.works.values().any(takes_back);
        match self.undo.done.last() {
            None => ("Undo", false),
            Some(Done::Final(why)) => (why, false),
            Some(done) => (done.words(), !busy),
        }
    }

    /// The same as a line in a menu.
    pub(super) fn undo_item(&self, keys: &'static str) -> Item {
        let (words, can) = self.undo_words();
        Item::new("explorer.undo-last", words, keys).only_if(can)
    }

    pub(super) fn undo_last(&mut self, key: &str) {
        if !self.undo_words().1 {
            return;
        }
        let Some(done) = self.undo.done.pop() else {
            return;
        };
        let words = done.words();
        match done {
            Done::Final(_) => {}
            Done::Renamed { from, to } => {
                self.undo.renaming = Some((to.clone(), from.clone()));
                self.ask(Ask::Rename { from: to, to: from });
            }
            Done::RenamedAll(pairs) => {
                self.undo.renaming_all = true;
                let back = pairs.into_iter().map(|(from, to)| (to, from));
                self.ask(Ask::RenameBack(back.collect()));
            }
            Done::Moved(files) => {
                let (kept, files): (Vec<_>, Vec<_>) =
                    files.into_iter().partition(|file| self.has_kept(&file.to));
                self.move_kept_back(kept);
                self.take_back(WorkKind::Move, files, words, key);
            }
            Done::Copied(files) | Done::Shortcuts(files) => {
                self.take_back(WorkKind::Trash, files, words, key)
            }
            Done::Extracted(made) | Done::Compressed(made) => {
                self.take_back(WorkKind::Trash, vec![made], words, key);
            }
            Done::NewFolder(folder) => {
                let new = Placed::new(folder, Some(Like::Empty));
                self.take_back(WorkKind::Trash, vec![new], words, key);
            }
            Done::NewFile(file) => {
                let new = Placed::new(file, None);
                self.take_back(WorkKind::Trash, vec![new], words, key);
            }
            Done::PutBack(files) => {
                let files = files.into_iter().map(|file| Placed::new(file, None));
                self.take_back(WorkKind::Trash, files.collect(), words, key);
            }
            Done::Trashed(items) => {
                self.undo.back.clone_from(&items);
                self.ask(Ask::PutBack(items));
            }
        }
    }

    /// Whether this new name takes one back. If so, it is over.
    pub(super) fn was_undo_of_name(&mut self, from: &Path, to: &Path) -> bool {
        let is_it = |(a, b): &mut (PathBuf, PathBuf)| a == from && b == to;
        self.undo.renaming.take_if(is_it).is_some()
    }

    /// The same for what came out of the Trash.
    pub(super) fn was_undo_of_trash<'a>(
        &mut self,
        items: impl Iterator<Item = &'a Trashed>,
    ) -> bool {
        let own = !self.undo.back.is_empty() && self.undo.back.iter().eq(items);
        if own {
            self.undo.back.clear();
        }
        own
    }

    fn take_back(&mut self, kind: WorkKind, files: Vec<Placed>, words: &'static str, key: &str) {
        let Some(first) = files.first() else { return };
        let into = first.from.parent().filter(|_| kind == WorkKind::Move);
        let into = into.map(Path::to_owned).unwrap_or_default();
        let things = files.iter().map(|file| Thing {
            is: file.to.clone(),
            was: (kind == WorkKind::Move).then(|| file.from.clone()),
            rules: self
                .rules_for_trash(&file.to)
                .filter(|_| kind == WorkKind::Trash),
            older: file.older.clone(),
            like: file.like,
        });
        let things = things.collect();
        let work = self.turn();
        self.works.insert(
            work,
            Work {
                kind,
                names: files.iter().map(|file| name_of(&file.to)).collect(),
                into,
                parent: Some(key.to_owned()),
                undoes: Some((words, files)),
                ..Work::default()
            },
        );
        self.ask(Ask::TakeBack { work, things });
        self.wait_for(work);
    }

    /// Files are where they were before the last step, and their rules follow.
    pub(super) fn taken_back(&mut self, kind: WorkKind, files: &[Placed], done: &Outcome) {
        let files: HashMap<&Path, &Placed> = files.iter().map(|f| (&*f.to, f)).collect();
        let restored: BTreeSet<&PathBuf> = done.restored.iter().collect();
        for (is, was) in &done.landed {
            let has_older = restored.contains(is);
            // The rules of a place stay there if what had it before is back.
            if kind == WorkKind::Trash {
                if !has_older {
                    if let Some(above) = is.parent() {
                        self.leave_folders_in(is, &Place::Folder(above.to_owned()));
                    }
                    self.entries_leave(is);
                }
                continue;
            }
            let rules = files.get(&**is).and_then(|file| file.rules.as_ref());
            if !has_older || rules.is_some() {
                self.entries_follow(is, was);
            }
            if let Some(Some(rules)) = rules.filter(|_| has_older) {
                self.rules_come_back(rules, is);
            }
            self.moved(is, was);
        }
        self.all_appear(&done.restored);
    }

    /// Something was changed since, and whoever takes it back may not know that.
    pub(super) fn say_what_has_changed(
        &mut self,
        parent: Option<&str>,
        words: &str,
        changed: &[PathBuf],
    ) {
        let names: Vec<String> = changed.iter().map(|path| name_of(path)).collect();
        let text = words::names(&names);
        let (text, more) = match names.as_slice() {
            [] => return,
            [_] if words == NEW_FOLDER => (
                format!("{text} wasn't empty any more."),
                "It is in the Trash, with everything in it.",
            ),
            [_] => (
                format!("{text} was changed after it was {}.", was_made(words)),
                "It is in the Trash, with the changes.",
            ),
            _ => (
                format!("{text} were changed after they were copied."),
                "They are in the Trash, with the changes.",
            ),
        };
        self.alert(parent, Alert::note(words.into(), text, more.into()));
    }
}

/// How something got there that this takes back.
pub(super) fn was_made(words: &str) -> &'static str {
    match words {
        EXTRACT => "extracted",
        COMPRESS => "made",
        _ => "copied",
    }
}

impl Done {
    fn words(&self) -> &'static str {
        match self {
            Done::Renamed { .. } | Done::RenamedAll(_) => "Undo rename",
            Done::Moved(_) => "Undo move",
            Done::Copied(_) => "Undo copy",
            Done::Shortcuts(_) => "Undo create shortcut",
            Done::NewFolder(_) => NEW_FOLDER,
            Done::NewFile(_) => "Undo new text file",
            Done::Extracted(_) => EXTRACT,
            Done::Compressed(_) => COMPRESS,
            Done::Trashed(_) => "Undo delete",
            Done::PutBack(_) => "Undo put back",
            Done::Final(why) => why,
        }
    }
}

impl Placed {
    /// Something that was nowhere before.
    pub fn new(to: PathBuf, like: Option<Like>) -> Self {
        Placed {
            from: PathBuf::new(),
            to,
            older: None,
            rules: None,
            like,
        }
    }
}
