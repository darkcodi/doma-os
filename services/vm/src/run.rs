//! One machine from its start to its end.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufReader};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use doma_room_net::inside::{ADDRESS4, ADDRESS6, GATEWAY4, GATEWAY6, PREFIX4, PREFIX6};
use doma_vm::{Guest, Inside, Machine, Network, Parcel, closure_of};

use crate::cable::{self, Cable};
use crate::console;
use crate::desk::Door;
use crate::own::{self, Own};

/// Why nothing runs. Each is a whole sentence for the owner.
pub type Sentence = String;

#[derive(Debug, Default)]
pub struct Wish {
    /// What the desktop knows the machine by, without the `vm.` in front.
    pub name: String,
    /// The app's folder, which is `/app` inside.
    pub app: Option<PathBuf>,
    /// The app is a package with `usr` and `opt`, and not a folder with everything of its own.
    pub is_package: bool,
    /// The usual Linux around apps from elsewhere, see `nix/rooms/fhs.nix`.
    pub tree: PathBuf,
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// With one, the machine has the internet.
    pub cable: Option<Cable>,
    /// Nobody shows its windows. For tests.
    pub no_desktop: bool,
    /// Prints what the app says.
    pub loud: bool,
    /// Prints what the kernel says, too.
    pub kernel_talks: bool,
    pub params: String,
}

/// Nobody has done much in an app until then.
const QUICKLY: Duration = Duration::from_secs(5);

/// The app has started long before this, also on a computer that is very busy.
const LATEST: Duration = Duration::from_secs(20);

/// How an app has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Fine,
    /// With an error, before anybody could have done anything in it.
    Quickly,
}

/// Says why this computer can't run any machine right now, if it can't.
pub fn can_run() -> Result<(), Sentence> {
    let can_run = fs::File::options().read(true).write(true).open("/dev/kvm");
    can_run.map_err(|e| {
        tracing::warn!("/dev/kvm: {e}");
        "This computer can't run a VM. Virtualization may be turned off in its firmware."
    })?;
    memory().map(drop)
}

/// Runs an app in a machine, and comes back when the machine is off.
pub fn run(wish: Wish) -> Result<Ended, Sentence> {
    can_run()?;
    let memory = memory()?;
    let name = wish.name.clone();
    start(wish, memory).map_err(|e| {
        tracing::error!("The machine for {name} didn't run: {e}");
        "The VM ended because of an error.".into()
    })
}

fn start(mut wish: Wish, memory: u64) -> io::Result<Ended> {
    let guest = guest()?;
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or("/tmp".into()));
    let folder = Own::new_in(&runtime.join("doma/vm"))?;
    let door = folder.path().join("wayland");
    let door = match wish.no_desktop {
        true => Door::closed(&door)?,
        false => Door::open(&door, &format!("vm.{}", wish.name))?,
    };
    let parcel = folder.path().join("parcel");
    fs::write(&parcel, pack(&guest, &wish, memory)?)?;

    // The tree, and what a command from the store itself needs. The latter is only for tests.
    let mut roots = Vec::from_iter(in_store(&wish.tree));
    roots.extend(
        wish.command
            .iter()
            .filter_map(|word| in_store(Path::new(word))),
    );
    let usr = |folder: &Path| Some(folder.join("usr")).filter(|usr| usr.is_dir());
    let own = wish
        .app
        .as_deref()
        .filter(|_| wish.is_package)
        .and_then(usr);
    let usual = usr(&wish.tree);
    let store = closure_of(
        &roots,
        own::cache()
            .ok()
            .map(|cache| cache.join("closures"))
            .as_deref(),
    )?;
    let cable = wish.cable.take();
    let machine = Machine {
        guest: &guest,
        store: &store,
        app: wish.app.as_deref(),
        usr: usual.as_deref().zip(own.as_deref()),
        parcel: &parcel,
        wayland: &door.socket,
        memory,
        processors: std::thread::available_parallelism().map_or(1, |all| all.get().min(4)),
        network: cable.as_ref().map(|cable| cable.device.as_raw_fd()),
        kernel_talks: wish.kernel_talks,
        params: &wish.params,
    };
    let mut command = machine.command()?;
    let mut frames = None;
    if let Some(Cable {
        device,
        frames: ours,
        place,
    }) = cable
    {
        frames = Some(ours);
        // SAFETY: only calls that are allowed between fork and exec, about descriptors that this closure owns.
        unsafe {
            command.pre_exec(move || {
                place.enter()?;
                cable::keep(device.as_raw_fd())
            })
        };
    }
    tracing::debug!("crosvm starts");
    let mut running = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    // From here on, only crosvm has the device, so the cable ends with it.
    drop(command);
    let _internet = frames.map(cable::connect).transpose()?;

    let (tell, heard) = mpsc::channel();
    let machine = running.id();
    std::thread::spawn(move || {
        if heard.recv_timeout(LATEST) == Err(RecvTimeoutError::Timeout) {
            tracing::error!("The machine has done nothing for {LATEST:?}, so it is ended");
            // Nobody has waited for its end before this channel is closed, so the number is still its own.
            // SAFETY: only sends a signal.
            unsafe { libc::kill(machine as libc::pid_t, libc::SIGKILL) };
        }
    });
    let mut started = None;
    let mut ended = None;
    let everything = wish.loud || wish.kernel_talks;
    let out = running.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    console::listen(BufReader::new(out), everything, |line| {
        let Some(said) = line.strip_prefix(doma_vm::SAYS) else {
            if everything {
                eprintln!("{line}");
            }
            return;
        };
        tracing::info!("In the machine: {said}");
        if said.starts_with(doma_vm::STARTS) {
            started = Some(Instant::now());
            let _ = tell.send(());
        }
        if let Some(code) = said.strip_prefix(doma_vm::ENDED) {
            ended = started.map(|started| (code.trim() == "0", started.elapsed()));
        }
    })?;
    drop(tell);
    let status = running.wait()?;
    match (started, ended) {
        // Some apps end at once and leave a program behind that goes on.
        (Some(started), Some((false, after)))
            if after < QUICKLY && started.elapsed() < QUICKLY + doma_vm::PATIENCE * 2 =>
        {
            Ok(Ended::Quickly)
        }
        (_, Some(_)) => Ok(Ended::Fine),
        (Some(_), None) => Err(io::Error::other(format!(
            "crosvm ended with {status} while the app ran"
        ))),
        (None, None) => Err(io::Error::other(format!(
            "crosvm ended with {status} before the app"
        ))),
    }
}

