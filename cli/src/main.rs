//! The doma command (docs/DEVELOPMENT.md, "The commands"). For people, coding agents and CI.

mod builds;
mod dev;
mod error;
mod files;
mod hit;
mod holes;
mod keys;
mod look;
mod mcp;
mod nix;
mod output;
mod paths;
mod profile;
mod screen;
mod tasks;
mod testing;
mod vm;
mod watch;

use clap::{Parser, Subcommand};
use error::{Error, Result};
use output::Said;
use std::path::PathBuf;
use std::process::ExitCode;

/// The same table as in `error.rs`, for whoever writes a script.
const EXIT_CODES: &str = "\
Exit codes:
   0  Done
   1  A check or a case failed
   2  The command makes no sense
   3  Refused. The message says why
   4  Not found
   5  Took too long
   6  Something comes first: a question is open, or an earlier version is being looked at
   7  The profile has problems, or would have
   8  Doma or the system can't be built
   9  Something Doma needs isn't running or can't be reached
  10  Anything else";

/// Everything about a Doma desktop and its development, from a terminal.
#[derive(Debug, Parser)]
#[command(name = "doma", version, arg_required_else_help = true, after_help = EXIT_CODES)]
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
    /// Say what is new, not active yet, not committed and not pushed. Short for doma profile status
    Status(profile::Place),
    /// Put files from your home folder into your repository
    Include(files::Include),
    /// Leave files out of your repository
    Exclude(files::Exclude),
    /// Say which packages in your projects are on the public list of known holes
    Holes(holes::Args),
    /// Say whether a bad package was ever on this computer, when, and what it could read
    Hit(hit::Args),
    /// Say what a project starts without telling you, such as hooks of Claude Code
    Look(look::Look),
    /// Keys and passwords: whether they are open, their names, and commands that need them
    Keys(keys::Args),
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
        Command::Status(place) => profile::run(profile::Args::status(place)),
        Command::Include(args) => files::include(args),
        Command::Exclude(args) => files::exclude(args),
        Command::Holes(args) => holes::run(&args),
        Command::Hit(args) => hit::run(&args),
        Command::Look(args) => look::look(&args),
        Command::Keys(args) => keys::run(args),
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
