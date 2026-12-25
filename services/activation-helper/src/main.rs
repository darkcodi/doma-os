//! `doma-activation-helper`: serves `os.doma.Activation1`, and starts itself again for every change to the system.

use clap::{Args, Parser, Subcommand};
use doma_activation_helper::change::{Changer, Outcome, Target, When, write_whole};
use doma_activation_helper::error::{Error, Result};
use doma_activation_helper::helper::{Helper, Interface};
use doma_activation_helper::nix::Nix;
use doma_activation_helper::places::Places;
use doma_bus::ACTIVATION;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

/// Switches to a system the owner approved. Started by the system bus.
#[derive(Parser)]
#[command(version)]
struct Line {
    #[command(flatten)]
    places: Places,
    /// The file that says who owns this computer.
    #[arg(long, default_value = "/etc/doma/system.json")]
    owner: PathBuf,
    /// The bus to serve, if it isn't the system bus.
    #[arg(long)]
    bus: Option<String>,
    /// Seconds without a request after which the helper ends. The bus starts it again.
    #[arg(long, default_value_t = 30)]
    idle: u64,
    /// The most memory that working out a change may take.
    #[arg(long, default_value = "2G")]
    memory: String,
    #[command(subcommand)]
    change: Option<Change>,
}

/// The helper calls itself with these, in a unit of its own.
#[derive(Subcommand)]
enum Change {
    /// Switches, or leaves everything as it was.
    Switch {
        when: When,
        #[command(flatten)]
        target: To,
        #[arg(long)]
        outcome: PathBuf,
    },
    /// Removes old versions.
    Tidy {
        #[arg(long)]
        days: u32,
        #[arg(long)]
        outcome: PathBuf,
    },
    /// Finishes what was interrupted.
    Recover {
        #[arg(long)]
        outcome: PathBuf,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct To {
    #[arg(long)]
    system: Option<PathBuf>,
    #[arg(long)]
    generation: Option<u64>,
}

fn main() -> ExitCode {
    let line = Line::parse();
    let level = tracing_subscriber::EnvFilter::try_from_default_env();
    tracing_subscriber::fmt()
        .with_env_filter(level.unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        // The system's log adds its own time and has no colors.
        .without_time()
        .with_ansi(false)
        .init();
    let done = match line.change {
        Some(change) => carry_out(&line.places, change),
        None => serve(line),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn carry_out(places: &Places, change: Change) -> Result<()> {
    let changer = Changer::new(places);
    let (result, outcome) = match change {
        Change::Switch {
            when,
            target,
            outcome,
        } => {
            let target = match (target.system, target.generation) {
                (Some(system), _) => Target::System(system),
                (None, Some(generation)) => Target::Generation(generation),
                (None, None) => return Err(Error::refused("There is nothing to switch to.")),
            };
            (changer.switch(&target, when), outcome)
        }
        Change::Tidy { days, outcome } => (changer.tidy(days), outcome),
        Change::Recover { outcome } => {
            let recovered = changer.recover();
            (recovered.map(|()| Outcome::Removed(Vec::new())), outcome)
        }
    };
    let result = result.unwrap_or_else(|error| Outcome::Failed {
        kind: error.kind,
        text: error.text,
    });
    write_whole(&outcome, &result)
}

fn serve(line: Line) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Error::failed(format!("The activation helper can't start: {error}")))?;
    runtime.block_on(async {
        let nix = Nix {
            memory: line.memory,
            ..Nix::new(line.places.clone())
        };
        let helper = Arc::new(Helper::new(line.places, nix, line.owner)?);
        let odd = |error: zbus::Error| Error::failed(format!("The system bus: {error}"));
        let builder = match &line.bus {
            Some(address) => zbus::connection::Builder::address(address.as_str()),
            None => zbus::connection::Builder::system(),
        };
        let interface = Interface {
            helper: Arc::clone(&helper),
        };
        let connection = builder
            .serve_at(ACTIVATION.path, interface)
            .name(ACTIVATION.bus)
            .build()
            .await
            .map_err(odd)?;
        tokio::select! {
            () = helper.idle(Duration::from_secs(line.idle)) => {}
            () = connection.closed() => return Err(Error::failed("The system bus is gone.")),
        }
        // Without the name, the next request starts a new helper. Those that are here already get their answer.
        connection.release_name(ACTIVATION.bus).await.map_err(odd)?;
        connection.graceful_shutdown().await;
        Ok(())
    })
}
