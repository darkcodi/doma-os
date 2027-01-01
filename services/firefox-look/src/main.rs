//! `doma-firefox-look`: gives the profiles of Firefox Doma's look, and ends. Started by systemd, as the owner.

use clap::Parser;
use doma_bus::GuardFilesProxy;
use futures_util::StreamExt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

/// Gives the profiles of Firefox Doma's look. What somebody has changed there stays.
#[derive(Parser)]
#[command(version)]
struct Options {
    /// During an update, wait for the guard to recognize this build before opening any profiles
    #[arg(long)]
    wait_for_guard: bool,
    /// The folder with Doma's userChrome.css and userContent.css. The links lead there
    #[arg(long)]
    sheets: PathBuf,
    /// The file that says where the messenger of Doma Keys is. Firefox only finds it by a link in the home folder
    #[arg(long)]
    keys: Option<PathBuf>,
    /// Ends once nothing has happened for this many milliseconds
    #[arg(long, default_value_t = 1000)]
    quiet: u64,
    /// The same as long as a profile or its folder is still missing, also on a slow computer
    #[arg(long, default_value_t = 60_000)]
    first: u64,
}

/// NixOS starts user services before replacing the guard. An older guard may not know this question at all.
/// Subscribe before asking, so a replacement or a change to the kernel's list can't be missed.
async fn ready() -> zbus::Result<()> {
    let bus = zbus::Connection::system().await?;
    let guard = GuardFilesProxy::builder(&bus)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let mut owners = guard.inner().receive_owner_changed().await?;
    let mut changes = guard.receive_files_changed().await?;
    loop {
        if matches!(guard.program_ready("firefox").await, Ok(true)) {
            return Ok(());
        }
        tokio::select! {
            Some(_) = owners.next() => {}
            Some(_) = changes.next() => {}
            else => return Err(zbus::Error::Failure("The guard is gone.".into())),
        }
    }
}

fn wait_for_guard() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        // The new guard can spend a minute looking for second names of protected files before the old protection goes away.
        tokio::time::timeout(Duration::from_secs(90), ready()).await??;
        Ok(())
    })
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
    if options.wait_for_guard
        && let Err(why) = wait_for_guard()
    {
        tracing::error!("The guard isn't ready for Firefox: {why}");
        return ExitCode::FAILURE;
    }
    let [quiet, first] = [options.quiet, options.first].map(Duration::from_millis);
    doma_firefox_look::keep_dressing(
        &places,
        &options.sheets,
        options.keys.as_deref().map(|file| (home.as_path(), file)),
        quiet,
        first,
    );
    ExitCode::SUCCESS
}
