//! A program wants to use a key. The vault of Doma Keys asks this through the guard.

use super::{allow_or_not, choices, facts, plain, said, sentence};
use crate::sheet::{Kind, Reply, Sheet};
use doma_guard::{Answer, Shown};
use serde_json::Value;

pub struct Key(pub Shown);

impl Kind for Key {
    fn sheet(&self) -> Sheet {
        let question = &self.0.question;
        let or = |own: &str, other: &str| if own.is_empty() { other } else { own }.to_owned();
        Sheet {
            title: or(&doma_guard::clean(&question.title, 60), "Doma Keys"),
            icon: or(&question.icon, "key"),
            head: sentence(&self.0) + ".",
            body: vec![facts(&self.0, false)],
            choices: choices(&self.0),
            buttons: allow_or_not(),
        }
    }

    fn click(&mut self, button: &str, choice: usize) -> Reply {
        said(button, choice)
    }

    fn closed(&self) -> Value {
        plain(Answer::No)
    }
}
