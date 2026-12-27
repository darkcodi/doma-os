//! `doma-firefox-look`: gives the profiles of Firefox Doma's look, and ends. Started by systemd, as the owner.

use clap::Parser;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

/// Gives the profiles of Firefox Doma's look. What somebody has changed there stays.
#[derive(Parser)]
#[command(version)]
struct Options {
    /// The folder with Doma's userChrome.css and userContent.css. The links lead there
    #[arg(long)]
    sheets: PathBuf,
    /// Ends once nothing has happened for this many milliseconds
    #[arg(long, default_value_t = 1000)]
    quiet: u64,
    /// The same as long as a profile or its folder is still missing, also on a slow computer
    #[arg(long, default_value_t = 60_000)]
    first: u64,
}

fn main() -> ExitCode {
    let options = Options::parse();
    doma_log::start("info");
    let Some(home) = std::env::home_dir().filter(|home| home.is_absolute()) else {
        tracing::error!("there is no home folder");
        return ExitCode::FAILURE;
    };
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let places = doma_firefox_look::places(&home, config);
    let [quiet, first] = [options.quiet, options.first].map(Duration::from_millis);
    doma_firefox_look::keep_dressing(&places, &options.sheets, quiet, first);
    ExitCode::SUCCESS
}
