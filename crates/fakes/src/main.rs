//! `doma-fake`: stands in for the parts of Doma that a virtual screen can't have for real.
//!
//! | Command | Stands in for |
//! | --- | --- |
//! | `activation` | The activation helper, which is root and switches the system |
//! | `folders` | The folder helper, which is root and mounts |
//! | `starts` | The service that puts away what would start by itself, os.doma.Starts |
//! | `confirm` | The owner, who answers when a program from outside Doma wants a change |
//! | `login` | greetd, which needs PAM and a display |
//! | `nix` | Nix, for the apps that the profile service gets. Every made-up system has it as `sw/bin/nix` |
//! | `guard` | Root, for the guard. It becomes the real one, which can stop nobody here. `guard-wish open FILE` is a program that asks first |
//! | `systemd` | The list of services that Services shows |
//! | `keys` | Doma Keys and the guard, with the entries and the log of somebody called Sam. `keys-wish` lets something happen in it, such as `lock` |
//! | `keys-real` | Root and systemd, for the real service of Doma Keys. It begins empty and is open. `keys-wish sign-in amber` opens it again |
//! | `cups` | The print service. `cups-wish` lets something happen in it, such as `empty canon` |
//! | `app` | A third-party app that is installed in the version that runs |
//! | `computer` | Nothing. It makes the system and the apps that a screen begins with |
//! | `home` | Nothing. It fills a home folder for `tests/run-screen.sh`, and does the same as `computer` |
//!
//! The bus of a screen starts the first three and the guard, through the service files in `data/`. Everything else on a screen is the real
//! program. It is never part of a package or an image, and refuses to work anywhere but on a virtual screen.
//!
//! Every call is written to `fake-calls.jsonl` in Doma's folder for state, and `fake.toml` there says what should go wrong
//! (see [`wishes`]).

mod activation;
mod app;
mod calls;
mod confirm;
mod cups;
mod folders;
mod guard;
mod home;
mod keys;
mod login;
mod moves;
mod nix;
mod real_keys;
mod screen;
mod starts;
mod store;
mod systemd;
mod wishes;

use clap::{Parser, Subcommand};
use doma_bus::types::Name;
use screen::Screen;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use tokio::signal::unix::{SignalKind, signal};
use zbus::object_server::Interface;

/// Stands in for parts of Doma on a virtual screen, and refuses to run anywhere else.
#[derive(Debug, Parser)]
#[command(name = "doma-fake", version)]
struct Arguments {
    #[command(subcommand)]
    part: Part,
}

