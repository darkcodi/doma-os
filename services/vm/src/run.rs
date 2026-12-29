//! One machine from its start to its end.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use doma_vm::{Guest, Inside, Machine, Parcel};

use crate::desk::Door;

/// Why nothing runs. Each is a whole sentence for the owner.
pub type Sentence = String;

#[derive(Debug, Default)]
pub struct Wish {
    /// What the desktop knows the machine by, without the `vm.` in front.
    pub name: String,
    /// The app's folder, which is `/app` inside.
    pub app: Option<PathBuf>,
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub internet: bool,
    /// Prints what the app says.
    pub loud: bool,
}

/// Runs an app in a machine, and comes back when the machine is off.
pub fn run(wish: &Wish) -> Result<(), Sentence> {
    let can_run = fs::File::options().read(true).write(true).open("/dev/kvm");
    can_run.map_err(|e| {
        tracing::warn!("/dev/kvm: {e}");
        "This computer can't run a VM. Virtualization may be turned off in its firmware."
    })?;
    let memory = memory().ok_or("There isn't enough free memory for a VM. Close some apps and try again.")?;
    start(wish, memory).map_err(|e| {
        tracing::error!("The machine for {} didn't run: {e}", wish.name);
        "The VM didn't start.".into()
    })
}

fn start(wish: &Wish, memory: u64) -> io::Result<()> {
    let guest = guest()?;
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or("/tmp".into()));
    let folder = tempfile::Builder::new().prefix("doma-vm-").tempdir_in(runtime)?;
    let door = Door::open(&folder.path().join("wayland"), &format!("vm.{}", wish.name))?;
    let parcel = folder.path().join("parcel");
    fs::write(&parcel, pack(&guest, wish, memory)?)?;

    let machine = Machine {
        guest: &guest,
        app: wish.app.as_deref(),
        parcel: &parcel,
        wayland: &door.socket,
        memory,
        processors: std::thread::available_parallelism().map_or(1, |all| all.get().min(4)),
        network: None,
    };
    let mut running = machine
        .command()?
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let console = running.stdout.take().into_iter().flat_map(|out| BufReader::new(out).split(b'\n'));
    for line in console.map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_end();
        match line.strip_prefix("doma-vm-init: ") {
            Some(said) => tracing::info!("In the machine: {said}"),
            None if wish.loud => eprintln!("{line}"),
            None => {}
        }
    }
    let status = running.wait()?;
    match status.success() {
        true => Ok(()),
        false => Err(io::Error::other(format!("crosvm ended with {status}"))),
    }
}

/// What the machine is made of.
fn guest() -> io::Result<Guest> {
    let named = std::env::var_os("DOMA_VM_GUEST").map(PathBuf::from);
    let package = named.unwrap_or_else(|| "/etc/doma/vm".into());
    Guest::read(&package).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", package.display())))
}

fn pack(guest: &Guest, wish: &Wish, memory: u64) -> io::Result<Vec<u8>> {
    let mut parcel = Parcel::default();
    let init = doma_beside::program()?.with_file_name("doma-vm-init").canonicalize()?;
    for file in doma_vm::with_libraries(&init)? {
        let to = if file == init { Path::new("init") } else { &file };
        parcel.add_file(&to.to_string_lossy(), &file)?;
    }
    let mut modules = Vec::new();
    let network = guest.network_modules.iter().filter(|_| wish.internet);
    for module in guest.modules.iter().chain(network) {
        let name = module.file_name().unwrap_or_default().to_string_lossy();
        // Both lists begin with the same ones, with a number in front that is the place in the list.
        let to = format!("/modules/{}", name.split_once('-').map_or(&*name, |(_, name)| name));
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
        folder: None,
        env,
        proxy: text(&guest.proxy),
        xwayland: Some(text(&guest.xwayland)),
        tree: text(&guest.tree),
        links: guest.links.clone(),
        files: memory / 2,
        network: None,
        loud: wish.loud,
    };
    parcel.add(doma_vm::FILE, &serde_json::to_vec(&inside)?);
    Ok(parcel.finish())
}

fn memory() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let read = |name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        Some(line.trim().trim_end_matches(" kB").parse::<u64>().ok()? / 1024)
    };
    doma_vm::memory(read("MemTotal:")?, read("MemAvailable:")?)
}
