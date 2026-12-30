//! `doma-guard-service`: serves `os.doma.Guard1` on the system bus, and the socket for `sudo`. systemd starts it with the computer.

use clap::Parser;
use doma_bus::GUARD;
use doma_guard_service::guard::{PATIENCE, Setup};
use doma_guard_service::window::{Desktop, Window};
use doma_guard_service::{Guard, bus, door, people};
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
}

fn main() -> ExitCode {
    let line = Line::parse();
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
    let (owner, home, desktop, askers) = if line.for_myself {
        let home = std::env::var_os("HOME").unwrap_or_default();
        (me, home.into(), Desktop::Own, vec![me])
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
        (owner.user, owner.home, desktop, askers)
    };
    let guard = Arc::new(Guard::new(Setup {
        reader: Reader::default(),
        folder: line.state,
        home,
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
    let odd = |error: zbus::Error| format!("The system bus can't be used: {error}");
    let builder = match &line.bus {
        Some(address) => zbus::connection::Builder::address(address.as_str()),
        None => zbus::connection::Builder::system(),
    };
    let interface = bus::Interface {
        guard: guard.clone(),
        askers,
        owner,
    };
    let bus = builder
        .serve_at(GUARD.path, interface)
        .name(GUARD.bus)
        .build()
        .await
        .map_err(odd)?;
    tokio::select! {
        _ = end.recv() => Ok(()),
        () = bus.closed() => Err("The system bus is gone.".into()),
        done = bus::tell(bus.clone(), guard) => done.map_err(odd),
        done = door => Err(format!("Nobody can ask at the door: {done:?}")),
    }
}
