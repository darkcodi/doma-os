//! `doma-folder-helper`: moves and mounts kept folders. Started by systemd and the bus, never by hand.

use clap::Parser;
use doma_folder_helper::job::{NoSteps, PauseAt, Step, Steps};
use doma_folder_helper::mounter::{Kernel, sees_all_mounts};
use doma_folder_helper::roots::SystemClock;
use doma_folder_helper::{Helper, Places, disk, service};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use tokio::signal::unix::{SignalKind, signal};

/// Keeps folders after a restart. Without options, answers on the system bus as os.doma.Folders.
#[derive(Parser)]
#[command(version)]
struct Options {
    /// Finish interrupted moves, mount the kept folders and clear away the others. For the start of the computer
    #[arg(long)]
    boot: bool,

    /// Erase what was cleared away longer ago than the days that are set, and end. For a timer
    #[arg(long, conflicts_with = "boot")]
    tidy: bool,

    /// Where persistent storage is
    #[arg(long, default_value = "/persistent")]
    persistent: PathBuf,

    /// Where the previous roots are
    #[arg(long, default_value = "/run/doma/old-roots")]
    old_roots: PathBuf,

    /// For tests in a virtual machine: stop for good at this step and say so in the journal, so that the test can cut
    /// the power there
    #[arg(long, value_name = "STEP")]
    pause_at: Option<Step>,

    /// For the same tests: name all steps and end
    #[arg(long)]
    list_steps: bool,
}

fn main() -> ExitCode {
    let options = Options::parse();
    if options.list_steps {
        for step in Step::ALL {
            println!("{step}");
        }
        return ExitCode::SUCCESS;
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        // The journal has the time already.
        .without_time()
        .with_target(false)
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .init();
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    if !rustix::process::geteuid().is_root() {
        return Err("The folder helper has to run as root. The system starts it by itself.".into());
    }
    match sees_all_mounts() {
        Ok(true) => {}
        Ok(false) => {
            return Err(
                "This service has a mount namespace of its own, so nobody would see the folders it mounts. \
                 Remove options such as ProtectSystem= and PrivateTmp= from its unit."
                    .into(),
            );
        }
        Err(e) => return Err(format!("The mounts of this service can't be checked: {e}")),
    }
    disk::raise_open_files();
    let steps: Arc<dyn Steps> = match options.pause_at {
        Some(step) => Arc::new(PauseAt(step)),
        None => Arc::new(NoSteps),
    };
    let places = Places {
        persistent: options.persistent,
        old_roots: options.old_roots,
        ..Places::default()
    };
    let helper = Helper::new(places, Arc::new(Kernel), steps, Arc::new(SystemClock));
    let _only = helper.only_one().map_err(|e| e.to_string())?;
    if options.boot {
        let problems = helper.boot();
        return match problems.len() {
            0 => Ok(()),
            1 => Err("There was a problem with a kept folder. See above.".into()),
            n => Err(format!(
                "There were {n} problems with kept folders. See above."
            )),
        };
    }
    if options.tidy {
        return helper.tidy_up().map_err(|e| e.to_string());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        // Enough for all moves that can go on at once, and a limit for a program that asks without end.
        .max_blocking_threads(64)
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut end = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        let stop = async move {
            end.recv().await;
        };
        service::serve(Arc::new(helper), zbus::connection::Builder::system(), stop)
            .await
            .map_err(|e| format!("The system bus can't be used: {e}"))
    })
}
