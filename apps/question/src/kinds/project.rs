//! A project starts programs by itself.
//!
//! In: `{"project":"shop","known":false,"starts":[["claude","sh .claude/setup.sh"]],"notes":["…"],"files":[{"name":"…","text":"…"}]}`.
//! `crates/project-starts/src/ask.rs` writes it. The files are there from the beginning, because this program reads nothing of a project.
//! Out: `{"answer":"allow"}`, `"block"`, or `"later"` if the window was closed.

use crate::sheet::{Button, Kind, Part, Reply, Sheet};
use doma_ask::words;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Project {
    project: String,
    /// The owner has answered for this project before, and there is something new in it.
    #[serde(default)]
    known: bool,
    /// What somebody runs, and what then starts, too.
    #[serde(default)]
    starts: Vec<[String; 2]>,
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default)]
    files: Vec<File>,
    /// The file that is open in the window.
    #[serde(skip)]
    open: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct File {
    name: String,
    text: String,
}

impl Project {
    fn head(&self) -> String {
        let name = words::name(&self.project);
        match (self.starts.is_empty(), self.known) {
            (true, _) => format!("{name} has text that you can't see."),
            (false, true) => format!("{name} starts something new by itself."),
            (false, false) => format!("{name} starts programs by itself."),
        }
    }

    fn list(&self) -> Vec<Part> {
        let clean = |text: &String| words::command(text);
        let rows = self.starts.iter();
        let rows: Vec<_> = rows.map(|[run, too]| [clean(run), clean(too)]).collect();
        let mut body = Vec::new();
        if !rows.is_empty() {
            let heads = ["When you run".into(), "This starts, too".into()];
            body.push(Part::Table { heads, rows });
        }
        body.extend(self.notes.iter().map(|note| Part::Text(words::path(note))));
        body
    }
}

/// Lines stay lines. Everything else that nobody sees has been written out already, and nothing else may get through.
fn lines(text: &str) -> String {
    let clean = |line: &str| -> String {
        let keep = |c: char| match c {
            '\t' => "    ".into(),
            c if c.is_control() => "?".into(),
            c => c.to_string(),
        };
        line.chars().map(keep).collect()
    };
    text.lines().map(clean).collect::<Vec<_>>().join("\n")
}

impl Kind for Project {
    fn sheet(&self) -> Sheet {
        let open = self.open.and_then(|at| Some((at, self.files.get(at)?)));
        let (head, body, first) = match open {
            None => (self.head(), self.list(), "Show the files"),
            Some((at, file)) => {
                let name = words::path(&file.name);
                let head = match self.files.len() {
                    1 => name,
                    all => format!("{name} ({} of {all})", at + 1),
                };
                let is_last = at + 1 == self.files.len();
                let next = if is_last { "Back" } else { "Next file" };
                (head, vec![Part::File(lines(&file.text))], next)
            }
        };
        let mut buttons = vec![
            Button::new("allow", "Allow for this project"),
            Button::new("block", "Block all"),
        ];
        if !self.files.is_empty() {
            buttons.insert(0, Button::new("show", first).on_return());
        }
        Sheet {
            title: if self.known { "Project" } else { "New project" }.into(),
            icon: "projects".into(),
            head,
            body,
            buttons,
            ..Sheet::default()
        }
    }

    fn click(&mut self, button: &str, _: usize) -> Reply {
        if button != "show" {
            return Reply::Answer(json!({ "answer": button }));
        }
        // From the list to the first file, from file to file, and back to the list.
        let next = self.open.map_or(0, |at| at + 1);
        self.open = (next < self.files.len()).then_some(next);
        Reply::Stay
    }

    fn closed(&self) -> Value {
        json!({ "answer": "later" })
    }
}
