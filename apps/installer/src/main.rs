//! Puts Doma on a computer.
//!
//! `doma-installer` opens the window. `doma-installer --engine` is started by the window with all rights and does the work.
//! Two more jobs have no window: `--live-home` when the live desktop starts, and `--make-image` while an image is made
//! (`nix/iso/from-source.nix`).

use doma_installer_app::engine::Engine;
use doma_installer_app::fake::{self, FakeComputer};
use doma_installer_app::networks::Networks;
use doma_installer_app::real::Real;
use doma_installer_app::remote::{self, ENGINE, Remote};
use doma_installer_app::typing::Typing;
use doma_installer_app::view::{APP, Installer};
use doma_platform::network::{Network, NetworkManager};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    let words: Vec<_> = std::env::args_os().skip(1).collect();
    match &words[..] {
        [word, ..] if word == ENGINE => return engine(),
        [word, profile, built, to] if word == "--make-image" => {
            return make_image(Path::new(profile), Path::new(built), Path::new(to));
        }
        [word, home] if word == "--live-home" => {
            let places = doma_installer::Places::default();
            let job = doma_installer::Job::quiet();
            return match doma_installer::live::fill(&places, Path::new(home), &job) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => refuse(&error.message),
            };
        }
        _ => {}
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
        let typing = Typing::of_the_session();
        Installer::new(engine.clone(), network.clone(), typing, start, cx)
    })
}

/// Writes the image `to`, and `to.work` beside it on the way.
fn make_image(profile: &Path, built: &Path, to: &Path) -> ExitCode {
    let work = to.with_extension("work");
    let job = doma_installer::Job::quiet();
    if let Err(error) = std::fs::create_dir(&work) {
        return refuse(&format!("{}: {error}", work.display()));
    }
    let done = doma_installer::image::from_folder(profile, built, to, &work, &job)
        .map_err(|error| format!("{} {}", error, error.details));
    // What is left would become a part of the image's folder in the Nix store.
    let cleaned = doma_installer::image::clean(&work)
        .map_err(|error| format!("{} can't be deleted: {error}", work.display()));
    match done.and(cleaned) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => refuse(&why),
    }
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

/// Tests use a computer that isn't there: `doma-installer repository` is one of the [`fake::scenario`]s. Only on a virtual
/// screen, so that nobody ever believes to have installed Doma.
fn pretended() -> Option<FakeComputer> {
    std::env::var_os("DOMA_SCREEN")?;
    let name = std::env::args().nth(1).unwrap_or_else(|| "offline".into());
    fake::scenario(&name).map(FakeComputer::new)
}
