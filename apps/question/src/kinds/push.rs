//! A commit with a key in it is about to go to a server.
//!
//! In: `{"title":"Push to GitHub","file":"src/config.rs","line":12,"key":"AWS_SECRET = \"wJal…\"","to":"darkcodi/shop, which is public"}`
//! Out: `{"answer":"stop"}`, `"show"` or `"push"`. Closing the window stops it.

use crate::sheet::{Button, Kind, Part, Reply, Sheet};
use doma_ask::words;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Push {
    title: String,
    file: String,
    line: u32,
    key: String,
    to: String,
}

impl Kind for Push {
    fn sheet(&self) -> Sheet {
        let facts = [
            (
                "File:",
                format!("{}, line {}", words::path(&self.file), self.line),
            ),
            ("Key:", words::path(&self.key)),
            ("Pushing to:", words::path(&self.to)),
        ];
        Sheet {
            title: words::path(&self.title),
            icon: "key-file".into(),
            head: "This commit has a key in it.".into(),
            body: vec![Part::Facts(
                facts.map(|(what, is)| (what.into(), is)).into(),
            )],
            choices: Vec::new(),
            buttons: vec![
                Button::new("stop", "Don't push").on_return(),
                Button::new("show", "Show the line"),
                Button::new("push", "Push anyway"),
            ],
        }
    }

    fn click(&mut self, button: &str, _: usize) -> Reply {
        Reply::Answer(json!({ "answer": button }))
    }

    fn closed(&self) -> Value {
        json!({ "answer": "stop" })
    }
}
