//! Hides the types of an app, so that everything else in the toolkit is compiled once.

use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use doma_desktop::{ToCompositor, ToProgram, WindowAction};
use serde_json::Value;

use crate::{
    app::{App, Cx, Holds, Mailbox, Menu, MenuItem, Start, ViewCx, Waker, WindowSpec, Wish},
    collections::Carried,
    event::Event,
    geometry::Point,
    view::View,
};

/// A wish without the type of the app's messages.
#[derive(Debug)]
pub(crate) enum Wanted {
    After {
        time: Duration,
        token: u64,
    },
    Copy(Carried),
    CopyPrivate(crate::app::PrivateText),
    OfferMarked(String),
    Ring(String),
    MoveWindow(String),
    Sound(&'static str),
    PasteFiles {
        window: String,
    },
    Paste {
        window: String,
        id: String,
    },
    PasteAs {
        window: String,
        id: String,
        forms: &'static [&'static str],
        target: String,
        limit: u64,
    },
    ScrollBy {
        window: String,
        id: String,
        by: Point,
    },
    Handle {
        window: String,
        token: u64,
    },
    Focus {
        window: String,
        id: String,
    },
    Reveal {
        window: String,
        list: String,
        row: usize,
    },
    OpenMenu {
        window: String,
        id: String,
    },
    CloseMenus,
    Carry(Carried),
    Token {
        token: u64,
    },
    Window {
        window: String,
        action: WindowAction,
    },
    Desktop(Box<ToCompositor>),
    Preferences(Arc<Value>, Arc<Value>),
    Quit,
}

/// An app of any type.
pub(crate) trait AnyApp {
    fn windows(&self) -> Vec<WindowSpec>;
    fn view(&self, window: &str, cx: &ViewCx) -> View;
    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem>;
    fn more_commands(&self, window: &str) -> Vec<Menu>;
    fn not_yet(&self, window: &str) -> bool;
    fn row_of(&self, window: &str, list: &str, name: &str) -> Option<usize>;
    fn stays(&self) -> bool;
    fn outlives_desktop(&self) -> bool;
    fn save(&self) -> Value;
    fn preferences(&self) -> &Value;
    fn set_preferences(&mut self, value: &Value, now: jiff::ZonedDateTime) -> Vec<Wanted>;
    fn event(&mut self, event: Event, now: jiff::ZonedDateTime) -> Vec<Wanted>;
    fn desktop(&mut self, line: &ToProgram, now: jiff::ZonedDateTime) -> Vec<Wanted>;
    fn clipboard(&mut self, holds: Holds, now: jiff::ZonedDateTime) -> Vec<Wanted>;
    #[cfg(feature = "shell")]
    fn called(&mut self, files: Vec<String>, now: jiff::ZonedDateTime) -> Vec<Wanted>;
    /// Handles one message, if there is one.
    fn deliver(&mut self, now: jiff::ZonedDateTime) -> Option<Vec<Wanted>>;
    fn waiting(&self) -> usize;
    /// The time of a message asked for with `after` has come.
    fn due(&mut self, token: u64);
    /// The activation token that was asked for is here.
    fn token(&mut self, asked: u64, token: String);
    /// How much slow work is still running.
    fn running(&self) -> usize;
    fn set_waker(&self, wake: Waker);
}

pub(crate) struct Runner<A: App> {
    app: A,
    choices: Arc<Value>,
    mailbox: Arc<Mailbox<A::Msg>>,
    later: HashMap<u64, A::Msg>,
    tokens: HashMap<u64, Box<dyn FnOnce(String) -> A::Msg>>,
    next: u64,
}

impl<A: App> Runner<A> {
    pub fn start(
        make: impl FnOnce(Start, &mut Cx<A::Msg>) -> A,
        start: Start,
        preferences: &Value,
        now: jiff::ZonedDateTime,
    ) -> (Runner<A>, Vec<Wanted>) {
        let mailbox = Mailbox::new();
        let mut cx = Cx {
            mailbox: &mailbox,
            wishes: Vec::new(),
            now,
            preferences,
            changed_preferences: false,
        };
        let app = make(start, &mut cx);
        let wishes = cx.wishes;
        let mut runner = Runner {
            choices: Arc::new(app.preferences()),
            app,
            mailbox,
            later: HashMap::new(),
            tokens: HashMap::new(),
            next: 0,
        };
        let wanted = runner.take(wishes);
        (runner, wanted)
    }

    fn with(
        &mut self,
        now: jiff::ZonedDateTime,
        work: impl FnOnce(&mut A, &mut Cx<A::Msg>),
    ) -> Vec<Wanted> {
        let mut cx = Cx {
            mailbox: &self.mailbox,
            wishes: Vec::new(),
            now,
            preferences: &self.choices,
            changed_preferences: false,
        };
        work(&mut self.app, &mut cx);
        let changed = cx.changed_preferences;
        let wishes = cx.wishes;
        let mut wanted = self.take(wishes);
        if changed && !A::PREFERENCES.is_empty() {
            let after = self.app.preferences();
            if after != *self.choices {
                let before = std::mem::replace(&mut self.choices, Arc::new(after));
                wanted.push(Wanted::Preferences(before, self.choices.clone()));
            }
        }
        wanted
    }

