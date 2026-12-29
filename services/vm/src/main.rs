//! `doma-vm`: runs one downloaded app in a small machine of its own, and ends with it. See `docs/APP_ISOLATION.md#in-a-vm`.
//!
//! The windows of the app stand among the owner's. Nothing else of the owner is in the machine, and nothing of it stays.

mod cable;
mod desk;
mod run;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "doma-vm", about = "Runs an app in a small virtual machine")]
struct Arguments {
    #[command(subcommand)]
    what: What,
}

#[derive(Debug, Subcommand)]
enum What {
    /// Runs a program that is there already, for tests and measurements
    Run {
        /// Gives the machine a network that leads to the internet
        #[arg(long)]
        internet: bool,
        /// Prints what the kernel says, too
        #[arg(long)]
        kernel_talks: bool,
        /// More words for the kernel
        #[arg(long, default_value = "")]
        params: String,
        /// What the desktop knows it by
        #[arg(long, default_value = "test")]
        name: String,
        /// The folder that the machine has as /app
        #[arg(long)]
        app: Option<PathBuf>,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
}

fn main() -> ExitCode {
    doma_log::start("info");
    tracing::debug!("started");
    let What::Run { internet, kernel_talks, params, name, app, command } = Arguments::parse().what;
    let wish = run::Wish { name, app, command, internet, kernel_talks, params, loud: true, ..Default::default() };
    match run::run(&wish) {
        Ok(()) => ExitCode::SUCCESS,
        Err(sentence) => {
            eprintln!("{sentence}");
            ExitCode::FAILURE
        }
    }
}
