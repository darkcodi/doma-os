//! Runs one test: makes its machines and networks, and shows what went wrong.

use crate::boots::{json, text};
use crate::lines::Lines;
use crate::machine::Machine;
use crate::network::Network;
use serde::Deserialize;
use std::backtrace::Backtrace;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use std::{env, fs, panic};

/// How many lines of each console a failed test shows. Nix repeats the last 25 lines of everything.
const LAST_LINES: usize = 40;

/// What `nix/tests/lib/run.nix` writes down.
#[derive(Deserialize)]
struct Plan {
    /// The program that starts each machine.
    machines: BTreeMap<String, PathBuf>,
    /// The numbers of the networks between them.
    networks: Vec<u32>,
    /// What the test has to know from Nix.
    facts: BTreeMap<String, String>,
    /// After this many seconds, the test has failed.
    seconds: u64,
}

struct Test {
    machines: BTreeMap<String, Machine>,
    networks: Vec<Network>,
    facts: BTreeMap<String, String>,
    /// The one that everything happens on.
    here: Option<Machine>,
    kernel_parameters: String,
    qemu_options: String,
}

thread_local! {
    static TEST: RefCell<Option<Test>> = const { RefCell::new(None) };
}
static BEGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
/// Also for the thread that ends a test which takes too long.
static CONSOLES: Mutex<BTreeMap<String, Arc<Lines>>> = Mutex::new(BTreeMap::new());
static PART: Mutex<String> = Mutex::new(String::new());

fn with<T>(what: impl FnOnce(&mut Test) -> T) -> T {
    TEST.with_borrow_mut(|test| what(test.as_mut().expect("no test runs in this thread")))
}

// --- For tests

/// The machine that everything happens on: the one named `machine`, the only one, or the one that the test is [`at`].
pub fn machine() -> Machine {
    with(|test| test.here.clone()).expect("there are several machines, so say at(…) first")
}

pub fn machine_named(name: &str) -> Machine {
    with(|test| test.machines.get(name).cloned())
        .unwrap_or_else(|| panic!("no machine is named {name}"))
}

/// From here on, everything happens on this one.
pub fn at(machine: &Machine) {
    log(&format!("at {}", machine.name()));
    with(|test| test.here = Some(machine.clone()));
}

/// Switches on all machines.
pub fn start_all() {
    for machine in with(|test| test.machines.values().cloned().collect::<Vec<_>>()) {
        machine.start();
    }
}

/// What `facts` in the `.nix` file of the test has under this name, such as where a system is in the store.
pub fn fact(name: &str) -> String {
    with(|test| test.facts.get(name).cloned())
        .unwrap_or_else(|| panic!("there is no fact named {name}"))
}

/// What the test shows from here on. It is named if something goes wrong.
pub fn subtest(what: impl Into<String>) {
    let what = what.into();
    log(&format!("== {what}"));
    *PART.lock().unwrap_or_else(PoisonError::into_inner) = what;
}

pub fn log(what: &str) {
    println!("[{:7.1}] {what}", BEGIN.elapsed().as_secs_f32());
}

/// Asks again and again until it is so.
pub fn wait_until(patience: Duration, problem: &str, mut what: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !what() {
        assert!(
            begin.elapsed() < patience,
            "{problem}, for {} seconds",
            patience.as_secs()
        );
        thread::sleep(Duration::from_millis(100));
    }
}

/// For all starts from now on. Only where QEMU starts the kernel itself, as with `nix/vm.nix`.
pub fn kernel_parameters(words: &str) {
    with(|test| test.kernel_parameters = words.into());
}

/// More for the command line of QEMU, for all starts from now on. `None` takes it away again.
pub fn qemu_options(words: Option<&str>) {
    with(|test| test.qemu_options = words.unwrap_or_default().into());
}

pub(crate) fn environment() -> Vec<(String, String)> {
    with(|test| {
        let mut all = vec![
            ("QEMU_KERNEL_PARAMS".into(), test.kernel_parameters.clone()),
            ("QEMU_OPTS".into(), test.qemu_options.clone()),
        ];
        for network in &test.networks {
            let socket = network.socket.display().to_string();
            all.push((format!("QEMU_VDE_SOCKET_{}", network.number), socket));
        }
        all
    })
}

pub(crate) fn remember_console(machine: &str, console: &Arc<Lines>) {
    let mut all = CONSOLES.lock().unwrap_or_else(PoisonError::into_inner);
    all.insert(machine.into(), console.clone());
}

/// Everything that a machine has written on its console so far, also after it is off.
pub fn console_of(machine: &Machine) -> Vec<String> {
    let all = CONSOLES.lock().unwrap_or_else(PoisonError::into_inner);
    all.get(machine.name())
        .map_or_else(Vec::new, |console| console.last(usize::MAX))
}

// --- For the program

