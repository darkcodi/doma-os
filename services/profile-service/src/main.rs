//! `doma-profile-service`: serves `os.doma.Profile1` for the whole session.

use clap::Parser;
use doma_profile_service::bus::{Interface, speak};
use doma_profile_service::error::{Failure, Result};
use doma_profile_service::places::Places;
use doma_profile_service::service::Service;
use doma_profile_service::{arrivals, builds, desktop, folders, included, others, upkeep, watch};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

/// How long the last answers may take before this service makes room for the next one.
const LAST_ANSWERS: Duration = Duration::from_secs(5);

/// The only program that writes your profile. Started by the session.
#[derive(Parser)]
#[command(version)]
struct Line {
    #[command(subcommand)]
    work: Option<Work>,
    /// The system that is running. /run/current-system, unless named, and the made-up one on a virtual screen.
    #[arg(long)]
    system: Option<PathBuf>,
    /// The file that says who owns this computer.
    #[arg(long, default_value = "/etc/doma/system.json")]
    about: PathBuf,
}

/// What the service has other processes of its own for.
#[derive(clap::Subcommand)]
enum Work {
    /// Writes a picture as PNG, no larger than a display.
    #[command(hide = true)]
    ShrinkPicture { from: PathBuf, to: PathBuf },
}

fn main() -> ExitCode {
    let line = Line::parse();
    let level = tracing_subscriber::EnvFilter::try_from_env("DOMA_LOG");
    tracing_subscriber::fmt()
        .with_env_filter(level.unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        // The session's log adds its own time and has no colors.
        .without_time()
        .with_ansi(false)
        // If the log can't be written, on a full disk for example, the service goes on without it.
        .log_internal_errors(false)
        .init();
    let done = match &line.work {
        Some(Work::ShrinkPicture { from, to }) => upkeep::shrink(from, to),
        None => serve(line),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}

fn serve(line: Line) -> Result<()> {
    let here = Places::here()?;
    let on_a_screen = std::env::var_os("DOMA_SCREEN").and(here.home.parent());
    let system = line
        .system
        .or(on_a_screen.map(|folder| folder.join("system")));
    let places = Places {
        system: system.unwrap_or_else(|| here.system.clone()),
        about: line.about,
        ..here
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Failure::failed(format!("The profile service can't start: {error}")))?;
    runtime.block_on(async {
        let (service, mut news) = Service::new(places);
        // Whoever asks first gets a real answer.
        let first = |service: &Arc<Service>| {
            let writer = service.write()?;
            included::sweep(&writer);
            writer.reload();
            Ok(())
        };
        service.apart(first).await?;
        // Nobody knew anything before, so nothing has changed.
        while news.try_recv().is_ok() {}
        let interface = Interface {
            service: Arc::clone(&service),
        };
        let name = doma_bus::PROFILE;
        let bus = zbus::connection::Builder::session()
            .serve_at(name.path, interface)
            .name(name.bus)
            .build()
            .await?;
        service.is_on(&bus);
        let emitter = zbus::object_server::SignalEmitter::new(&bus, name.path)?.into_owned();
        tokio::spawn(speak(Arc::clone(&service), emitter, news));
        tokio::spawn(folders::follow(Arc::clone(&service)));
        let settling = Arc::clone(&service);
        tokio::spawn(async move {
            if let Err(failure) = settling.apart(|service| included::settle(service)).await {
                tracing::warn!("Included files can't be written: {failure}");
            }
        });
        tokio::spawn(arrivals::follow(Arc::clone(&service)));
        tokio::spawn(upkeep::follow(Arc::clone(&service)));
        tokio::spawn(others::updates::follow(Arc::clone(&service)));
        tokio::spawn(builds::follow(Arc::clone(&service)));
        let watching = tokio::spawn(watch::follow(Arc::clone(&service)));
        tokio::spawn(async move {
            if let Ok(Err(failure)) = watching.await {
                tracing::error!("{failure}");
            }
        });
        tokio::select! {
            () = bus.closed() => Err(Failure::failed("The session bus is gone.")),
            () = desktop::follow(Arc::clone(&service)) => {
                // Whoever asks from now on starts the next one. Those who asked before still get their answer.
                bus.release_name(name.bus).await?;
                let _ = tokio::time::timeout(LAST_ANSWERS, bus.graceful_shutdown()).await;
                Ok(())
            }
        }
    })
}
