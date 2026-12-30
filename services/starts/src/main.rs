//! `doma-starts`: see the library.

use clap::{Parser, Subcommand};
use doma_starts::hand;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about)]
struct Options {
    #[command(subcommand)]
    act: Act,
}

#[derive(Subcommand)]
enum Act {
    /// Works in the home folder for the other two, with the rights of the owner
    #[command(hide = true)]
    Hand,
}

fn main() -> ExitCode {
    let options = Options::parse();
    doma_log::start("info");
    let result = match options.act {
        Act::Hand => hand::serve(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