/// The whole program: `doma-vm-tests NAME PLAN FOLDER` runs one of these tests. Its pictures go to the folder.
pub fn run(tests: &[(&str, fn())]) -> ExitCode {
    let words: Vec<String> = env::args().skip(1).collect();
    let [name, plan, pictures] = &words[..] else {
        eprintln!("Nix runs these tests, as in `nix build .#checks.x86_64-linux.vm-retry`:");
        for (name, _) in tests {
            eprintln!("  {name}");
        }
        return ExitCode::from(2);
    };
    // The names in Rust have an underscore.
    let Some((_, test)) = tests
        .iter()
        .find(|(known, _)| known.replace('_', "-") == *name)
    else {
        eprintln!("There is no test named {name} in crates/machines/src/tests.");
        return ExitCode::from(2);
    };
    LazyLock::force(&BEGIN);
    panic::set_hook(Box::new(|problem| {
        // Where it came from, in the test and in what tests share. The rest are the insides of Rust.
        let trace = Backtrace::force_capture().to_string();
        let ours = trace
            .lines()
            .filter_map(|line| Some(line.split_once("crates/machines/src/")?.1))
            .filter(|place| !place.starts_with("run.rs") && !place.starts_with("main.rs"));
        let places: Vec<&str> = ours.collect();
        let mut known = PROBLEM.lock().unwrap_or_else(PoisonError::into_inner);
        *known = format!("{problem}\nThe way there: {}", places.join(", "));
    }));
    let done = panic::catch_unwind(|| {
        prepare(Path::new(plan), Path::new(pictures));
        test();
        all_machines().iter().for_each(Machine::count_restarts);
    });
    // Taking the pictures can go wrong, too.
    let problem = PROBLEM
        .lock()
        .map(|problem| problem.clone())
        .unwrap_or_default();
    if done.is_err() {
        // They say most about what went wrong, but they must not hide it.
        _ = panic::catch_unwind(|| {
            for machine in all_machines() {
                if let Some(picture) = machine.is_on().then(|| machine.try_pixels()).flatten() {
                    machine.save(&picture, &format!("failed-{}", machine.name()));
                }
            }
        });
        _ = panic::catch_unwind(|| all_machines().iter().for_each(failed_builds));
        show_the_end(&problem, pictures);
    }
    for machine in all_machines() {
        machine.pull_the_plug();
    }
    // And with it the networks.
    TEST.take();
    match done {
        Ok(()) => {
            log(&format!("{name} passes"));
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}

/// Prints what Nix said about the versions that couldn't be built. The windows only say that it went wrong, and the profile
/// service, which every version is asked of, is the only one that knows more.
fn failed_builds(machine: &Machine) {
    let ask =
        "busctl --user --json=short call os.doma.Profile /os/doma/Profile os.doma.Profile1 Job s";
    let answers = machine.say_if_there(&format!(
        "runuser -u amber -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c 'for job in $(seq 40); do {ask} job-$job; done' 2> /dev/null || true"
    ));
    for answer in answers.unwrap_or_default().lines() {
        let job = json(text(&json(answer)["data"][0]));
        if job["code"] == "build-failed" {
            println!("\n--- {} couldn't build a version", machine.name());
            println!("{}", text(&job["error"]));
        }
    }
}

static PROBLEM: Mutex<String> = Mutex::new(String::new());

fn all_machines() -> Vec<Machine> {
    TEST.with_borrow(|test| {
        test.iter()
            .flat_map(|test| test.machines.values().cloned())
            .collect()
    })
}

fn prepare(plan: &Path, pictures: &Path) {
    let plan = fs::read(plan).unwrap_or_else(|error| panic!("{}: {error}", plan.display()));
    let plan: Plan =
        serde_json::from_slice(&plan).unwrap_or_else(|error| panic!("the plan: {error}"));
    fs::create_dir_all(pictures).expect("no folder for the pictures");
    let pictures = pictures.canonicalize().expect("no folder for the pictures");
    let shown = pictures.display().to_string();
    let limit = Duration::from_secs(plan.seconds);
    thread::spawn(move || {
        thread::sleep(limit);
        let problem = format!(
            "the test takes longer than {} minutes",
            limit.as_secs() / 60
        );
        show_the_end(&problem, &shown);
        // Nix ends everything that is left.
        std::process::exit(1);
    });

    let folder = env::temp_dir()
        .canonicalize()
        .expect("no folder for the machines");
    fs::create_dir_all(folder.join("shared")).expect("no folder for the machines");
    let machines: BTreeMap<String, Machine> = plan
        .machines
        .iter()
        .map(|(name, script)| {
            let machine = Machine::new(name, script, &folder, &pictures);
            (
                name.clone(),
                machine.unwrap_or_else(|error| panic!("{name}: {error}")),
            )
        })
        .collect();
    let only = (machines.len() == 1)
        .then(|| machines.values().next())
        .flatten();
    let here = machines.get("machine").or(only).cloned();
    let networks = plan
        .networks
        .iter()
        .map(|number| Network::start(*number, &folder))
        .collect();
    TEST.set(Some(Test {
        machines,
        networks,
        facts: plan.facts,
        here,
        kernel_parameters: String::new(),
        qemu_options: String::new(),
    }));
}

/// The last lines of the consoles, and what went wrong.
fn show_the_end(problem: &str, pictures: &str) {
    for (machine, console) in CONSOLES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
    {
        println!("\n--- The console of {machine}, at the end");
        for line in console.last(LAST_LINES) {
            println!("{machine} # {line}");
        }
    }
    let part = PART.lock().unwrap_or_else(PoisonError::into_inner);
    println!(
        "\n--- Failed{}{part}",
        if part.is_empty() { "" } else { " in: " }
    );
    println!("{problem}\n");
    println!("Pictures: {pictures}");
}
