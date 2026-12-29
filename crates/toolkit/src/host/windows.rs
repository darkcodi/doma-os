//! What an app does with its own windows on the desktop.

use doma_desktop::{ToCompositor, ToProgram};

use super::{Host, Request};
#[cfg(feature = "shell")]
use crate::runner::Wanted;
use crate::{app::MenuItem, event::What};

impl Host {
    /// A line from the compositor.
    pub fn hear(&mut self, line: &ToProgram) {
        if matches!(line, ToProgram::Lock { state } if state.is_covered()) {
            self.requests.push(Request::ForgetPrivate);
        }
        let time = self.clock.time();
        let wanted = self.app.desktop(line, time);
        self.changed();
        self.grant(wanted);
    }

    /// Another program wants this opened, or nothing but the app itself. Returns whether the app brings a window to the
    /// front by itself.
    #[cfg(feature = "shell")]
    pub fn called(&mut self, files: Vec<String>) -> bool {
        let time = self.clock.time();
        let wanted = self.app.called(files, time);
        let raises = wanted
            .iter()
            .any(|wanted| matches!(wanted, Wanted::Window { .. }));
        self.changed();
        self.grant(wanted);
        raises
    }

    /// The app says something to the compositor.
    pub(super) fn say(&mut self, line: Box<ToCompositor>) {
        self.requests.push(Request::Desktop(line));
    }

    /// Does what an item of a menu says: to the window itself, or by telling the app.
    pub(super) fn use_item(&mut self, win: usize, item: &MenuItem, target: &str) {
        match item.does {
            Some(action) => {
                let id = self.wins[win].id;
                self.requests.push(Request::Window(id, action));
            }
            None => self.tell(win, &item.id, target, What::Activate),
        }
    }
}
