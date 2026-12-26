//! What **Undo** takes back: new names, moves, copies, new folders, and what went to the Trash.

use super::*;

/// Steps that can be taken back.
const MOST: usize = 20;

/// Something that was done to files, and is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Done {
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    /// From where, to where.
    Moved(Vec<(PathBuf, PathBuf)>),
    Copied(Vec<PathBuf>),
    NewFolder(PathBuf),
    /// Where the files are in the Trash.
    Trashed(Vec<PathBuf>),
}

/// What can be taken back.
#[derive(Debug, Default)]
pub(super) struct Undo {
    done: Vec<Done>,
    /// Files in the Trash that go back as soon as somebody has read what is in there.
    pub back: Vec<PathBuf>,
    /// This is being taken back, so it isn't something new.
    pub renaming: Option<PathBuf>,
}

impl Explorer {
    /// Remembers what was done.
    pub(super) fn did(&mut self, done: Done) {
        let empty = match &done {
            Done::Moved(files) => files.is_empty(),
            Done::Copied(files) | Done::Trashed(files) => files.is_empty(),
            Done::Renamed { .. } | Done::NewFolder(_) => false,
        };
        if empty {
            return;
        }
        if self.undo.done.len() >= MOST {
            self.undo.done.remove(0);
        }
        self.undo.done.push(done);
    }

    /// What **Undo** says, or `None` if there is nothing to take back.
    pub fn undo_words(&self) -> Option<&'static str> {
        Some(match self.undo.done.last()? {
            Done::Renamed { .. } => "Undo rename",
            Done::Moved(_) => "Undo move",
            Done::Copied(_) => "Undo copy",
            Done::NewFolder(_) => "Undo new folder",
            Done::Trashed(_) => "Undo delete",
        })
    }

    pub(super) fn undo_last(&mut self, key: &str) {
        match self.undo.done.pop() {
            None => {}
            Some(Done::Renamed { from, to }) => {
                self.undo.renaming = Some(from.clone());
                self.ask(Ask::Rename { from: to, to: from });
            }
            Some(Done::Moved(files)) => self.move_back(files),
            Some(Done::Copied(files)) => self.throw_away_silently(files),
            Some(Done::NewFolder(folder)) => self.throw_away_silently(vec![folder]),
            Some(Done::Trashed(files)) => {
                self.undo.back = files;
                self.ask(Ask::Trash);
            }
        }
        tracing::debug!("took something back in {key}");
    }

    /// The Trash has been read, so it is known what goes back.
    pub(super) fn take_out_of_trash(&mut self) {
        let wanted = std::mem::take(&mut self.undo.back);
        if wanted.is_empty() {
            return;
        }
        let there = self.trash.iter().flatten();
        let items: Vec<Trashed> = there
            .filter(|item| wanted.contains(&item.trash.join("files").join(&item.file)))
            .cloned()
            .collect();
        if !items.is_empty() {
            self.ask(Ask::PutBack(items));
        }
    }
}
