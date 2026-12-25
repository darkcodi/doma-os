//! `doma-portal`: started by the session bus when an app asks something of the desktop, and gone half a minute later.
//!
//! `doma-portal dialog` shows one dialog instead: see [`doma_portal::dialogs`]. The service starts itself like that for every
//! question.

use std::{process::ExitCode, time::Duration};

use doma_portal::{
    cast::Places,
    dialogs,
    service::{NAME, Portal, Windows},
};

/// The bus starts it again with the next question.
const REST: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some(dialogs::DIALOG) => {
            eprintln!("doma-portal: the windows for questions aren't part of this version yet.");
            return ExitCode::FAILURE;
        }
        Some(other) => {
            eprintln!(
                "\"{other}\" means nothing here. The session bus starts doma-portal without anything, and doma-portal {} \
                 shows the question on its standard input.",
                dialogs::DIALOG
            );
            return ExitCode::from(2);
        }
        None => {}
    }
    let level = tracing_subscriber::EnvFilter::try_from_env("DOMA_LOG");
    tracing_subscriber::fmt()
        .with_env_filter(level.unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        // The system's log adds its own time and has no colors.
        .without_time()
        .with_ansi(false)
        .init();
    match serve() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn serve() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("doma-portal can't start: {error}"))?;
    runtime.block_on(async {
        let bus = |error: zbus::Error| {
            format!("doma-portal can't answer on the session bus: {error}. Is another one running?")
        };
        let connection = zbus::Connection::session().await.map_err(bus)?;
        let portal = Portal::new(Windows, Places::default());
        portal.serve(&connection).await.map_err(bus)?;
        loop {
            portal.rest(REST).await;
            // From here on, the bus starts a new one. A question that came a moment before is still answered.
            connection.release_name(NAME).await.map_err(bus)?;
            let late = tokio::time::timeout(Duration::from_millis(200), portal.is_needed());
            if late.await.is_err() {
                return Ok(());
            }
            connection.request_name(NAME).await.map_err(bus)?;
        }
    })
}
