//! Makes the app catalog of a Doma build, and looks into one.
//!
//! `nix/catalog` runs it while Doma is built. Nobody needs it on a finished computer.

use clap::{Parser, Subcommand};
use doma_updates::Catalog;
use doma_updates::catalog::make::{Listings, Maker, read_appstream, read_packages, unpacked};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(about = "The app catalog of a Doma build")]
struct Options {
    #[command(subcommand)]
    what: What,
}

#[derive(Subcommand)]
enum What {
    /// Put a catalog together.
    Make {
        /// The package list of nixpkgs: packages.json, or packages.json.br.
        #[arg(long)]
        packages: PathBuf,
        /// AppStream data whose package names are those of nixpkgs. Can be repeated.
        #[arg(long)]
        appstream: Vec<PathBuf>,
        /// The commit of nixpkgs that the package list belongs to.
        #[arg(long)]
        revision: String,
        /// When that commit was made, in seconds since 1970.
        #[arg(long)]
        time: i64,
        /// Fail if nixpkgs has no package for one of the well-known apps.
        #[arg(long)]
        strict: bool,
        #[arg(long)]
        out: PathBuf,
    },
    /// Show what a search finds.
    Search {
        catalog: PathBuf,
        words: Vec<String>,
        #[arg(long, default_value_t = 12)]
        limit: usize,
    },
    /// Show everything about one app.
    Show { catalog: PathBuf, name: String },
}

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    match run(Options::parse().what) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn open(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn run(what: What) -> Outcome {
    match what {
        What::Make {
            packages,
            appstream,
            revision,
            time,
            strict,
            out,
        } => {
            let mut listings = Listings::new();
            for path in &appstream {
                read_appstream(open(path)?, &mut listings)?;
            }
            let list = open(&packages)?;
            let list: Box<dyn Read> = match packages.extension().is_some_and(|end| end == "br") {
                true => Box::new(unpacked(list)),
                false => Box::new(list),
            };
            let mut maker = Maker::new(listings)?;
            read_packages(list, &mut |package| maker.add(package))?;
            let made = maker.finish(&revision, time)?;
            if !made.missing.is_empty() {
                let missing = format!(
                    "nixpkgs has no package for these well-known apps: {}. Correct crates/updates/data/well-known.toml.",
                    made.missing.join(", ")
                );
                match strict {
                    true => return Err(missing.into()),
                    false => eprintln!("{missing}"),
                }
            }
            std::fs::write(&out, &made.file)?;
            let catalog = Catalog::open(&out)?;
            println!("{} apps, {} bytes", catalog.count(), made.file.len());
        }
        What::Search {
            catalog,
            words,
            limit,
        } => {
            let catalog = Catalog::open(&catalog)?;
            let before = std::time::Instant::now();
            let found = catalog.search(&words.join(" "));
            let time = before.elapsed();
            for app in found
                .iter()
                .take(limit)
                .filter_map(|place| catalog.app(*place))
            {
                println!("{:<32} {:<28} {}", app.name, app.title, app.summary);
            }
            println!("{} found in {time:.1?}", found.len());
        }
        What::Show { catalog, name } => {
            let catalog = Catalog::open(&catalog)?;
            match catalog.find(&name) {
                Some(app) => println!("{app:#?}"),
                None => {
                    let meant = catalog.meant(&name);
                    let meant =
                        meant.map_or(String::new(), |meant| format!(" Did you mean \"{meant}\"?"));
                    return Err(format!("There is no package \"{name}\".{meant}").into());
                }
            }
        }
    }
    Ok(())
}
