//! What an app does with its own windows on the desktop, and the menu "Window" that is the same everywhere.

use doma_desktop::{ToCompositor, ToProgram, Topic, Window, WindowAction};

use super::{Host, Mark, Request};
use crate::{
    app::{Menu, MenuItem, MenuKind},
    event::What,
};

/// More would make the menu longer than the ones beside it.
const MOST: usize = 5;

/// The windows of all programs, as far as somebody asked for them.
#[derive(Default)]
pub(super) struct Others {
    windows: Vec<Window>,
    /// The compositor was asked, and tells every change from then on.
    asked: bool,
    /// The app asked too, and wants to hear it itself.
    app_asked: bool,
}

impl Others {
    /// Takes in a line about windows. False if it is about something else.
    fn hear(&mut self, line: &ToProgram) -> bool {
        match line {
            ToProgram::Windows { list } => self.windows = list.clone(),
            ToProgram::WindowChanged { window } => {
                match self.windows.iter_mut().find(|known| known.id == window.id) {
                    Some(known) => *known = window.clone(),
                    None => self.windows.push(window.clone()),
                }
            }
            ToProgram::WindowClosed { id } => self.windows.retain(|known| known.id != *id),
            _ => return false,
        }
        true
    }
}

impl Host {
    /// A line from the compositor.
    pub fn from_desktop(&mut self, line: &ToProgram) {
        if self.others.hear(line) {
            self.refill_menu();
            // An app that never asked isn't woken for windows it knows nothing about.
            if !self.others.app_asked {
                return;
            }
        }
        let time = self.clock.time();
        let wanted = self.app.desktop(line, time);
        self.changed();
        self.grant(wanted);
    }

    /// Another program wants this opened, or nothing but the app itself.
    #[cfg(feature = "shell")]
    pub fn called(&mut self, files: Vec<String>) {
        let time = self.clock.time();
        let wanted = self.app.called(files, time);
        self.changed();
        self.grant(wanted);
    }

    /// The app says something to the compositor.
    pub(super) fn to_desktop(&mut self, line: Box<ToCompositor>) {
        if let ToCompositor::Watch { what } = &*line
            && what.contains(&Topic::Windows)
        {
            (self.others.asked, self.others.app_asked) = (true, true);
        }
        self.requests.push(Request::Desktop(line));
    }

    /// Puts what the compositor knows into a menu that is about to open.
    pub(super) fn fill_in(&mut self, win: usize, items: Vec<MenuItem>) -> Vec<MenuItem> {
        if !items.iter().any(|item| item.kind == MenuKind::OtherWindows) {
            return items;
        }
        if !self.others.asked {
            self.others.asked = true;
            let what = vec![Topic::Windows];
            let line = Box::new(ToCompositor::Watch { what });
            self.requests.push(Request::Desktop(line));
        }
        let app = self.info.id;
        let title = &self.wins[win].spec.title;
        let windows = &self.others.windows;
        // Two windows of an app can have the same title. The menu is open in the active one.
        let own = windows
            .iter()
            .filter(|other| other.app == app && other.title == *title)
            .max_by_key(|other| other.active);
        let mut filled = Vec::with_capacity(items.len() + MOST);
        for item in items {
            if item.does == Some(WindowAction::Unstack) {
                let stacked = own.is_some_and(|own| {
                    let mate = |other: &Window| other.id != own.id && other.stack == own.stack;
                    own.stack.is_some() && windows.iter().any(mate)
                });
                if stacked {
                    filled.push(item);
                }
            } else if item.kind != MenuKind::OtherWindows {
                filled.push(item);
            } else if let Some(own) = own {
                let mut fits: Vec<&Window> = windows
                    .iter()
                    .filter(|other| other.id != own.id && other.workspace == own.workspace)
                    .filter(|other| other.parent.is_none())
                    .filter(|other| own.stack.is_none() || other.stack != own.stack)
                    .collect();
                // One line for each stack, with the name of the tab in front.
                fits.sort_by_key(|other| !other.visible);
                let mut seen = Vec::new();
                fits.retain(|other| match other.stack {
                    Some(stack) if seen.contains(&stack) => false,
                    Some(stack) => {
                        seen.push(stack);
                        true
                    }
                    None => true,
                });
                if !fits.is_empty() {
                    filled.push(MenuItem::heading(item.text));
                }
                filled.extend(fits.into_iter().take(MOST).map(|other| {
                    MenuItem::new(format!("{}.{}", item.id, other.id), other.title.as_str())
                        .does(WindowAction::StackOnto { onto: other.id })
                }));
            }
        }
        // Without a stack and without other windows, nothing follows the last line.
        while filled
            .last()
            .is_some_and(|item| item.kind == MenuKind::Line)
        {
            filled.pop();
        }
        filled
    }

    /// The menu "Window" is open, and windows came or went.
    fn refill_menu(&mut self) {
        let Some(open) = self.menus.first().filter(|menu| !menu.from_app) else {
            return;
        };
        let (owner, key) = (open.owner, open.owner_key);
        let Some(at) = self.at(owner) else { return };
        let menu = self.wins[at].element(key).and_then(|element| {
            let control = self.wins[at].elements[element].view.control.as_ref()?;
            control.menu().map(|menu: &Menu| menu.items.clone())
        });
        let Some(items) = menu else { return };
        let items = self.fill_in(at, items);
        if items == self.menus[0].items {
            return;
        }
        // What is marked stays marked, wherever it is now.
        let open = &self.menus[0];
        let marked = open.hot.and_then(|hot| open.items.get(hot));
        let hot = marked.and_then(|marked| items.iter().position(|item| item.id == marked.id));
        self.close_menus_from(1);
        self.menus[0].items = items;
        self.menus[0].hot = hot;
        if let Some(at) = self.at(self.menus[0].win) {
            self.wins[at].needs(Mark::State);
        }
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
