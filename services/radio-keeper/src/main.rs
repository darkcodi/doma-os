//! `doma-radio-keeper`: remembers which radios are off. Started by systemd, never by hand.

use clap::Parser;
use doma_radio_keeper::bus::Bus;
use doma_radio_keeper::{Places, keep, keep_bluetooth};
use std::os::unix::net::UnixDatagram;
use std::process::ExitCode;
use tokio::signal::unix::{SignalKind, signal};

/// Remembers which radios are off, and turns them off again after a restart.
#[derive(Parser)]
#[command(version)]
struct Options {
    /// Turn the switch for Bluetooth off if a program has turned off the radios themselves, and end. For the moment before
    /// BlueZ ends
    #[arg(long)]
    bluetooth_ends: bool,
}

fn main() -> ExitCode {
    let options = Options::parse();
    tracing_subscriber::fmt()
        // The journal has the time already.
        .without_time()
        .with_target(false)
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .init();
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options) -> std::io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (places, bus) = (Places::default(), Bus::default());
    runtime.block_on(async {
        if options.bluetooth_ends {
            return keep_bluetooth(&places, &bus).await;
        }
        let mut end = signal(SignalKind::terminate())?;
        let end = async move { _ = end.recv().await };
        keep(&places, &bus, tell_systemd, end).await
    })
}

/// From here on, NetworkManager and BlueZ may start.
fn tell_systemd() {
    let Some(socket) = std::env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    let told = UnixDatagram::unbound().and_then(|from| from.send_to(b"READY=1", socket));
    if let Err(e) = told {
        tracing::error!("systemd can't be told that this is ready: {e}");
    }
}
