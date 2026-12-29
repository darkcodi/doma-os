//! `doma-vm`: runs one downloaded app in a small machine of its own, and ends with it. See `docs/APP_ISOLATION.md#in-a-vm`.
//!
//! The windows of the app stand among the owner's. Nothing else of the owner is in the machine, and nothing of it stays.

mod cable;
mod console;
mod desk;
mod open;
mod own;
mod run;
mod tell;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "doma-vm", about = "Runs an app in a small virtual machine")]
struct Arguments {
    #[command(subcommand)]
    what: What,
}

#[derive(Debug, Subcommand)]
enum What {
    /// Opens an AppImage, a .deb or a .rpm. Nothing of it stays
    Open {
        /// Gives the machine a network that leads to the internet
        #[arg(long)]
        internet: bool,
        file: PathBuf,
    },
    /// Runs a program of the Nix store, for tests and measurements
    Run(Run),
}

#[derive(Debug, Args)]
struct Run {
    /// Gives the machine a network that leads to the internet
    #[arg(long)]
    internet: bool,
    /// What the desktop knows it by
    #[arg(long, default_value = "test")]
    name: String,
    /// The folder that the machine has as /app
    #[arg(long)]
    app: Option<PathBuf>,
    /// The folder with /usr and /lib64. Nothing is there without one
    #[arg(long)]
    tree: Option<PathBuf>,
    /// Shows no windows, so that it runs without a desktop
    #[arg(long)]
    no_desktop: bool,
    /// Prints what the kernel says, too
    #[arg(long)]
    kernel_talks: bool,
    /// More words for the kernel
    #[arg(long, default_value = "")]
    params: String,
    #[arg(last = true, required = true)]
    command: Vec<String>,
}

fn main() -> ExitCode {
    let mut words = std::env::args_os().skip(1);
    if words
        .next()
        .is_some_and(|first| first == doma_downloads::HELPER)
    {
        return doma_downloads::help(words);
    }
    doma_log::start("info");
    tracing::debug!("started");
    let what = Arguments::parse().what;
    let (What::Open { internet, .. } | What::Run(Run { internet, .. })) = &what;
    // This makes a copy of the program, which has to be before anything else starts.
    let cable = internet.then(cable::lay).transpose();
    let cable = cable.map_err(|e| {
        tracing::error!("No network for the machine: {e}");
        "The VM can't get a network.".to_owned()
    });
    let done = cable.and_then(|cable| match what {
        What::Open { file, .. } => open::open(&file, cable),
        What::Run(Run {
            name,
            app,
            tree,
            no_desktop,
            kernel_talks,
            params,
            command,
            ..
        }) => {
            let wish = run::Wish {
                loud: true,
                no_desktop,
                ..Default::default()
            };
            let wish = run::Wish {
                name,
                app,
                tree: tree.unwrap_or_default(),
                kernel_talks,
                params,
                command,
                cable,
                ..wish
            };
            run::run(wish).map(drop)
        }
    });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(sentence) => {
            eprintln!("{sentence}");
            ExitCode::FAILURE
        }
    }
}
