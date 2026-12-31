//! `doma keys move`, and the program `doma-key-move` that does the part about `gh`.
//!
//! `~/.config/gh` is protected ([Protected files](../../../docs/PROTECTED_FILES.md)), and a program on the list there can open it whoever starts
//! it. `doma` shows any file that somebody names, so it can't be on that list. **`doma-key-move` can: it knows only this one thing,** says no
//! value, and Doma Keys asks the owner before one comes back out.

use crate::moving::{self, Failed, Moved, Places, Plan, Uses, Which};
use doma_keys::{Client, Find, Refusal, Secret, Wants, field, github};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

pub const PROGRAM: &str = "doma-key-move";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct How {
    pub back: bool,
    /// Of a `.env`, every value and not only what looks like a key.
    pub all: bool,
    pub replaces: bool,
    /// Only say what would change.
    pub is_dry: bool,
}

/// What has changed, or would.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Said {
    /// The names of the entries that get something.
    pub entries: Vec<String>,
    /// A sentence for each file.
    pub changes: Vec<String>,
    pub notes: Vec<String>,
    /// `None` if there was nothing to do, for a dry run, and for the way back.
    pub moved: Option<Moved>,
}

/// Moves something into Doma Keys, or back. `what` is `gh`, `cargo` or anything else, and then it is `file`.
pub fn does(places: &Places, what: &str, file: &Path, how: How) -> Result<Said, Failed> {
    let plan = match (what, how.back) {
        ("gh", false) => moving::gh(places)?,
        ("cargo", false) => moving::cargo(places)?,
        (_, false) => {
            let which = if how.all { Which::All } else { Which::Keys };
            moving::env(places, file, which)?
        }
        (_, true) => back(places, what, file)?,
    };
    let entries = plan.entries().iter();
    let entries = entries.map(|entry| entry.plain(field::TITLE).to_owned());
    let mut said = Said {
        entries: entries.collect(),
        changes: plan.says().map(Into::into).collect(),
        notes: plan.notes().map(Into::into).collect(),
        moved: None,
    };
    if how.is_dry || plan.is_empty() {
        return Ok(said);
    }
    if how.back {
        plan.write()?;
        return Ok(said);
    }
    let moved = plan.run(&mut Client::connect()?, how.replaces)?;
    if moved.waits_for_words {
        said.changes.clear();
    }
    said.moved = Some(moved);
    Ok(said)
}

/// The way back. Each value comes after a question, because this command could be anybody's.
fn back(places: &Places, what: &str, file: &Path) -> Result<Plan, Failed> {
    let mut keys = Client::connect()?;
    let names = keys.names()?;
    let mut give = |from: &str, of: &[&str]| keys.give(Find::From(from.into()), of, Wants::Print);
    let has = |from: &str| {
        let mut names = names.iter();
        names
            .find(|name| name.from == from)
            .ok_or(Failed::Keys(Refusal::NoSuchEntry))
    };
    match what {
        "gh" => {
            has(github::TOKEN)?;
            let given = match give(github::TOKEN, &[field::TOKEN, field::USER]) {
                // An entry that somebody has made without the name of the account.
                Err(Refusal::NoSuchEntry) => give(github::TOKEN, &[field::TOKEN])?,
                given => given?,
            };
            let user = given.get(1).map_or("", |(_, user)| user.reveal());
            moving::gh_back(places, user, &given[0].1)
        }
        "cargo" => {
            let all = moving::cargo_origins(&names);
            let mut tokens: Vec<(&str, Secret)> = Vec::new();
            for from in &all {
                let registry = from.strip_prefix("cargo:").unwrap_or(from);
                tokens.push((registry, give(from, &[field::TOKEN])?.remove(0).1));
            }
            match tokens.is_empty() {
                true => Err(Failed::Keys(Refusal::NoSuchEntry)),
                false => moving::cargo_back(places, &tokens),
            }
        }
        _ => {
            let from = moving::env_origin(file)
                .ok_or_else(|| Failed::Odd("It is gh, cargo, or a .env file.".into()))?;
            let name = has(&from)?;
            moving::env_back(places, file, &name.title, &give(&from, &[])?)
        }
    }
}

/// [`Failed`] on its way out of the program.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Trouble {
    Keys(Refusal),
    OtherValue(String),
    Meanwhile(String),
    File(String, String),
    Odd(String),
}

impl From<Failed> for Trouble {
    fn from(why: Failed) -> Trouble {
        match why {
            Failed::Keys(why) => Trouble::Keys(why),
            Failed::OtherValue(name) => Trouble::OtherValue(name),
            Failed::Meanwhile(file) => Trouble::Meanwhile(file),
            Failed::File(file, error) => Trouble::File(file, error.to_string()),
            why @ (Failed::Odd(_) | Failed::Stopped) => Trouble::Odd(why.to_string()),
        }
    }
}

impl From<Trouble> for Failed {
    fn from(why: Trouble) -> Failed {
        match why {
            Trouble::Keys(why) => Failed::Keys(why),
            Trouble::OtherValue(name) => Failed::OtherValue(name),
            Trouble::Meanwhile(file) => Failed::Meanwhile(file),
            Trouble::File(file, why) => Failed::File(file, io::Error::other(why)),
            Trouble::Odd(why) => Failed::Odd(why),
        }
    }
}

/// The program itself: `is`, or `move` with [`How`] as JSON. It answers with one line of JSON.
pub fn run(words: &[String]) -> Result<String, String> {
    let places = Places::of_the_owner().ok_or("There is no home folder.")?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let json = |odd: serde_json::Error| odd.to_string();
    match words[..] {
        ["is"] => serde_json::to_string(&moving::gh_is(&places)).map_err(json),
        ["move", how] => {
            let how = serde_json::from_str(how).map_err(json)?;
            let done = does(&places, "gh", Path::new(""), how).map_err(Trouble::from);
            serde_json::to_string(&done).map_err(json)
        }
        _ => Err("“doma keys move gh” starts this program by itself.".into()),
    }
}

/// Starts it and reads its answer. `None` where it isn't, such as in a test.
fn ask<T: for<'de> Deserialize<'de>>(words: &[&str]) -> Option<Result<T, Failed>> {
    let program = doma_beside::program().ok()?.with_file_name(PROGRAM);
    if !program.exists() {
        return None;
    }
    let odd = |why: String| Failed::Odd(format!("{PROGRAM} didn't work: {why}."));
    let asked = Command::new(program)
        .args(words)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output();
    Some(asked.map_err(|why| odd(why.to_string())).and_then(|said| {
        serde_json::from_slice(&said.stdout).map_err(|_| odd(said.status.to_string()))
    }))
}

/// [`does`] for `gh`, in the program that may open its file.
pub fn gh(places: &Places, how: How) -> Result<Said, Failed> {
    let words = serde_json::to_string(&how).unwrap_or_default();
    match ask::<Result<Said, Trouble>>(&["move", &words]) {
        Some(answer) => answer?.map_err(Failed::from),
        None => does(places, "gh", Path::new(""), how),
    }
}

/// [`moving::gh_is`], in the same way.
pub fn gh_is(places: &Places) -> Uses {
    match ask(&["is"]) {
        Some(answer) => answer.unwrap_or(Uses::Nothing),
        None => moving::gh_is(places),
    }
}
