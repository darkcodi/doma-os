//! The doma command (docs/DEVELOPMENT.md, "The commands"). For people, coding agents and CI.

mod builds;
mod dev;
mod error;
mod files;
mod mcp;
mod nix;
mod output;
mod paths;
mod profile;
mod screen;
mod testing;
mod vm;
mod watch;

use clap::{Parser, Subcommand};
use error::{Error, Result};
use output::Said;
use std::path::PathBuf;
use std::process::ExitCode;

/// Everything about a Doma desktop and its development, from a terminal.
#[derive(Debug, Parser)]
#[command(name = "doma", version, arg_required_else_help = true)]
struct Line {
    /// Print JSON instead of sentences
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show, check and change a profile
    Profile(profile::Args),
    /// Put files from your home folder into your repository
    Include(files::Include),
    /// Leave files out of your repository
    Exclude(files::Exclude),
    /// Open a virtual screen, read it and act on it. Always prints JSON
    Screen(screen::Args),
    /// Run cases with a profile and a Doma build. Always prints JSON
    Test(testing::Test),
    /// Run a recorded failure again. Always prints JSON
    Replay(testing::Again),
    /// Take one change from a failing case to a commit
    Dev(dev::Args),
}

fn main() -> ExitCode {
    // `doma dev` puts this program into its sandbox under this name, and Cargo starts every compiler through it.
    let mut words = std::env::args_os();
    let name = words.next().map(PathBuf::from);
    if name.is_some_and(|name| name.file_name().is_some_and(|name| name == "doma-slot")) {
        let error = doma_dev::slot_program(words);
        output::note(&format!("doma-slot: {error}"));
        // What a shell answers when it can't start a program.
        return ExitCode::from(127);
    }
    let line = Line::parse();
    // What programs use most prints JSON without being asked to.
    let json = line.json
        || matches!(
            line.command,
            Command::Screen(_) | Command::Test(_) | Command::Replay(_)
        );
    let done = match line.command {
        Command::Profile(args) => profile::run(args),
        Command::Include(args) => files::include(args),
        Command::Exclude(args) => files::exclude(args),
        Command::Screen(args) => screen::run(args),
        Command::Test(args) => testing::test(&args),
        Command::Replay(args) => testing::replay(&args),
        Command::Dev(args) => dev::run(args, json),
    };
    finish(done, json)
}

fn finish(done: Result<Said>, json: bool) -> ExitCode {
    match done {
        Ok(said) => {
            said.print(json);
            ExitCode::from(said.exit)
        }
        Err(error) => {
            output::failed(&error, json);
            ExitCode::from(error.exit_code())
        }
    }
}

/// For everything that talks over the bus. One thread is plenty for a program that mostly waits.
fn runtime() -> Result<tokio::runtime::Runtime> {
    let mut builder = tokio::runtime::Builder::new_current_thread();
    let runtime = builder.enable_all().build();
    runtime.map_err(|e| Error::failed(format!("The command can't start: {e}.")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn the_command_line_makes_sense() {
        Line::command().debug_assert();
    }
}
