//! Puts Doma on a computer.
//!
//! `doma-installer` opens the window. `doma-installer --engine` is started by the window with all rights and does the work.

use doma_installer_app::engine::Engine;
use doma_installer_app::fake::{self, FakeComputer};
use doma_installer_app::networks::Networks;
use doma_installer_app::real::Real;
use doma_installer_app::remote::{self, ENGINE, Remote};
use doma_installer_app::view::{APP, Installer};
use doma_platform::network::{Network, NetworkManager};
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|word| word == ENGINE)
    {
        return engine();
    }
    // Neither the engine nor the network has to be there for the window to open. It says what is missing.
    let (engine, network): (Arc<dyn Engine>, Networks) = match pretended() {
        Some(computer) => (
            Arc::new(computer),
            Networks::new(|| async { Some(Arc::new(fake::networks()) as Arc<dyn Network>) }),
        ),
        None => (Arc::new(Remote::default()), Networks::new(network)),
    };
    doma_toolkit::run(APP, move |start, cx| {
        Installer::new(engine.clone(), network.clone(), start, cx)
    })
}

fn refuse(why: &str) -> ExitCode {
    eprintln!("doma-installer: {why}");
    ExitCode::FAILURE
}

/// The process with all rights. It talks to nobody but the window that started it.
fn engine() -> ExitCode {
    if !rustix::process::geteuid().is_root() {
        return refuse("The engine needs all rights.");
    }
    match Real::new(doma_installer::Places::default()) {
        Ok(real) => {
            remote::serve(Arc::new(real), std::io::stdin(), std::io::stdout());
            ExitCode::SUCCESS
        }
        Err(trouble) => refuse(&trouble.message),
    }
}

async fn network() -> Option<Arc<dyn Network>> {
    match zbus::Connection::system().await {
        Ok(bus) => Some(Arc::new(NetworkManager::start(&bus).await)),
        Err(error) => {
            eprintln!("doma-installer: the system bus can't be reached: {error}");
            None
        }
    }
}

/// Tests use a computer that isn't there: `doma-installer moving` is one of the [`fake::scenario`]s. Only on a virtual
/// screen, so that nobody ever believes to have installed Doma.
fn pretended() -> Option<FakeComputer> {
    std::env::var_os("DOMA_SCREEN")?;
    let name = std::env::args().nth(1).unwrap_or_else(|| "offline".into());
    fake::scenario(&name).map(FakeComputer::new)
}
