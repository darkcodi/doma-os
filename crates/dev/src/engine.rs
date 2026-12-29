//! What every part of `doma dev` shares: where things are, which programs do the work, and how it reports.

use crate::error::{Error, Result};
use crate::git::Git;
use crate::places::Places;
use crate::process::which;
use crate::slots::Slots;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The programs that `doma dev` starts. A name is looked up like in a shell.
#[derive(Debug, Clone)]
pub struct Programs {
    pub git: PathBuf,
    pub bwrap: PathBuf,
    pub nextest: PathBuf,
    pub nix: PathBuf,
    /// If supplied, use the owner's build server when one is configured.
    /// An isolated toolchain can leave this out to stay entirely local.
    pub cargo_launcher: Option<PathBuf>,
    /// `doma-slot`, which comes with this crate.
    pub slot: PathBuf,
    /// The `doma` command, for the shell of a task. Without it, nothing in there can ask for a check or a commit.
    pub doma: Option<PathBuf>,
}

/// `doma dev`, without the command line around it. One value serves all tasks, from several threads if need be.
#[derive(Debug, Clone)]
pub struct Engine {
    pub(crate) places: Places,
    pub(crate) programs: Programs,
    pub(crate) slots: Slots,
}

/// What is going on, for whoever waits. The command prints it to stderr.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "progress",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum Progress {
    /// A sentence.
    Step { text: String },
    /// Which tests will run and why. This is what `--explain` shows.
    Planned { why: Vec<String> },
    /// Changed files that the check doesn't contain.
    LeftOut { files: Vec<String> },
    /// A line from Cargo or a case.
    Output { text: String },
}

/// Called from the thread that asked.
pub type Report<'a> = &'a mut dyn FnMut(Progress);

pub(crate) fn step(report: Report, text: impl Into<String>) {
    report(Progress::Step { text: text.into() });
}

impl Engine {
    /// With the programs of the development environment.
    pub fn from_environment() -> Result<Engine> {
        let own = std::env::current_exe().ok();
        let beside = own
            .as_ref()
            .and_then(|own| Some(own.parent()?.join("doma-slot")));
        let doma = own.filter(|own| own.file_name().is_some_and(|name| name == "doma"));
        let path = std::env::var("PATH").unwrap_or_default();
        let slot = beside
            .filter(|slot| slot.is_file())
            .or_else(|| which(Path::new("doma-slot"), &path))
            // Under that name, the command is this program as well.
            .or_else(|| doma.clone());
        let slot = slot.ok_or_else(|| {
            Error::Unavailable(
                "The program doma-slot is missing. It belongs beside the doma command.".into(),
            )
        })?;
        Engine::new(
            Places::from_environment()?,
            Programs {
                git: "git".into(),
                bwrap: "bwrap".into(),
                nextest: "cargo-nextest".into(),
                nix: "nix".into(),
                cargo_launcher: Some("doma-cargo".into()),
                slot,
                doma,
            },
        )
    }

    pub fn new(places: Places, programs: Programs) -> Result<Engine> {
        for folder in [
            places.tasks(),
            places.runs(),
            places.combined(),
            places.dependencies(),
        ] {
            crate::places::make_folder(&folder)?;
        }
        let slots = Slots::prepare(&places.slots())?;
        Ok(Engine {
            places,
            programs,
            slots,
        })
    }

    /// The one limit for compilers, linkers and VMs.
    pub fn slots(&self) -> &Slots {
        &self.slots
    }

    pub(crate) fn repository(&self, folder: &Path) -> Result<Git> {
        Git::discover(&self.programs.git, folder)
    }
}
