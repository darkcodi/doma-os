//! Commits with keys in them are about to go to a server. `services/push-check` asks.
//!
//! In: `{"title":"Push to GitHub","head":"This commit has a key in it.","keys":[{"file":"src/config.rs","line":12,"key":"AWS_SECRET =
//! \"wJal...\""}],"to":"darkcodi/shop, which is public"}`
//!
//! Out: `{"answer":"show","key":0}` as often as somebody wants to see a line, and the window stays. Then `{"answer":"stop"}` or
//! `"push"`. Closing the window stops it.

use crate::sheet::{Button, Kind, Part, Reply, Sheet};
use doma_ask::words;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Push {
    title: String,
    head: String,
    /// At least one.
    keys: Vec<Key>,
    to: String,
    /// The owner has looked at a line. Notepad has it, so this window doesn't cover it any more.
    #[serde(skip)]
    looked: bool,
}

#[derive(Debug, Deserialize)]
struct Key {
    file: String,
    line: usize,
    key: String,
}

impl Key {
    fn place(&self) -> String {
        format!("{}, line {}", words::path(&self.file), self.line)
    }
}

impl Kind for Push {
    fn sheet(&self) -> Sheet {
        let to = ("Pushing to:".to_string(), words::path(&self.to));
        let body = match &self.keys[..] {
            [key] => {
                let file = ("File:".into(), key.place());
                let own = ("Key:".into(), words::path(&key.key));
                vec![Part::Facts(vec![file, own, to])]
            }
            keys => {
                let rows = keys.iter().map(|key| [key.place(), words::path(&key.key)]);
                let list = Part::List {
                    name: "Keys".into(),
                    heads: ["File".into(), "Key".into()],
                    rows: rows.collect(),
                };
                vec![list, Part::Facts(vec![to])]
            }
        };
        Sheet {
            title: words::path(&self.title),
            icon: "key-file".into(),
            head: words::path(&self.head),
            body,
            note: String::new(),
            buttons: vec![
                Button::new("stop", "Don't push").on_return(),
                Button::new("show", "Show the line"),
                Button::new("push", "Push anyway"),
            ],
            choices: Vec::new(),
        }
    }

    fn click(&mut self, button: &str, chosen: usize) -> Reply {
        if button == "show" {
            self.looked = true;
            return Reply::Tell(json!({ "answer": "show", "key": chosen }));
        }
        Reply::Answer(json!({ "answer": button }))
    }

    fn closed(&self) -> Value {
        json!({ "answer": "stop" })
    }

    fn is_beside(&self) -> bool {
        self.looked
    }
}
