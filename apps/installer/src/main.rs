//! Puts Doma on a computer.
//!
//! `doma-installer` opens the window. `doma-installer --engine` is started by the window with all rights and does the work.

use doma_installer_app::engine::Engine;
use doma_installer_app::fake::{self, FakeComputer};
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
    let (engine, network): (Arc<dyn Engine>, Arc<dyn Network>) = match pretended() {
        Some(computer) => {
            let _runtime = doma_toolkit::enter_runtime();
            (Arc::new(computer), Arc::new(fake::networks()))
        }
        None => match (Remote::start(), network()) {
            (Ok(engine), Some(network)) => (Arc::new(engine), Arc::new(network)),
            (Err(error), _) => {
                return refuse(&format!("The installer can't start its engine: {error}"));
            }
            (_, None) => return refuse("The installer can't reach the system bus."),
        },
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

fn network() -> Option<NetworkManager> {
    let _runtime = doma_toolkit::enter_runtime();
    let (send, receive) = std::sync::mpsc::channel();
    tokio::spawn(async move {
        let network = match zbus::Connection::system().await {
            Ok(bus) => Some(NetworkManager::start(&bus).await),
            Err(_) => None,
        };
        let _ = send.send(network);
    });
    receive.recv().ok().flatten()
}

/// Tests use a computer that isn't there: `doma-installer moving` is one of the [`fake::scenario`]s. Only on a virtual
/// screen, so that nobody ever believes to have installed Doma.
fn pretended() -> Option<FakeComputer> {
    std::env::var_os("DOMA_SCREEN")?;
    let name = std::env::args().nth(1).unwrap_or_else(|| "offline".into());
    fake::scenario(&name).map(FakeComputer::new)
}
