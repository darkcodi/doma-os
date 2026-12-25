//! `doma include` and `doma exclude`: files from the home folder in the repository (docs/PROFILES.md, "Files in your
//! repository").

use crate::error::{Error, Result};
use crate::output::Said;
use crate::paths;
use crate::profile::words::{applied, size, warnings};
use crate::profile::{For, Place, Way};
use doma_bus::types::Warning;
use doma_profile::{Change, looks_secret};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

/// Git keeps every version of a file, and every host has its limits.
const LARGE: u64 = 10_000_000;
/// What is looked at to tell a key from a text.
const HEAD: u64 = 64 * 1024;
/// Of a folder with thousands of keys, a few lines say enough.
const MOST_WARNINGS: usize = 20;

#[derive(Debug, clap::Args)]
pub struct Include {
    #[command(flatten)]
    place: Place,
    /// Nobody can read them in the repository without your key
    #[arg(long)]
    encrypted: bool,
    /// Store them as they are, even if they were encrypted until now
    #[arg(long, conflicts_with = "encrypted")]
    no_encrypted: bool,
    #[command(flatten)]
    computers: For,
    #[arg(required = true, value_name = "PATH")]
    paths: Vec<String>,
}

#[derive(Debug, clap::Args)]
pub struct Exclude {
    #[command(flatten)]
    place: Place,
    #[command(flatten)]
    computers: For,
    #[arg(required = true, value_name = "PATH")]
    paths: Vec<String>,
}

pub fn include(args: Include) -> Result<Said> {
    let encrypted = match (args.encrypted, args.no_encrypted) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    };
    let paths = in_home(&args.paths)?;
    for path in &paths {
        // A typo would otherwise wait in the profile for a file that never comes.
        if fs::symlink_metadata(paths::on_disk(path)?).is_err() {
            return Err(Error::not_found(format!("{path} doesn't exist.")));
        }
    }
    let change = |path: &String, computers| Change::SetFile {
        path: path.clone(),
        include: Some(true),
        encrypted,
        computers,
    };
    crate::runtime()?.block_on(async {
        let way = Way::find(&args.place).await?;
        let computers = args.computers.computers(&way).await?;
        let changes: Vec<Change> = paths.iter().map(|p| change(p, computers.clone())).collect();
        let done = way.apply(&changes).await?;
        let mut found = Vec::new();
        for path in &paths {
            // Without either switch, what was encrypted still is.
            let encrypted = encrypted == Some(true) || way.folder(path).await?.encrypted;
            look(path, encrypted, &mut found)?;
        }
        Ok(said(&done, found))
    })
}

pub fn exclude(args: Exclude) -> Result<Said> {
    let paths = in_home(&args.paths)?;
    crate::runtime()?.block_on(async {
        let way = Way::find(&args.place).await?;
        let computers = args.computers.computers(&way).await?;
        let change = |path: &String| Change::SetFile {
            path: path.clone(),
            include: Some(false),
            encrypted: None,
            computers: computers.clone(),
        };
        let changes: Vec<Change> = paths.iter().map(change).collect();
        let done = way.apply(&changes).await?;
        let mut said = said(&done, Vec::new());
        if done.changed {
            said.add("Earlier versions in your repository still have them.");
        }
        Ok(said)
    })
}

fn in_home(paths: &[String]) -> Result<Vec<String>> {
    paths.iter().map(|path| paths::in_home(path)).collect()
}

fn said(done: &doma_bus::types::Applied, found: Vec<Warning>) -> Said {
    let mut text = applied(done);
    warnings(&mut text, &found);
    let mut json = serde_json::to_value(done).unwrap_or_default();
    json["warnings"] = serde_json::to_value(found).unwrap_or_default();
    Said::new(&json, text)
}

/// Large files and what looks like a key or a password. Nothing here stops anybody.
fn look(path: &str, encrypted: bool, found: &mut Vec<Warning>) -> Result<()> {
    let mut open = vec![path.to_owned()];
    while let Some(path) = open.pop() {
        if found.len() >= MOST_WARNINGS {
            return Ok(());
        }
        let place = paths::on_disk(&path)?;
        // A link is stored as a link, whatever it leads to.
        let Ok(about) = fs::symlink_metadata(&place) else {
            continue;
        };
        if about.is_dir() {
            open.extend(inside(&place, &path));
        } else if about.is_file() {
            found.extend(judge(&path, &place, about.len(), encrypted));
        }
    }
    Ok(())
}

/// What is in a folder, without the history of a repository in it.
fn inside(place: &Path, path: &str) -> Vec<String> {
    let entries = fs::read_dir(place).into_iter().flatten().flatten();
    let names = entries.filter_map(|entry| entry.file_name().into_string().ok());
    let mut names: Vec<String> = names
        .filter(|name| name != ".git")
        .map(|name| format!("{}/{name}", path.trim_end_matches('/')))
        .collect();
    // They are taken from the end.
    names.sort_by(|a, b| b.cmp(a));
    names
}

fn judge(path: &str, place: &Path, bytes: u64, encrypted: bool) -> Vec<Warning> {
    let warning = |kind: &str, text: String| Warning {
        kind: kind.into(),
        path: Some(path.into()),
        text,
    };
    let mut found = Vec::new();
    if bytes > LARGE {
        found.push(warning(
            "large",
            format!(
                "{path} has {}. Git keeps every version of it, and your Git host may refuse it.",
                size(bytes)
            ),
        ));
    }
    if !encrypted {
        let mut head = Vec::new();
        if let Ok(file) = File::open(place) {
            let _ = file.take(HEAD).read_to_end(&mut head);
        }
        if let Some(why) = looks_secret(path, &head) {
            found.push(warning(
                "looks-secret",
                format!("{path}: {why} Encrypt it with \"doma include --encrypted {path}\"."),
            ));
        }
    }
    found
}
