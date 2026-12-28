//! What shows on several displays: only the first one, the same on all, one large desktop, or only the others. The compositor does
//! it, and the profile remembers it for the displays that are plugged in together.
//!
//! `Super+P` opens a [list](Choosing) with the four, on what shows now. As long as `Super` is held, each further `P` goes to the
//! next one, and letting go takes it. After a single press nothing is taken, and the list stays until one is chosen. The key with
//! a projector on it can't be held at all, and many of them send `Super+P` and let go at once.
//!
//! What makes a display dark is on trial first, and the taskbar asks whether it stays, also if somebody has chosen it in Display
//! Properties. The compositor goes back by itself, whether the taskbar is still there or not.

use doma_desktop::several::{SECONDS, Several, returns_in};
use doma_profile::{Change, Projection};

use super::{Order, Sent, Taskbar};

/// What the compositor says about the displays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Together {
    pub several: Several,
    /// Those that are parts of the desktop, the one with the taskbar first.
    pub parts: Vec<String>,
    /// Those that show the same as the first one.
    pub copies: Vec<String>,
    /// So many seconds are left to say that what shows now stays.
    pub trial: Option<u32>,
}

/// The list while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choosing {
    pub chosen: Projection,
    /// `Super` is down.
    held: bool,
    /// So many keys have come since it went down: `P`, or an arrow. With the second one, somebody goes through the list, and
    /// letting go takes what is chosen.
    keys: u32,
}

/// The question whether something stays that has made a display dark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staying {
    pub text: String,
    pub left: u32,
    pub of: u32,
    /// It was answered, and the compositor hasn't said so yet.
    pub busy: bool,
}

impl Taskbar {
    /// `Super+P`, or the key with a projector on it, which holds nothing.
    pub(super) fn project_key(&mut self, held: bool) {
        match &self.choosing {
            Some(choosing) => {
                let keys = choosing.keys + u32::from(held && choosing.held);
                self.project_step(true);
                if let Some(choosing) = &mut self.choosing {
                    choosing.keys = keys;
                }
            }
            None => {
                let chosen = self.together.several.show();
                self.choosing = Some(Choosing {
                    chosen,
                    held,
                    keys: held.into(),
                });
            }
        }
    }

    /// The list behind `Super+P`, while it is open.
    pub fn choosing(&self) -> Option<&Choosing> {
        self.choosing.as_ref()
    }

    pub fn together(&self) -> &Together {
        &self.together
    }

    /// The next one in the list, or the one before. With a single display, the first one is the only one.
    pub fn project_step(&mut self, down: bool) {
        let all = Projection::ALL;
        if let Some(choosing) = &mut self.choosing
            && !self.together.several.is_alone()
        {
            let at = all.iter().position(|one| *one == choosing.chosen);
            let by = if down { 1 } else { all.len() - 1 };
            choosing.chosen = all[(at.unwrap_or(0) + by) % all.len()];
            choosing.keys += u32::from(choosing.held);
        }
    }

    /// `Super` went down or was let go, while the list is open.
    pub fn project_held(&mut self, held: bool) -> Vec<Sent> {
        match &mut self.choosing {
            Some(choosing) if choosing.held != held => {
                let (chosen, keys) = (choosing.chosen, std::mem::take(&mut choosing.keys));
                choosing.held = held;
                match !held && keys > 1 {
                    true => self.project(chosen),
                    false => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// Closes the list and leaves everything as it is.
    pub fn project_nothing(&mut self) {
        self.choosing = None;
    }

    /// Closes the list and shows this from now on, whenever the same displays are plugged in.
    pub fn project(&mut self, show: Projection) -> Vec<Sent> {
        self.choosing = None;
        let several = &self.together.several;
        if several.is_alone() || several.show() == show {
            return Vec::new();
        }
        let seconds = several.goes_dark(show).then_some(SECONDS);
        let mut sent = vec![self.send(Order::Project(show, seconds))];
        // What is on trial is written after a yes.
        if seconds.is_none() {
            sent.extend(self.remember(show));
        }
        sent
    }

    /// Writes to the profile what shows on these displays.
    fn remember(&mut self, show: Projection) -> Option<Sent> {
        self.unwritten = Some((self.together.several.names(), show));
        self.write_projection()
    }

    /// Right after the start nobody knows yet which computer this is, and the compositor has shown it already. So it waits.
    pub(super) fn write_projection(&mut self) -> Option<Sent> {
        let computer = self.known.status.as_ref()?.computer.clone()?;
        let (displays, show) = self.unwritten.take()?;
        let change = Change::SetProjection {
            computer,
            displays,
            show,
        };
        Some(self.send(Order::Apply(vec![change])))
    }

    /// Displays were plugged in or out, or show something else.
    pub(super) fn displays_are(&mut self, together: Together) -> Vec<Sent> {
        let before = std::mem::replace(&mut self.together, together);
        let several = &self.together.several;
        if let Some(choosing) = &mut self.choosing
            && before.several.names() != several.names()
        {
            // What was chosen was meant for other displays.
            choosing.chosen = several.show();
        }
        let show = several.show();
        let names = |together: &Together| {
            let names = together.several.names();
            Projection::of(names.iter().map(String::as_str))
        };
        let same = names(&before) == names(&self.together);
        let asked = self.staying.take();
        // One of them came or went, or a lid did. So what somebody would say yes to isn't there any more.
        if asked.is_some() && self.together.trial.is_some() && !same {
            return vec![self.send(Order::DropDisplays)];
        }
        let kept = asked.and_then(|asked| asked.answer).filter(|_| same);
        match self.together.trial {
            Some(left) => {
                let answer = kept.filter(|_| before.several.show() == show);
                self.staying = Some(Asked { left, answer });
                Vec::new()
            }
            // Only the compositor knows whether the yes came in time.
            None if kept == Some(show) => self.remember(show).into_iter().collect(),
            None => Vec::new(),
        }
    }

    /// The question whether it stays, while it is open.
    pub fn staying(&self) -> Option<Staying> {
        let asked = self.staying.as_ref()?;
        Some(Staying {
            text: returns_in(asked.left),
            left: asked.left,
            of: asked.left.max(SECONDS),
            busy: asked.answer.is_some(),
        })
    }

    /// One second less for the answer. Returns whether there are more.
    pub fn staying_counts(&mut self) -> bool {
        let Some(asked) = &mut self.staying else {
            return false;
        };
        asked.left = asked.left.saturating_sub(1);
        asked.left > 0
    }

    /// What shows now stays, or goes back at once.
    pub fn stays(&mut self, yes: bool) -> Vec<Sent> {
        let show = self.together.several.show();
        match &mut self.staying {
            Some(asked) if asked.answer.is_none() => {
                asked.answer = yes.then_some(show);
                let order = match yes {
                    true => Order::KeepDisplays,
                    false => Order::DropDisplays,
                };
                vec![self.send(order)]
            }
            _ => Vec::new(),
        }
    }
}

/// What is known about the question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Asked {
    left: u32,
    /// The owner has said yes to this one.
    answer: Option<Projection>,
}