/// The path in the Nix store that something is in, `/nix/store/<hash>-<name>`.
fn in_store(path: &Path) -> Option<PathBuf> {
    let mut parts = path.strip_prefix("/nix/store").ok()?.components();
    Some(Path::new("/nix/store").join(parts.next()?))
}

/// What the machine is made of.
fn guest() -> io::Result<Guest> {
    let named = std::env::var_os("DOMA_VM_GUEST").map(PathBuf::from);
    let package = named.unwrap_or_else(|| "/run/current-system/doma/vm".into());
    Guest::read(&package)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", package.display())))
}

/// What the kernel starts with: the first program with its libraries, the parts of the kernel, and what to do.
fn pack(guest: &Guest, wish: &Wish, memory: u64) -> io::Result<Vec<u8>> {
    let mut parcel = Parcel::default();
    parcel.add_null();
    let init = doma_beside::program()?
        .with_file_name("doma-vm-init")
        .canonicalize()?;
    for file in doma_vm::with_libraries(&init)? {
        let to = if file == init {
            Path::new("init")
        } else {
            &file
        };
        parcel.add_file(&to.to_string_lossy(), &file)?;
    }
    let mut modules = Vec::new();
    let network = guest
        .network_modules
        .iter()
        .filter(|_| wish.cable.is_some());
    for module in guest.modules.iter().chain(network) {
        let name = module.file_name().unwrap_or_default().to_string_lossy();
        // Both lists begin with the same ones, with a number in front that is the place in the list.
        let to = format!(
            "/modules/{}",
            name.split_once('-').map_or(&*name, |(_, name)| name)
        );
        if !modules.contains(&to) {
            parcel.add_file(&to, module)?;
            modules.push(to);
        }
    }
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let mut env = guest.env.clone();
    env.extend(wish.env.clone());
    let inside = Inside {
        modules,
        command: wish.command.clone(),
        env,
        proxy: text(&guest.proxy),
        xwayland: Some(text(&guest.xwayland)),
        tree: text(&wish.tree),
        is_package: wish.is_package,
        links: guest.links.clone(),
        files: memory / 2,
        network: wish.cable.as_ref().map(|_| Network {
            addresses: vec![
                (ADDRESS4.into(), PREFIX4, GATEWAY4.into()),
                (ADDRESS6.into(), PREFIX6, GATEWAY6.into()),
            ],
            mtu: cable::MTU,
        }),
        loud: wish.loud,
    };
    parcel.add(doma_vm::FILE, &serde_json::to_vec(&inside)?);
    Ok(parcel.finish())
}

fn memory() -> Result<u64, Sentence> {
    let why = "There isn't enough free memory for a VM. Close some apps and try again.";
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let read = |name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        Some(line.trim().trim_end_matches(" kB").parse::<u64>().ok()? / 1024)
    };
    let memory = || doma_vm::memory(read("MemTotal:")?, read("MemAvailable:")?);
    memory().ok_or_else(|| why.into())
}