    fn take(&mut self, wishes: Vec<Wish<A::Msg>>) -> Vec<Wanted> {
        wishes
            .into_iter()
            .map(|wish| match wish {
                Wish::After { time, message } => {
                    let token = self.next;
                    self.next += 1;
                    self.later.insert(token, message);
                    Wanted::After { time, token }
                }
                Wish::Copy(carried) => Wanted::Copy(carried),
                Wish::CopyPrivate(text) => Wanted::CopyPrivate(text),
                Wish::OfferMarked(text) => Wanted::OfferMarked(text),
                Wish::Ring(window) => Wanted::Ring(window),
                Wish::MoveWindow(window) => Wanted::MoveWindow(window),
                Wish::Sound(event) => Wanted::Sound(event),
                Wish::PasteFiles { window } => Wanted::PasteFiles { window },
                Wish::Paste { window, id } => Wanted::Paste { window, id },
                Wish::PasteAs {
                    window,
                    id,
                    forms,
                    target,
                    limit,
                } => Wanted::PasteAs {
                    window,
                    id,
                    forms,
                    target,
                    limit,
                },
                Wish::ScrollBy { window, id, by } => Wanted::ScrollBy { window, id, by },
                Wish::Handle { window, make } => {
                    let token = self.next;
                    self.next += 1;
                    self.tokens.insert(token, make);
                    Wanted::Handle { window, token }
                }
                Wish::Focus { window, id } => Wanted::Focus { window, id },
                Wish::Reveal { window, list, row } => Wanted::Reveal { window, list, row },
                Wish::OpenMenu { window, id } => Wanted::OpenMenu { window, id },
                Wish::CloseMenus => Wanted::CloseMenus,
                Wish::Carry(carried) => Wanted::Carry(carried),
                Wish::Token(make) => {
                    let token = self.next;
                    self.next += 1;
                    self.tokens.insert(token, make);
                    Wanted::Token { token }
                }
                Wish::Window { window, action } => Wanted::Window { window, action },
                Wish::Desktop(line) => Wanted::Desktop(line),
                Wish::Quit => Wanted::Quit,
            })
            .collect()
    }
}

impl<A: App> AnyApp for Runner<A> {
    fn windows(&self) -> Vec<WindowSpec> {
        self.app.windows()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        self.app.view(window, cx)
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        self.app.menu(window, id)
    }

    fn more_commands(&self, window: &str) -> Vec<Menu> {
        self.app.more_commands(window)
    }

    fn not_yet(&self, window: &str) -> bool {
        self.app.not_yet(window)
    }

    fn row_of(&self, window: &str, list: &str, name: &str) -> Option<usize> {
        self.app.row_of(window, list, name)
    }

    fn stays(&self) -> bool {
        self.app.stays_without_windows()
    }

    fn outlives_desktop(&self) -> bool {
        self.app.outlives_desktop()
    }

    fn save(&self) -> Value {
        self.app.save()
    }

    fn preferences(&self) -> &Value {
        &self.choices
    }

    fn set_preferences(&mut self, value: &Value, now: jiff::ZonedDateTime) -> Vec<Wanted> {
        let mut cx = Cx {
            mailbox: &self.mailbox,
            wishes: Vec::new(),
            now,
            preferences: value,
            changed_preferences: false,
        };
        self.app.set_preferences(&mut cx);
        // Use the app's serialization of its defaults as the next baseline.
        // Reading a sparse profile must never write all those defaults back.
        self.choices = Arc::new(self.app.preferences());
        self.take(cx.wishes)
    }

    fn event(&mut self, event: Event, now: jiff::ZonedDateTime) -> Vec<Wanted> {
        self.with(now, |app, cx| app.event(event, cx))
    }

    fn desktop(&mut self, line: &ToProgram, now: jiff::ZonedDateTime) -> Vec<Wanted> {
        self.with(now, |app, cx| app.desktop(line, cx))
    }

    fn clipboard(&mut self, holds: Holds, now: jiff::ZonedDateTime) -> Vec<Wanted> {
        self.with(now, |app, cx| app.clipboard(holds, cx))
    }

    #[cfg(feature = "shell")]
    fn called(&mut self, files: Vec<String>, now: jiff::ZonedDateTime) -> Vec<Wanted> {
        self.with(now, |app, cx| app.called(files, cx))
    }

    fn deliver(&mut self, now: jiff::ZonedDateTime) -> Option<Vec<Wanted>> {
        let message = self.mailbox.take()?;
        Some(self.with(now, |app, cx| app.message(message, cx)))
    }

    fn waiting(&self) -> usize {
        self.mailbox.len()
    }

    fn due(&mut self, token: u64) {
        if let Some(message) = self.later.remove(&token) {
            self.mailbox.put(message);
        }
    }

    fn token(&mut self, asked: u64, token: String) {
        if let Some(make) = self.tokens.remove(&asked) {
            self.mailbox.put(make(token));
        }
    }

    fn running(&self) -> usize {
        self.mailbox.running.load(Ordering::SeqCst)
    }

    fn set_waker(&self, wake: Waker) {
        // The first one stays: an app has only one interface.
        let _ = self.mailbox.wake.set(wake);
    }
}
