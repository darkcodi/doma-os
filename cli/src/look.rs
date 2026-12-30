//! `doma look`: what a project starts without saying so, as text (docs/SECURITY.md, "Projects of somebody else").

use crate::error::{Error, Result};
use crate::output::Said;
use doma_project_starts::ask::{self, Ask};
use doma_project_starts::record::{Places, Project, State};
use doma_project_starts::text::clean;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, clap::Args)]
pub struct Look {
    /// The project, or a folder in it
    #[arg(value_name = "FOLDER", default_value = ".")]
    folder: PathBuf,
    /// Open the window again and wait for the answer
    #[arg(long, conflicts_with_all = ["allow", "block"])]
    ask: bool,
    /// Allow all of it. Only you can do this, by typing it yourself
    #[arg(long, conflicts_with = "block")]
    allow: bool,
    /// Block all of it, and whatever this project brings later. Only you can do this, too
    #[arg(long)]
    block: bool,
}

pub fn look(args: &Look) -> Result<Said> {
    let failed =
        |error: std::io::Error| Error::failed(format!("The project can't be looked at: {error}."));
    let folder = args
        .folder
        .canonicalize()
        .map_err(Error::reading(&args.folder))?;
    let places = Places::of_owner().ok_or_else(|| Error::failed("There is no home folder."))?;
    let project = Project::at(&places, &folder).map_err(failed)?;
    let Some(mut project) = project else {
        return Err(Error::not_found(format!(
            "There is no project in {}.",
            clean(&folder.to_string_lossy())
        )));
    };
    if args.allow || args.block {
        is_typed()?;
        let done = if args.allow {
            project.allow(&places, None)
        } else {
            project.block(&places)
        };
        done.map_err(|error| {
            Error::failed(format!(
                "Your answer counts, but not everything went well: {error}."
            ))
        })?;
    } else if args.ask {
        if ask::runtime().is_none() {
            return Err(Error::new(
                "not-running",
                "There is no desktop that could show a window.",
            ));
        }
        if project.record.answer.is_some() {
            project.ask_again(&places).map_err(failed)?;
        }
        project =
            ask::wait(&places, project, Ask::Again, Duration::from_secs(600)).map_err(failed)?;
    }
    Ok(said(&project))
}

/// An agent could allow what it has just cloned. That is for the owner to say.
fn is_typed() -> Result<()> {
    let own = i32::try_from(std::process::id()).ok();
    let chain = own.and_then(|own| doma_who::Reader::default().of_pid(own));
    if chain.is_some_and(|chain| chain.typed()) {
        return Ok(());
    }
    Err(Error::refused(
        "Only the owner answers this: in the window, which --ask opens, or by typing the command in a terminal.",
    ))
}

fn said(project: &Project) -> Said {
    // Nobody looks at the owner's projects without being asked to.
    let look = if project.record.is_owners {
        doma_project_starts::look(&project.root, false).unwrap_or_else(|_| project.look.clone())
    } else {
        project.look.clone()
    };
    let name = clean(&look.name());
    let (state, sentence) = match project.state() {
        _ if project.record.is_owners => (
            "yours",
            "This is your project, so Doma doesn't ask about it.",
        ),
        State::Blocked => (
            "blocked",
            "You have blocked it. Nothing of it starts, as far as Doma can stop that.",
        ),
        State::Open(_) => (
            "open",
            "You haven't answered yet. Claude Code, npm and pnpm start none of it until then.",
        ),
        State::Quiet if look.is_empty() => ("nothing", ""),
        State::Quiet => (
            "allowed",
            "You have allowed it, or it was there before Doma looked at projects.",
        ),
    };
    let text = if look.is_empty() && state != "blocked" {
        format!("{name} starts nothing by itself that Doma knows of.")
    } else {
        format!(
            "{}\n{}{sentence}",
            ask::head(project, &look),
            ask::as_text(&look)
        )
    };
    let away: Vec<_> = project.record.away.iter().map(|away| &away.file).collect();
    let json = json!({
        "project": look.name(),
        "root": look.root,
        "state": state,
        "found": look.found,
        "hidden": look.hidden,
        "whole": look.is_whole,
        "away": away,
    });
    Said::new(&json, text).exit(u8::from(state == "open"))
}
