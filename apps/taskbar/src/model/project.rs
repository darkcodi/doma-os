//! What shows on several displays: only the first one, the same on all, one large desktop, or only the others. The compositor does
//! it, and the profile remembers it for the displays that are plugged in together.
//!
//! **The window for it belongs here.** For now, `Super+P` goes to the next one at once, in [`Taskbar::project_next`]. A window opens
//! there instead, shows [`Projection::ALL`] with [`Together::show`] chosen, and calls [`Taskbar::project`] with what somebody has
//! chosen.

use doma_profile::{Change, Projection};

use super::{Order, Sent, Taskbar};

/// The displays that are plugged in, if there are at least two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Together {
    /// What shows on them now.
    pub show: Projection,
    /// All of them by name, also those that are off.
    pub displays: Vec<String>,
}

impl Taskbar {
    /// `Super+P`. With a single display, there is nothing to choose.
    pub(super) fn project_next(&mut self) -> Vec<Sent> {
        match &self.together {
            Some(together) => self.project(together.show.next()),
            None => Vec::new(),
        }
    }

    /// Shows this from now on whenever the same displays are plugged in.
    pub(super) fn project(&mut self, show: Projection) -> Vec<Sent> {
        let Some(together) = &mut self.together else {
            return Vec::new();
        };
        // Whoever presses the key again before the displays have changed wants the one after that.
        together.show = show;
        let displays = together.displays.clone();
        let mut sent = vec![self.send(Order::Project(show))];
        let status = self.known.status.as_ref();
        if let Some(computer) = status.and_then(|status| status.computer.clone()) {
            let change = Change::SetProjection {
                computer,
                displays,
                show,
            };
            sent.push(self.send(Order::Apply(vec![change])));
        }
        sent
    }
}
