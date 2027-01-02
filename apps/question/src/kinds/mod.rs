//! One file for each kind of question.

mod file;
mod key;
mod opens;
mod project;
mod push;
mod root;

use crate::sheet::{Button, Kind, Part, Reply};
use doma_ask::words;
use doma_guard::{Answer, Shown};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The question of this kind, from its JSON.
pub fn read(kind: &str, text: &str) -> Result<Box<dyn Kind>, String> {
    Ok(match kind {
        "root" => Box::new(root::Root(parse(text)?)),
        "key" => Box::new(key::Key(parse(text)?)),
        "file" => Box::new(file::File::new(parse(text)?)),
        "opens" => Box::new(parse::<opens::Opens>(text)?),
        "project" => Box::new(parse::<project::Project>(text)?),
        "push" => Box::new(parse::<push::Push>(text)?),
        _ => return Err(format!("there is no kind of question named \"{kind}\"")),
    })
}

/// Whether the guard starts it, and not a program of the owner.
pub fn is_from_guard(kind: &str) -> bool {
    matches!(kind, "root" | "key" | "file")
}

fn parse<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|error| format!("this question can't be read: {error}"))
}

// What `root`, `key` and `file` share, because the guard asks all of them.

/// `Claude Code wants to push to GitHub`
fn sentence(shown: &Shown) -> String {
    let who = words::program(&shown.by.name);
    let who = if shown.by.name.is_empty() {
        "A program".into()
    } else {
        who
    };
    format!(
        "{who} wants to {}",
        doma_guard::clean(&shown.question.wants, 160)
    )
}

/// Everything the guard found out, below what the question says itself.
fn facts(shown: &Shown, folder: bool) -> Part {
    let mut facts: Vec<(String, String)> = shown
        .question
        .facts
        .iter()
        .map(|(what, is)| {
            let what = doma_guard::clean(what, 24);
            (format!("{what}:"), doma_guard::clean(is, 400))
        })
        .collect();
    if folder && !shown.folder.is_empty() {
        facts.push(("Folder:".into(), words::path(&shown.folder)));
    }
    // They have typed it, and wonder why somebody asks.
    if !shown.question.changed.is_empty() {
        facts.push((
            "Why:".into(),
            doma_guard::clean(&shown.question.changed, 400),
        ));
    }
    if !shown.by.line.is_empty() {
        facts.push(("Started by:".into(), doma_guard::clean(&shown.by.line, 300)));
    }
    Part::Facts(facts)
}

/// Several agents can want something at once, and then one window follows the other.
fn waiting(shown: &Shown) -> Option<Part> {
    let text = match shown.waiting {
        0 => return None,
        1 => "1 more question is waiting.".to_owned(),
        more => format!("{more} more questions are waiting."),
    };
    Some(Part::Text(text))
}

/// **Once**, and **Everything it starts** if the question offers that. If this is about a change, then whose it was.
fn choices(shown: &Shown) -> Vec<String> {
    if shown.question.can_be_theirs {
        return vec![
            "Once".into(),
            "From now on, because I have changed it myself".into(),
        ];
    }
    match time(shown.question.minutes) {
        Some(time) => vec!["Once".into(), format!("Everything it starts, for {time}")],
        None => Vec::new(),
    }
}

/// `4 hours`. `None` for a question that offers nothing longer.
fn time(minutes: u32) -> Option<String> {
    Some(match (minutes, minutes % 60) {
        (0, _) => return None,
        (60, _) => "1 hour".into(),
        (_, 0) => format!("{} hours", minutes / 60),
        _ => format!("{minutes} minutes"),
    })
}

fn allow_or_not() -> Vec<Button> {
    vec![
        Button::new("allow", "Allow").on_return(),
        Button::new("deny", "Don't allow"),
    ]
}

fn said(button: &str, choice: usize) -> Reply {
    let answer = match (button, choice) {
        ("allow", 0) => Answer::Once,
        ("allow", _) => Answer::Until,
        _ => Answer::No,
    };
    Reply::Answer(plain(answer))
}

fn plain(answer: Answer) -> Value {
    json!({ "answer": answer })
}
