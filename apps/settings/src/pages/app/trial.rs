//! **Unfinished.** The designs that the owner chooses from. When that is done, one of each stays, and this file goes.
//!
//! `DOMA_PROPERTIES=shortcut,buttons,tab` tries others on a virtual screen.

use std::cell::Cell;

/// The first tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum First {
    /// **General**, as for a program in Windows 2000.
    #[default]
    General,
    /// **Shortcut**, as for one in Windows 2000.
    Shortcut,
    /// **General** with the three places of an app, each with its button.
    Places,
}

/// Where the permissions are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rights {
    /// **Permissions**, **Internet**, **Folders** and **Programs**.
    Tabs,
    /// **Permissions**, with a button for each list.
    Buttons,
    /// **Permissions**, with all of them above and the chosen one below, as **Security** in Windows 2000.
    #[default]
    Below,
}

/// What an app has that can't be isolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Free {
    /// The first tab says so.
    #[default]
    Sentence,
    /// **Permissions** says so.
    Tab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Trial {
    pub first: First,
    pub rights: Rights,
    pub free: Free,
}

thread_local! {
    static CHOSEN: Cell<Option<Trial>> = const { Cell::new(None) };
}

impl Trial {
    pub fn now() -> Trial {
        CHOSEN.get().unwrap_or_else(|| {
            let named = std::env::var("DOMA_PROPERTIES").unwrap_or_default();
            let mut trial = Trial::default();
            for name in named.split(',') {
                match name.trim() {
                    "shortcut" => trial.first = First::Shortcut,
                    "places" => trial.first = First::Places,
                    "buttons" => trial.rights = Rights::Buttons,
                    "below" => trial.rights = Rights::Below,
                    "tab" => trial.free = Free::Tab,
                    _ => {}
                }
            }
            trial.choose();
            trial
        })
    }

    /// From now on, for everything on this thread.
    pub fn choose(self) {
        CHOSEN.set(Some(self));
    }
}
