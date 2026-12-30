//! `doma holes`: which packages in the owner's projects have a known hole (docs/SECURITY.md, "Known holes in packages"). The daily
//! look shows the same as a balloon.

use crate::error::{Error, Result};
use crate::output::{Said, note};
use doma_known_holes::{Item, Kind, words};
use doma_lookout::balloon::clean;
use doma_lookout::holes::{Places, agent, everywhere, inside};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Compares lock files with the list of RustSec. The exit code is 1 if there is a hole
#[derive(Debug, clap::Args)]
pub struct Args {
    /// Only what is in this folder. Without it, all projects in your home folder
    folder: Option<PathBuf>,
    /// Take the list that is here, and don't ask for a newer one
    #[arg(long)]
    offline: bool,
}

pub fn run(args: &Args) -> Result<Said> {
    let places = Places::from_environment().map_err(Error::failed)?;
    let folder = args.folder.as_ref().map(|folder| {
        let folder = folder.canonicalize().map_err(Error::reading(folder))?;
        match folder.is_dir() {
            true => Ok(folder),
            false => Err(Error::new(
                "not-a-folder",
                "That is a file. Name the folder of a project.",
            )),
        }
    });
    let folder = folder.transpose()?;
    let copy = places.copy();
    let updated = match args.offline {
        true => Ok(false),
        false => copy.update(&agent(), &places.list),
    };
    let list = copy.read().map_err(|why| match &updated {
        Err(why) => Error::new(
            "not-reachable",
            format!("There is no list of holes yet, because {why}."),
        ),
        Ok(_) if args.offline => Error::not_found(
            "There is no list of holes on this computer yet. Try it without --offline.",
        ),
        Ok(_) => Error::failed(format!("The list of holes can't be read, because {why}.")),
    })?;
    if let Err(why) = updated {
        let from = copy
            .as_of()
            .map(|day| day.strftime(" is from %-d %B %Y").to_string());
        let from = from.unwrap_or_else(|| " may be old".into());
        note(&format!("The list{from}, because {why}."));
    }
    let found = match &folder {
        Some(folder) => inside(&places, folder, &list),
        None => everywhere(&places, &list).map_err(Error::failed)?,
    };
    if found.is_cut_off {
        note(
            "There are too many files here to look at all of them, so some projects may be missing.",
        );
    }
    let ignored = found
        .ignored
        .iter()
        .filter(|item| item.kind() == Kind::Hole);
    let ignored = ignored.count();
    let (holes, others): (Vec<&Item>, Vec<&Item>) = found
        .items
        .iter()
        .partition(|item| item.kind() == Kind::Hole);
    let json = json!({
        "holes": holes.iter().map(|item| one(item)).collect::<Vec<_>>(),
        "worth-knowing": others.iter().map(|item| one(item)).collect::<Vec<_>>(),
        "ignored": ignored,
        "projects": found.look.projects,
        "unread": found.look.unread.iter().map(|unread| json!({
            "file": unread.lock.to_string_lossy(),
            "why": unread.why,
        })).collect::<Vec<_>>(),
        "list-from": copy.as_of().map(|day| day.to_string()),
    });
    let text = words::terminal(&found.look, &found.items, ignored, clean);
    Ok(Said::new(&json, text).exit((!holes.is_empty()).into()))
}

fn one(item: &Item) -> Value {
    json!({
        "package": item.package.name,
        "version": item.package.version,
        "from": item.package.ecosystem.name(),
        "fixed-in": item.fixed,
        "files": item.locks.iter().map(|lock| lock.to_string_lossy()).collect::<Vec<_>>(),
        "entries": item.entries.iter().map(|entry| json!({
            "id": entry.id,
            "title": words::plain_title(&entry.title, clean),
            "page": entry.page(),
            "published": entry.published.map(|day| day.to_string()),
            "is": match entry.kind {
                Kind::Hole => "hole",
                Kind::Unsound => "unsound",
                Kind::Unmaintained => "unmaintained",
                Kind::Notice => "notice",
            },
        })).collect::<Vec<_>>(),
    })
}
