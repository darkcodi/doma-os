//! What `Undo` and `Redo` go through.

/// More steps than anybody goes back.
const MOST: usize = 400;

/// One change of a text: at this byte, one piece took the place of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Step {
    pub at: usize,
    pub removed: String,
    pub added: String,
    /// The selection before it, as anchor and cursor.
    pub before: (usize, usize),
    /// The number of the text after it, see [`History::state`].
    pub state: u64,
}

/// What kind of change it was. Letters typed one after the other are one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Typing,
    /// With `Backspace`.
    Erasing,
    /// With `Delete`.
    Deleting,
    Other,
}

#[derive(Debug, Clone, Default)]
pub(super) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The next change of this kind belongs to the last step.
    open: Option<Kind>,
    /// Counts changes, and gives each state of the text a number.
    count: u64,
    /// The number of the text before the first step.
    first: u64,
}

impl History {
    /// The same number means the same text. It is another one after a change, and the old one after `Undo`.
    pub fn state(&self) -> u64 {
        self.undo.last().map_or(self.first, |step| step.state)
    }

    pub fn add(&mut self, mut step: Step, kind: Kind) {
        self.count += 1;
        step.state = self.count;
        self.redo.clear();
        let goes_on = self.open == Some(kind);
        self.open = Some(kind);
        if goes_on
            && let Some(last) = self.undo.last_mut()
            && join(last, &step, kind)
        {
            last.state = step.state;
            return;
        }
        if self.undo.len() == MOST {
            self.first = self.undo.remove(0).state;
        }
        self.undo.push(step);
    }

    /// The cursor moved: what is typed now is a step of its own.
    pub fn pause(&mut self) {
        self.open = None;
    }

    /// The step to take back.
    pub fn undo(&mut self) -> Option<Step> {
        self.open = None;
        let step = self.undo.pop()?;
        self.redo.push(step.clone());
        Some(step)
    }

    /// The step to do again.
    pub fn redo(&mut self) -> Option<Step> {
        self.open = None;
        let step = self.redo.pop()?;
        self.undo.push(step.clone());
        Some(step)
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn forget(&mut self) {
        *self = History {
            count: self.count + 1,
            first: self.count + 1,
            ..History::default()
        };
    }
}

/// Adds a change to the step before it, if a person would take back both at once.
fn join(last: &mut Step, next: &Step, kind: Kind) -> bool {
    match kind {
        Kind::Typing => {
            let new_word = last.added.ends_with(char::is_whitespace)
                && !next.added.starts_with(char::is_whitespace);
            let follows = last.at + last.added.len() == next.at && next.removed.is_empty();
            if !follows || new_word || next.added.contains('\n') {
                return false;
            }
            last.added.push_str(&next.added);
        }
        Kind::Erasing if last.added.is_empty() && next.at + next.removed.len() == last.at => {
            last.removed.insert_str(0, &next.removed);
            last.at = next.at;
        }
        Kind::Deleting if last.added.is_empty() && next.at == last.at => {
            last.removed.push_str(&next.removed);
        }
        _ => return false,
    }
    true
}
