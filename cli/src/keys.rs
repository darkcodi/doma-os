//! `doma keys lying`: the keys that lie around in the owner's files, without the keys themselves. For the terminal and for agents.

use crate::error::{Error, Result};
use crate::output::{Said, note};
use crate::paths;
use clap::Subcommand;
use doma_loose_keys::look::{Where, check};
use doma_loose_keys::outside::{Guard, Nobody};
use doma_loose_keys::{Key, Limits, List, look, way, words};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::json;
use std::sync::atomic::AtomicBool;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Say which keys lie around in your files, where every program can read them. Never prints a key
    Lying(Lying),
}

#[derive(Debug, clap::Args)]
struct Lying {
    /// Look through all files now. Doma does it by itself once a day
    #[arg(long)]
    now: bool,
    /// Also those that you don't want to be warned about
    #[arg(long)]
    all: bool,
}

pub fn run(args: Args) -> Result<Said> {
    match args.command {
        Command::Lying(args) => lying(&args),
    }
}

fn lying(args: &Lying) -> Result<Said> {
    let home = std::env::home_dir().ok_or_else(|| Error::failed("There is no home folder."))?;
    let state = paths::state()?;
    let guarded = Nobody.guarded();
    let places = Where {
        home: &home,
        state: &state,
        guarded: &guarded,
    };
    let list = match args.now {
        true => {
            note("Doma is looking through your files. This can take a few minutes.");
            look(&places, &Limits::default(), &AtomicBool::new(false))
        }
        false => check(&places),
    };
    let list = list
        .map_err(|error| Error::failed(format!("The list of keys can't be changed: {error}.")))?;
    let keys: Vec<Key> = match args.all {
        true => list.all().to_vec(),
        false => list.open().cloned().collect(),
    };
    Ok(Said::new(&told(&list, &keys), sentences(&list, &keys)))
}

fn told(list: &List, keys: &[Key]) -> serde_json::Value {
    let one = |key: &Key| {
        let way = way::way_of(&key.path, &key.what);
        json!({
            "what": key.what,
            "path": key.path,
            "count": key.count,
            "since": Timestamp::from_second(key.since).ok(),
            "can-move": way.moves(),
            "about": way.says(&key.path),
        })
    };
    json!({ "looked": list.looked, "cut-off": list.is_cut_off, "keys": keys.iter().map(one).collect::<Vec<_>>() })
}

fn sentences(list: &List, keys: &[Key]) -> String {
    if list.looked.is_none() {
        return "Doma hasn't looked through your files yet. “doma keys lying --now” does it now."
            .into();
    }
    let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
    let mut text = words::table(keys, &now);
    if list.is_cut_off {
        text += "There may be more. The next look goes on where this one ended.\n";
    }
    if !keys.is_empty() {
        text += "Keys in your files in Control Panel moves or protects them.\n";
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_loose_keys::fake;

    #[test]
    fn the_list_has_no_key_in_it() {
        let home = tempfile::tempdir().unwrap();
        let state = home.path().join(".local/state/doma");
        fake::home(home.path()).unwrap();
        let places = Where {
            home: home.path(),
            state: &state,
            guarded: &[],
        };
        let list = check(&places).unwrap();
        assert!(sentences(&list, &[]).starts_with("Doma hasn't looked"));
        let list = look(&places, &Limits::default(), &AtomicBool::new(false)).unwrap();
        let keys: Vec<Key> = list.open().cloned().collect();
        let (text, json) = (sentences(&list, &keys), told(&list, &keys).to_string());
        assert!(
            text.starts_with("Doma found 17 keys that every program can read.\n"),
            "{text}"
        );
        assert!(
            json.contains("\"path\":\".netrc\"") && json.contains("\"can-move\":false"),
            "{json}"
        );
        for (path, file) in fake::files() {
            for word in file
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|word| word.len() > 15)
            {
                assert!(!text.contains(word) && !json.contains(word), "{path}");
            }
        }
    }
}
