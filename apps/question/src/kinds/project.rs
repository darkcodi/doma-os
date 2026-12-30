//! A project starts programs by itself.
//!
//! In: `{"project":"shop","starts":[["claude","node .claude/setup.js"]],"notes":["AGENTS.md has 41 characters that you can't see."]}`
//! Out: `{"answer":"show"}`, `"allow"`, `"block"`, or `"later"` if the window was closed.

use crate::sheet::{Button, Kind, Part, Reply, Sheet};
use doma_ask::words;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Project {
    project: String,
    /// What somebody runs, and what then starts, too.
    #[serde(default)]
    starts: Vec<[String; 2]>,
    #[serde(default)]
    notes: Vec<String>,
}

impl Kind for Project {
    fn sheet(&self) -> Sheet {
        let clean = |text: &String| words::command(text);
        let mut body = vec![Part::Table {
            heads: ["When you run".into(), "This starts, too".into()],
            rows: self
                .starts
                .iter()
                .map(|[run, too]| [clean(run), clean(too)])
                .collect(),
        }];
        body.extend(self.notes.iter().map(|note| Part::Text(words::path(note))));
        Sheet {
            title: "New project".into(),
            icon: "projects".into(),
            head: format!("{} starts programs by itself.", words::name(&self.project)),
            body,
            choices: Vec::new(),
            buttons: vec![
                Button::new("show", "Show the files").on_return(),
                Button::new("allow", "Allow for this project"),
                Button::new("block", "Block all"),
            ],
        }
    }

    fn click(&mut self, button: &str, _: usize) -> Reply {
        Reply::Answer(json!({ "answer": button }))
    }

    fn closed(&self) -> Value {
        json!({ "answer": "later" })
    }
}
