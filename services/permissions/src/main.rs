//! `doma-permission-service`: serves `os.doma.Permissions1`. The bus starts it when somebody asks something.

use clap::Parser;
use doma_bus::PERMISSIONS;
use doma_permission_service::bus::Interface;
use doma_permission_service::places::Places;
use doma_permission_service::service::{Pace, Service};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};
use zbus::fdo::RequestNameFlags;

/// How long the last answers may take before this service makes room for the next one.
const LAST_ANSWERS: Duration = Duration::from_secs(5);

/// Keeps what each app may do. Started by the message bus.
#[derive(Parser)]
#[command(version)]
struct Line {
    /// For tests: how many seconds a question can wait.
    #[arg(long, hide = true)]
    question: Option<u64>,
    /// For tests: how many seconds after its start an app needs no window.
    #[arg(long, hide = true)]
    young: Option<u64>,
    /// For tests: after how many seconds without an app this service ends.
    #[arg(long, hide = true)]
    linger: Option<u64>,
}

fn main() -> ExitCode {
    let line = Line::parse();
    doma_who::settle();
    doma_log::start("info");
    let usual = Pace::default();
    let or = |seconds: Option<u64>, usual| seconds.map_or(usual, Duration::from_secs);
    let pace = Pace {
        question: or(line.question, usual.question),
        young: or(line.young, usual.young),
        linger: or(line.linger, usual.linger),
    };
    match serve(pace) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn serve(pace: Pace) -> Result<(), Box<dyn std::error::Error>> {
    let places = Places::here()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut end = signal(SignalKind::terminate())?;
        let bus = zbus::connection::Builder::session().build().await?;
        let service = Service::new(places, pace, bus.clone()).await?;
        let interface = Interface {
            service: Arc::clone(&service),
        };
        // First the object, then the name: whoever sees the name can ask at once.
        bus.object_server().at(PERMISSIONS.path, interface).await?;
        bus.request_name_with_flags(PERMISSIONS.bus, RequestNameFlags::DO_NOT_QUEUE)
            .await?;
        service.begin();
        tokio::spawn(Arc::clone(&service).conduct());
        tokio::select! {
            () = bus.closed() => {}
            _ = end.recv() => {}
            () = service.over() => {
                // Whoever asks from now on starts the next one. Those who asked before still get their answer.
                bus.release_name(PERMISSIONS.bus).await?;
                let _ = tokio::time::timeout(LAST_ANSWERS, bus.graceful_shutdown()).await;
            }
        }
        service.end();
        Ok(())
    })
}
