//! `doma-guard-service`: serves `os.doma.Guard1` on the system bus, and the socket for `sudo`. systemd starts it with the computer.

use clap::{Parser, Subcommand};
use doma_bus::GUARD;
use doma_guard_service::guard::{PATIENCE, Setup};
use doma_guard_service::window::{Desktop, Window};
use doma_guard_service::{Guard, bus, door, people, polkit, proof, visit};
use doma_who::Reader;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

/// Decides what programs may do with the owner's consent. Started by systemd, as root.
#[derive(Parser)]
#[command(version)]
struct Line {
    /// The file that says who owns this computer
    #[arg(long, default_value = "/etc/doma/system.json")]
    owner: PathBuf,
    /// Where the log is
    #[arg(long, default_value = "/var/lib/doma/guard")]
    state: PathBuf,
    /// The socket for hooks that run as root
    #[arg(long, default_value = doma_guard::root::SOCKET)]
    socket: PathBuf,
    /// The socket where services of Doma prove which connections are their own
    #[arg(long, default_value = doma_guard::proof::SOCKET)]
    proofs: PathBuf,
    /// The bus to serve, if it isn't the system bus
    #[arg(long)]
    bus: Option<String>,
    /// How many seconds a question is open
    #[arg(long, default_value_t = PATIENCE.as_secs())]
    patience: u64,
    /// For virtual screens and tests, where nobody is root: whoever runs this may ask, and is the owner, too. The window runs as they do
    #[arg(long)]
    for_myself: bool,
    /// The program that shows the questions, for tests
    #[arg(long, requires = "for_myself")]
    window: Option<PathBuf>,
    /// Answers polkit, too, at this socket
    #[arg(long)]
    polkit: Option<PathBuf>,
    #[command(subcommand)]
    asks: Option<Asks>,
}

#[derive(Subcommand)]
enum Asks {
    /// For the rule of polkit: prints what it should do when this process wants this action
    May { action: String, pid: i32 },
    /// This program calls itself with it, see `visit.rs`
    #[command(hide = true)]
    Visit { group: PathBuf },
}

fn main() -> ExitCode {
    let line = Line::parse();
    match &line.asks {
        Some(Asks::May { action, pid }) => {
            let socket = line.polkit.as_deref();
            let answer = polkit::ask(socket.unwrap_or(polkit::SOCKET.as_ref()), action, *pid);
            println!("{}", answer.unwrap_or_default());
            return ExitCode::SUCCESS;
        }
        Some(Asks::Visit { group }) => {
            return match visit::visit(group) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("The session can't be visited: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        None => {}
    }
    doma_log::start("info");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let done = match runtime {
        Ok(runtime) => runtime.block_on(serve(line)),
        Err(error) => Err(error.to_string()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(line: Line) -> Result<(), String> {
    let mut end = signal(SignalKind::terminate()).map_err(|error| error.to_string())?;
    let me = rustix::process::geteuid().as_raw();
    if me != 0 && !line.for_myself {
        return Err("The guard has to run as root. The system starts it by itself.".into());
    }
    let everybody = people::all("/etc/passwd".as_ref()).map_err(|error| error.to_string())?;
    let user = |name: &str| everybody.iter().find(|person| person.name == name);
    let program = doma_beside::program()
        .map_err(|error| error.to_string())?
        .with_file_name("doma-question");
    let (owner, desktop, askers) = if line.for_myself {
        let owner = people::Person {
            name: String::new(),
            user: me,
            group: 0,
            home: std::env::var_os("HOME").unwrap_or_default().into(),
        };
        (owner, Desktop::Own, vec![me])
    } else {
        let owner = people::owner(&line.owner, &everybody)?;
        let window = user(doma_guard::WINDOW_USER)
            .ok_or_else(|| format!("There is no user {}.", doma_guard::WINDOW_USER))?;
        let desktop = Desktop::Session {
            socket: format!("/run/user/{}/doma/wayland-shell", owner.user).into(),
            user: window.user,
            group: window.group,
        };
        let keys = user(doma_guard::KEYS_USER).map(|keys| keys.user);
        let askers = std::iter::once(0).chain(keys).collect();
        (owner, desktop, askers)
    };
    let guard = Arc::new(Guard::new(Setup {
        reader: Reader::default(),
        folder: line.state,
        home: owner.home.clone(),
        window: Window {
            program: line.window.unwrap_or(program),
            desktop,
        },
        patience: Duration::from_secs(line.patience),
    }));

    // `sudo` works without the bus.
    let listener = door::open(&line.socket)
        .map_err(|error| format!("{} can't be opened: {error}", line.socket.display()))?;
    let door = tokio::spawn(door::serve(listener, guard.clone(), askers.clone()));
    let place = &line.proofs;
    let listener = proof::open(place)
        .map_err(|error| format!("{} can't be opened: {error}", place.display()))?;
    tokio::spawn(proof::serve(listener, guard.clone()));
    let odd = |error: zbus::Error| format!("The system bus can't be used: {error}");
    let builder = match &line.bus {
        Some(address) => zbus::connection::Builder::address(address.as_str()),
        None => zbus::connection::Builder::system(),
    };
    let interface = bus::Interface {
        guard: guard.clone(),
        askers,
        owner: owner.clone(),
        is_root: !line.for_myself,
    };
    let bus = builder
        .serve_at(GUARD.path, interface)
        .name(GUARD.bus)
        .build()
        .await
        .map_err(odd)?;
    if let Some(place) = &line.polkit {
        let listener = polkit::open(place)
            .map_err(|error| format!("{} can't be opened: {error}", place.display()))?;
        let askers = if line.for_myself {
            Some(me)
        } else {
            user(polkit::USER).map(|polkit| polkit.user)
        };
        let polkit = polkit::Polkit::new(guard.clone());
        tokio::spawn(polkit.clone().serve(listener, askers.into_iter().collect()));
        let bus = bus.clone();
        tokio::spawn(async move {
            if let Err(error) = polkit.stay(bus, owner.user, !line.for_myself).await {
                tracing::error!("polkit can't ask the owner any more: {error}");
            }
        });
    }
    tokio::select! {
        _ = end.recv() => Ok(()),
        () = bus.closed() => Err("The system bus is gone.".into()),
        done = bus::tell(bus.clone(), guard) => done.map_err(odd),
        done = door => Err(format!("Nobody can ask at the door: {done:?}")),
    }
}