#[derive(Debug, Subcommand)]
enum Part {
    /// The activation helper: prepares and switches without Nix
    Activation {
        /// What never works
        #[arg(long, value_name = "STEP")]
        fail: Option<wishes::Fail>,
    },
    /// The folder helper: moves kept folders below DOMA_PERSISTENT and links to them
    Folders,
    /// What starts by itself from the home folder, os.doma.Starts
    Starts {
        /// Do what the start of the computer does, and end
        #[arg(long)]
        boot: bool,
    },
    /// The prompt: answers yes or no, as DOMA_CONFIRM says
    Confirm,
    /// The login service at GREETD_SOCK. User and password are amber
    Login {
        /// A greeter to run. The login service ends with it
        #[arg(last = true)]
        greeter: Vec<OsString>,
    },
    /// The print service, with printers that nobody has
    Cups {
        /// `studio`: one prints and one has no paper. `quiet`: nothing waits. `none`: no printer
        #[arg(default_value = "quiet")]
        world: String,
    },
    /// systemd, with services that nobody has
    Systemd,
    /// Doma Keys, with entries that open nothing
    Keys,
    /// The real service of Doma Keys, empty and open
    KeysReal,
    /// Lets something happen in the made-up Doma Keys, such as: lock. Anything else names all of them
    KeysWish {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// The guard, the real one. Without root it protects nothing
    Guard,
    /// A program that lets the guard stop it, such as: open ~/.ssh/id_ed25519
    GuardWish {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Lets something happen in the made-up print service, such as: print hp 5 Shot list.pdf
    CupsWish {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// An app that is installed on this screen: a window with its name
    App {
        /// As in the profile, such as blender
        name: String,
    },
    /// Nix, as far as it is needed to get apps
    Nix {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        arguments: Vec<String>,
    },
    /// Makes the system that the screen begins with, with the apps of its profile
    Computer,
    /// Makes HOME from a fixture, for tests/run-screen.sh
    Home {
        /// Such as tests/fixtures/temporary-home
        fixture: PathBuf,
    },
}

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    match run(arguments.part) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(part: Part) -> Result<ExitCode, String> {
    let screen = Screen::here()?;
    match &part {
        Part::Confirm => confirm::become_the_real_one(&screen)?,
        Part::Guard => guard::become_the_real_one(&screen)?,
        Part::Home { fixture } => {
            let line = home::fill(&screen, fixture)?;
            install(&screen)?;
            println!("{line}");
            return Ok(ExitCode::SUCCESS);
        }
        Part::Computer => {
            install(&screen)?;
            return Ok(ExitCode::SUCCESS);
        }
        Part::Nix { arguments } => {
            return Ok(match nix::run(&screen, arguments)? {
                true => ExitCode::SUCCESS,
                false => ExitCode::FAILURE,
            });
        }
        Part::App { name } => return app::run(name),
        _ => {}
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("doma-fake can't start: {e}."))?;
    let work = async {
        let (on_system, on_session) = ("DBUS_SYSTEM_BUS_ADDRESS", "DBUS_SESSION_BUS_ADDRESS");
        match part {
            Part::Activation { fail } => {
                let activation = activation::Activation::new(screen, fail)?;
                serve(doma_bus::ACTIVATION, on_system, activation).await?;
            }
            Part::Folders => {
                serve(doma_bus::FOLDERS, on_system, folders::Folders::new(screen)?).await?;
            }
            Part::Confirm => {
                serve(doma_bus::CONFIRM, on_session, confirm::Prompt::new(screen)).await?;
            }
            Part::Systemd => systemd::serve().await?,
            Part::Keys => keys::serve(screen.now()).await?,
            Part::KeysReal => real_keys::serve(&screen).await?,
            Part::KeysWish { words } => keys::wish(&words.join(" "))?,
            Part::GuardWish { words } => {
                if !guard::wish(&screen, &words).await? {
                    return Ok(ExitCode::FAILURE);
                }
            }
            Part::Starts { boot: true } => starts::boot(&screen)?,
            Part::Starts { boot: false } => starts::serve(&screen).await?,
            Part::Cups { world } => cups::serve(cups::world(&world)?).await?,
            Part::CupsWish { words } => cups::wish(&words.join(" ")).await?,
            Part::Login { greeter } => return login::run(&screen, &greeter).await,
            // Done above, without a bus.
            Part::Home { .. }
            | Part::App { .. }
            | Part::Computer
            | Part::Guard
            | Part::Nix { .. } => {}
        }
        Ok(ExitCode::SUCCESS)
    };
    tokio::task::LocalSet::new().block_on(&runtime, work)
}

fn install(screen: &Screen) -> Result<(), String> {
    store::Store::of(screen)
        .and_then(|store| store.installed())
        .map(drop)
        .map_err(|e| format!("The first system can't be made: {e}."))
}

/// Serves until the screen's bus goes away or somebody stops this program.
async fn serve(name: Name, variable: &str, interface: impl Interface) -> Result<(), String> {
    let address = screen::bus(variable)?;
    let odd = |e: zbus::Error| format!("{} can't be served: {e}.", name.bus);
    let mut terminate = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let connection = zbus::connection::Builder::address(address.as_str())
        .serve_at(name.path, interface)
        .name(name.bus)
        .build()
        .await
        .map_err(odd)?;
    tokio::select! {
        () = connection.closed() => {}
        _ = terminate.recv() => connection.graceful_shutdown().await,
    }
    Ok(())
}
