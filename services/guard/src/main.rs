//! `doma-guard-service`: serves `os.doma.Guard1` on the system bus, and the socket for `sudo`. systemd starts it with the computer.

use clap::{Parser, Subcommand};
use doma_bus::GUARD;
use doma_guard_service::files::{self, Files};
use doma_guard_service::guard::{PATIENCE, Setup};
use doma_guard_service::window::{Desktop, Window};
use doma_guard_service::{Guard, bus, door, people, polkit, proof, typed, visit};
use doma_starts::kept::Store;
use doma_starts::look::System;
use doma_starts::shells::Shells;
use doma_starts::system::Computer;
use doma_who::Reader;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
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
    /// The folder for what holds until the computer starts again
    #[arg(long, default_value = "/run/doma-guard")]
    running: PathBuf,
    /// On a virtual screen, this also keeps the list of protected files, with this folder as the store of Nix. Nobody is stopped there, but
    /// a program can ask what the kernel would say
    #[arg(long, requires = "for_myself")]
    files: Option<PathBuf>,
    /// Answers polkit, too, at this socket
    #[arg(long)]
    polkit: Option<PathBuf>,
    /// The list of what may start by itself, which has the files of the owner's shells
    #[arg(long, default_value = "/persistent/doma/starts")]
    starts: PathBuf,
    /// Whose files those are, for tests: whoever this folder belongs to
    #[arg(long, requires = "for_myself")]
    home: Option<PathBuf>,
    /// The folders with the programs of the system, for tests
    #[arg(long, requires = "for_myself")]
    programs: Vec<PathBuf>,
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

/// Where a program on a virtual screen asks what the kernel would say.
const PRETENDED: &str = "/os/doma/PretendedKernel";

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
    // Before anything else is opened or started.
    let before = files::systemd::Before::take();
    doma_log::start("info");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let done = match runtime {
        Ok(runtime) => {
            let done = runtime.block_on(serve(line, before));
            // Somebody can still wait for a drive that never answers.
            runtime.shutdown_background();
            done
        }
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

/// Looks after what the owner's shells read. If that isn't possible, what looks typed counts as typed.
fn shells(line: &Line, owner: &people::Person) -> Option<Arc<Shells>> {
    let system = || match line.for_myself {
        true => System {
            programs: line.programs.clone(),
            ..System::default()
        },
        // Without it, only whatever has changed since now is seen.
        false => Computer::read(Path::new("/etc")).map_or_else(
            |error| {
                tracing::error!("Nobody knows which programs the system has: {error}");
                System::default()
            },
            |computer| computer.hand.system,
        ),
    };
    let (home, rights) = match (&line.home, line.for_myself) {
        (Some(home), _) => {
            let about = std::fs::metadata(home).ok()?;
            (home.clone(), Some((about.uid(), about.gid())))
        }
        (None, true) => return None,
        (None, false) => (owner.home.clone(), Some((owner.user, owner.group))),
    };
    let rights = rights.filter(|_| rustix::process::geteuid().is_root());
    let shells = Shells::new(home, rights, system(), Store::new(line.starts.clone()));
    let shells = shells.map_err(|error| tracing::error!("Nobody looks after ~/.bashrc: {error}"));
    shells.ok().map(Arc::new)
}

async fn serve(line: Line, before: files::systemd::Before) -> Result<(), String> {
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
    let shells = shells(&line, &owner);
    if let Some(shells) = shells.clone() {
        tokio::spawn(async move {
            let error = typed::follow(shells).await;
            tracing::error!("Nobody notices any more what goes: {error:?}");
        });
    }
    let state = line.state.clone();
    let guard = Arc::new(Guard::new(Setup {
        reader: Reader::default(),
        folder: line.state,
        home: owner.home.clone(),
        window: Window {
            program: line.window.unwrap_or(program),
            desktop,
        },
        patience: Duration::from_secs(line.patience),
        shells,
    }));

    // `sudo` works without the bus.
    let listener = door::open(&line.socket)
        .map_err(|error| format!("{} can't be opened: {error}", line.socket.display()))?;
    let (gone, door) = tokio::sync::oneshot::channel();
    let (own, who) = (guard.clone(), askers.clone());
    let begun = std::thread::Builder::new()
        .name("door".into())
        .spawn(move || gone.send(door::serve(listener, own, who)));
    begun.map_err(|error| format!("Nobody can ask at the door: {error}"))?;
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
    let place = line
        .files
        .clone()
        .or((!line.for_myself).then(|| "/nix/store".into()));
    let mut builder = builder.serve_at(GUARD.path, interface);
    let mut protected = None;
    if let Some(place) = place {
        let proven = state.join("proven.json");
        let nix = files::nix::Real {
            owner: owner.name.clone(),
        };
        let files = Arc::new(Files::new(files::Setup {
            guard: guard.clone(),
            owner: owner.name.clone(),
            home: files::places::Home::new(&owner.home, owner.user),
            store: files::store::Store::new(place, proven, Box::new(nix)),
            kept: state.join("files.json"),
            running: line.running.join("files.json"),
        }));
        guard.can_prove(files.store.clone());
        // The sign-in waits for the name on the bus, and so for this.
        if line.for_myself {
            let kernel = files::kernel::Pretended::default();
            let end = tokio::time::Instant::now() + Duration::from_secs(4);
            files::run::begin(&files, Ok(Box::new(kernel.clone())), before, end).await;
            let files = files.clone();
            builder = builder.serve_at(PRETENDED, files::tries::Tries { files, kernel });
        } else {
            files::run::start(&files, before).await;
        }
        let interface = files::bus::Interface {
            files: files.clone(),
            owner: owner.clone(),
            believes_all: line.for_myself,
        };
        builder = builder.serve_at(GUARD.path, interface);
        protected = Some(files);
    }
    let bus = builder.name(GUARD.bus).build().await.map_err(odd)?;
    let _ = guard.bus.set(bus.clone());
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
    if let Some(files) = protected {
        let bus = bus.clone();
        tokio::spawn(async move {
            if let Err(error) = files::bus::tell(bus, files).await {
                tracing::error!(
                    "The windows don't hear what is new about protected files: {error}"
                );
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
