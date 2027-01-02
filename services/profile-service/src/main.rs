//! `doma-profile-service`: serves `os.doma.Profile1` for the whole session.

use clap::{Parser, Subcommand};
use doma_profile_service::bus::{Interface, speak};
use doma_profile_service::error::{Failure, Result};
use doma_profile_service::firefox::Theirs;
use doma_profile_service::places::{Places, boot};
use doma_profile_service::service::Service;
use doma_profile_service::{
    apps, arrivals, builds, desktop, downloads, file_apps, firefox, folders, included, names,
    notes, others, start, upkeep, watch,
};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

/// How long the last answers may take before this service makes room for the next one.
const LAST_ANSWERS: Duration = Duration::from_secs(5);

/// The only program that writes your profile. Started by the session.
#[derive(Parser)]
#[command(version)]
pub struct Line {
    /// The system that is running. /run/current-system, unless named, and the made-up one on a virtual screen.
    #[arg(long)]
    system: Option<PathBuf>,
    /// The file that says who owns this computer.
    #[arg(long, default_value = "/etc/doma/system.json")]
    about: PathBuf,
    #[command(subcommand)]
    instead: Option<Instead>,
}

/// Something else than serving the session.
#[derive(Subcommand)]
enum Instead {
    /// Before anybody can sign in: goes to the version that somebody has chosen in the menu before the start.
    Arrive {
        /// How many seconds the way to that version may take.
        #[arg(long, default_value_t = start::PATIENCE.as_secs())]
        patience: u64,
    },
}

fn main() -> ExitCode {
    // This program once more, which only unpacks a stranger's file.
    let mut arguments = std::env::args_os().skip(1);
    if arguments
        .next()
        .is_some_and(|first| first == doma_downloads::HELPER)
    {
        return doma_downloads::help(arguments);
    }
    let line = Line::parse();
    leave_doma_keys_alone();
    doma_who::settle();
    doma_log::start("info");
    match serve(line, firefox::of_the_owner) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            tracing::error!("{failure}");
            ExitCode::FAILURE
        }
    }
}

/// `ssh` of this program uses the key that stands in a file. Doma Keys would ask the owner, who doesn't have to be there when this looks for
/// changes. An agent that the owner has started themselves goes on.
fn leave_doma_keys_alone() {
    const AGENT: &str = "SSH_AUTH_SOCK";
    if std::env::var_os(AGENT).is_some_and(|agent| agent == "/run/doma-keys/ssh") {
        // SAFETY: there is no other thread yet that could read it.
        unsafe { std::env::remove_var(AGENT) };
    }
}

/// `theirs` says which Firefox this service looks after. Tests have one of their own.
pub fn serve(line: Line, theirs: impl FnOnce(&Places) -> Option<Theirs>) -> Result<()> {
    let here = Places::here()?;
    let on_a_screen = std::env::var_os("DOMA_SCREEN").and(here.home.parent());
    // For the owner's session, there is one system. Everybody can have systemd start this program with other words, and it copies from there.
    let is_named = on_a_screen.is_some() || line.instead.is_some();
    let system = line.system.filter(|_| is_named);
    let system = system.or(on_a_screen.map(|folder| folder.join("system")));
    let mut places = Places {
        system: system.unwrap_or_else(|| here.system.clone()),
        about: match is_named {
            true => line.about,
            false => here.about.clone(),
        },
        ..here
    };
    if let Some(Instead::Arrive { patience }) = line.instead {
        start::arrive(&places, &boot(), Duration::from_secs(patience));
        return Ok(());
    }
    places.firefox = theirs(&places);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Failure::failed(format!("The profile service can't start: {error}")))?;
    runtime.block_on(async {
        let (service, mut news) = Service::new(places);
        service.held.serves();
        doma_profile_service::held::guards_snapshots(&service);
        doma_profile_service::printers::connect(&service);
        // Whoever asks first gets a real answer.
        let first = |service: &Arc<Service>| {
            let writer = service.write()?;
            included::sweep(&writer);
            writer.reload();
            drop(writer);
            file_apps::sweep(service);
            let state = std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && std::env::var_os("DOMA_STATE").is_none())
                .map(|p| p.join("doma"))
                .unwrap_or_else(|| service.places.state.clone());
            if let Err(error) = doma_profile_service::preferences::start(service, &state) {
                tracing::warn!("App settings could not be restored: {error}");
            }
            service.automatic.restore(service);
            Ok(())
        };
        service.apart(first).await?;
        firefox::begin(&service).await;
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
        tokio::spawn(doma_profile_service::automatic::follow(Arc::clone(
            &service,
        )));
        tokio::spawn(doma_profile_service::carrier::follow(Arc::clone(&service)));
        let emitter = zbus::object_server::SignalEmitter::new(&bus, name.path)?.into_owned();
        tokio::spawn(speak(Arc::clone(&service), emitter, news));
        tokio::spawn(folders::follow(Arc::clone(&service)));
        tokio::spawn(doma_profile_service::first_start::follow(Arc::clone(
            &service,
        )));
        tokio::spawn(doma_profile_service::printers::follow(Arc::clone(&service)));
        let settling = Arc::clone(&service);
        tokio::spawn(async move {
            // Otherwise the kernel refuses what goes into a protected folder.
            doma_profile_service::protected::say_here(&settling).await;
            if let Err(failure) = settling.apart(|service| included::settle(service)).await {
                tracing::warn!("Included files can't be written: {failure}");
            }
            if let Err(failure) = settling
                .apart(|service| downloads::add_links(service))
                .await
            {
                tracing::warn!("{failure}");
            }
            if let Err(failure) = doma_profile_service::flathub::add_links(&settling).await {
                tracing::warn!("The links of apps from Flathub can't be added: {failure}");
            }
        });
        tokio::spawn(firefox::stay(Arc::clone(&service)));
        tokio::spawn(arrivals::follow(Arc::clone(&service)));
        tokio::spawn(doma_profile_service::protected::follow(Arc::clone(
            &service,
        )));
        tokio::spawn(upkeep::follow(Arc::clone(&service)));
        tokio::spawn(others::updates::follow(Arc::clone(&service)));
        tokio::spawn(builds::follow(Arc::clone(&service)));
        tokio::spawn(apps::follow(Arc::clone(&service)));
        tokio::spawn(names::follow(Arc::clone(&service)));
        tokio::spawn(notes::follow(Arc::clone(&service)));
        tokio::spawn(doma_profile_service::written::follow(Arc::clone(&service)));
        tokio::spawn(start::follow(Arc::clone(&service)));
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
