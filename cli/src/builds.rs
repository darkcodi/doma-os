//! Which programs of Doma a virtual screen or a test runs, and where cases and fixtures are.

use crate::error::{Error, Result};
use crate::paths;
use doma_screens::{Compositor, SandboxMode, build_id};
use std::path::{Path, PathBuf};

const COMPOSITOR: &str = "doma-compositor";
const SESSION: &str = "doma-session-manager";

/// Options that every command with a screen has.
#[derive(Debug, Clone, clap::Args)]
pub struct Options {
    /// The folder with the programs of a Doma build. Otherwise the one in DOMA_BUILD, or the one this command is in
    #[arg(long, value_name = "FOLDER")]
    pub build: Option<PathBuf>,
    /// The folder of Doma's source, with tests/ in it. The nearest one, unless given
    #[arg(long, value_name = "FOLDER")]
    pub tests: Option<PathBuf>,
    /// Let programs on the screen use the network
    #[arg(long)]
    pub network: bool,
    /// Only a compositor, without the rest of the desktop
    #[arg(long)]
    pub compositor_only: bool,
    /// Don't keep the programs away from the rest of this computer
    #[arg(long)]
    pub no_sandbox: bool,
}

/// The programs of one build.
#[derive(Debug, Clone)]
pub struct Build {
    /// The folder with all of them.
    pub programs: PathBuf,
    pub compositor: Compositor,
    /// Identifies them by their content.
    pub id: String,
}

impl Options {
    /// A whole build in this folder, and nothing else that anybody asked for.
    pub fn of(build: PathBuf) -> Options {
        Options {
            build: Some(build),
            tests: None,
            network: false,
            compositor_only: false,
            no_sandbox: false,
        }
    }

    /// Somebody has named a build, with --build or DOMA_BUILD.
    pub fn is_chosen(&self) -> bool {
        self.build.is_some() || std::env::var_os("DOMA_BUILD").is_some_and(|set| !set.is_empty())
    }

    pub fn sandbox(&self) -> SandboxMode {
        match self.no_sandbox {
            true => SandboxMode::Off,
            false => SandboxMode::IfPossible,
        }
    }

    pub fn build(&self) -> Result<Build> {
        let set = std::env::var_os("DOMA_BUILD").filter(|folder| !folder.is_empty());
        let folder = match self.build.clone().or(set.map(PathBuf::from)) {
            Some(folder) => paths::absolute(&folder)?,
            None => beside()?,
        };
        // As the Nix package has it, or a folder with nothing but programs.
        let bin = folder.join("bin");
        let programs = if bin.is_dir() { bin } else { folder };
        let compositor = programs.join(COMPOSITOR);
        if !compositor.is_file() {
            return Err(Error::new(
                "unavailable",
                format!(
                    "There is no {COMPOSITOR} in {}. Build it with \"cargo build -p {COMPOSITOR}\", or name the folder of another build with --build.",
                    programs.display()
                ),
            ));
        }
        let all = programs_in(&programs)?;
        // A whole desktop needs more than programs. What Cargo leaves in target/debug has only those.
        let whole = programs.parent().filter(|build| {
            build.join("share/doma/session.toml").is_file() && programs.join(SESSION).is_file()
        });
        let words = |path: &Path| path.to_string_lossy().into_owned();
        let command = match whole {
            Some(build) if !self.compositor_only => {
                vec![
                    words(&programs.join(SESSION)),
                    "--build".into(),
                    words(build),
                ]
            }
            _ => vec![words(&compositor)],
        };
        Ok(Build {
            id: build_id(&all)?,
            compositor: Compositor {
                session: command.len() > 1,
                command,
                owner_socket: true,
            },
            programs,
        })
    }

    /// The folder with `cases/`, `fixtures/` and `pictures/`.
    pub fn tests(&self) -> Result<PathBuf> {
        if let Some(source) = &self.tests {
            let source = paths::absolute(source)?;
            let inside = source.join("tests");
            let folder = if inside.is_dir() { inside } else { source };
            return match folder.join("fixtures").is_dir() {
                true => Ok(folder),
                false => Err(Error::not_found(format!(
                    "There are no fixtures in {}.",
                    folder.display()
                ))),
            };
        }
        let here = paths::absolute(Path::new("."))?;
        let near = here.ancestors().map(|folder| folder.join("tests"));
        let installed = beside()
            .ok()
            .and_then(|bin| Some(bin.parent()?.join("share/doma/tests")));
        near.chain(installed)
            .find(|folder| folder.join("fixtures").is_dir())
            .ok_or_else(|| {
                Error::not_found(
                    "There are no fixtures here. Go to a folder with Doma's source, or name one with --tests.",
                )
            })
    }
}

/// The folder this program is in.
fn beside() -> Result<PathBuf> {
    let own = std::env::current_exe().and_then(|own| own.canonicalize());
    let own = own.map_err(|e| Error::failed(format!("This program can't find itself: {e}.")))?;
    Ok(own.parent().unwrap_or(Path::new("/")).to_owned())
}

/// Every program of Doma in this folder.
fn programs_in(folder: &Path) -> Result<Vec<PathBuf>> {
    use std::os::unix::fs::PermissionsExt;
    let entries = std::fs::read_dir(folder).map_err(Error::reading(folder))?;
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // Cargo leaves its notes next to the programs.
            let program = name.starts_with("doma-") && !name.contains('.');
            let runs = || {
                let about = std::fs::metadata(entry.path());
                about.is_ok_and(|a| a.is_file() && a.permissions().mode() & 0o100 != 0)
            };
            program && runs()
        })
        .map(|entry| entry.path())
        .collect();
    found.sort();
    Ok(found)
}
