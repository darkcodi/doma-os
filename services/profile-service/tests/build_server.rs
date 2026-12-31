//! Build server follows the profile: a start that fails or is cancelled, a first start that has to download its tools, and a
//! profile that arrives. Stand-ins answer for systemd and for Nix.

mod common;

use common::ends::Gate;
use common::{Computer, Network, PROFILE, error, in_time};
use doma_build_server::{BuildMode, Reason, StartCancelled, State, Wait};
use doma_profile::{Change, Computers};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use tokio::sync::mpsc;

const START: &str = "start doma-build-server.service";
const STOP: &str = "stop doma-build-server.service";
const FAILS: &str =
    "Job for doma-build-server.service failed because the control process exited with error code.";

/// A computer whose systemd is only made up, and which has the tools already.
async fn computer() -> Computer {
    let computer = fresh().await;
    computer.write(".local/state/doma/builds/tools/bin/doma-build-env", "");
    computer
}

/// One that has never had a build server.
async fn fresh() -> Computer {
    let mut computer = Computer::empty().await;
    fs::create_dir(computer.outside("systemd")).unwrap();
    // As with the stand-in for Nix, nobody here may have it open for writing.
    let ours = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/bin");
    let copied = Command::new("cp")
        .args([ours.join("systemctl"), ours.join("nix-tools")])
        .arg(computer.outside("bin"))
        .status();
    assert!(copied.unwrap().success());
    let unit = format!(
        "DOMA_TEST_NIX='{}' exec '{}' --ignored --exact gets_the_tools --nocapture",
        computer.outside("bin/nix-tools").display(),
        std::env::current_exe().unwrap().display(),
    );
    fs::write(computer.outside("systemd/unit"), unit).unwrap();
    computer.write(".config/doma/doma.toml", PROFILE);
    computer.start().await;
    // Until the service knows its own bus, just after it has its name, it gives out a target that doesn't count later.
    computer.setup().await;
    computer
}

/// What systemd was asked since the last time.
fn asked(computer: &Computer) -> Vec<String> {
    let calls = computer.outside("systemd/calls");
    let text = fs::read_to_string(&calls).unwrap_or_default();
    let _ = fs::remove_file(calls);
    text.lines().map(str::to_owned).collect()
}

/// What the Cargo launcher and the tray see. It never starts anything.
fn runtime(computer: &Computer) -> State {
    let builds = computer.home(".local/state/doma/builds");
    State::new(builds.clone(), builds.join("cache"))
}

fn is_off(computer: &Computer) {
    let state = runtime(computer);
    assert!(!state.settings().unwrap().enabled);
    assert_eq!(state.preferred_remote().unwrap(), None);
    assert!(!computer.home(".local/state/doma/builds/serving").exists());
}

/// Another program of Doma, as the window or `doma-build-server`: one of the ignored tests below in a process of its own.
fn program(computer: &Computer, test: &str) -> tokio::process::Command {
    let mut path = computer.outside("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap());
    let mut program = tokio::process::Command::new(std::env::current_exe().unwrap());
    program
        .args(["--ignored", "--exact", test, "--nocapture"])
        .env_clear()
        .env("PATH", path)
        .env("HOME", computer.home(""))
        .env("DBUS_SESSION_BUS_ADDRESS", computer.address())
        .env("DOMA_TEST_BUS", computer.address())
        .kill_on_drop(true);
    program
}

#[tokio::test]
async fn a_start_that_fails_is_never_saved_and_the_caller_hears_why() {
    let computer = computer().await;
    fs::write(computer.outside("systemd/fails"), FAILS).unwrap();
    let proxy = computer.proxy().await;
    let (target, _) = proxy.preferences("builds").await.unwrap();
    for wish in [
        json!({"enabled":true,"mode":"local"}),
        // The address goes back, too.
        json!({"enabled":true,"mode":"remote","incoming":true,"remote":"100.64.0.2:42173"}),
    ] {
        let wish = wish.to_string();
        let applied = in_time(proxy.apply_preferences("build-server", &target, "{}", &wish)).await;
        let (name, why) = error(applied);
        assert_eq!(name, "Failed", "{why}");
        assert!(why.contains(FAILS), "{why}");
        assert_eq!(asked(&computer), [START]);
        assert_eq!(computer.doma_toml(), PROFILE);
        assert_eq!(computer.setup().await.build_server, None);
        let wait = runtime(&computer).wait();
        assert_eq!(wait, Some(Wait::Failed(Reason::Server)));
        is_off(&computer);
    }
}

#[tokio::test]
async fn the_profile_waits_for_the_start_and_keeps_what_somebody_edits_meanwhile() {
    let computer = computer().await;
    let mut listener = computer.listen().await;
    let enable = || {
        let connection = computer.connection.clone();
        tokio::spawn(async move {
            let proxy = doma_bus::ProfileProxy::new(&connection).await.unwrap();
            let (target, _) = proxy.preferences("builds").await.unwrap();
            let wish = r#"{"enabled":true,"mode":"local"}"#;
            in_time(proxy.apply_preferences("build-server", &target, "{}", wish)).await
        })
    };
    let hold = || Gate::at(computer.outside("systemd/hold"));

    // Another setting, in the same file.
    let gate = hold();
    let enabling = enable();
    in_time(gate.reached()).await;
    assert_eq!(computer.doma_toml(), PROFILE);
    let edited = PROFILE.replace("Animation studio", "Another studio");
    computer.write(".config/doma/doma.toml", &edited);
    gate.lets_go();
    enabling.await.unwrap().unwrap();
    let text = computer.doma_toml();
    assert!(text.contains("Another studio"), "{text}");
    assert!(computer.setup().await.build_server.unwrap().enabled);
    assert!(runtime(&computer).settings().unwrap().enabled);
    assert_eq!(asked(&computer), [START]);
    listener.changed().await;

    // The same setting. Theirs counts, so the server goes away again.
    computer.write(".config/doma/doma.toml", PROFILE);
    listener.changed().await;
    assert_eq!(asked(&computer), [STOP]);
    let gate = hold();
    let enabling = enable();
    in_time(gate.reached()).await;
    let theirs = format!("{PROFILE}\n[build-server]\nenabled = false\n");
    computer.write(".config/doma/doma.toml", &theirs);
    gate.lets_go();
    assert_eq!(error(enabling.await.unwrap()).0, "Changed");
    assert_eq!(computer.doma_toml(), theirs);
    assert_eq!(asked(&computer), [START, STOP]);
    is_off(&computer);
    listener.changed().await;

    // The same setting, and the start fails.
    fs::write(computer.outside("systemd/fails"), FAILS).unwrap();
    let gate = hold();
    let enabling = enable();
    in_time(gate.reached()).await;
    let theirs = format!("{PROFILE}\n[build-server.limits]\nparallel = 3\n");
    computer.write(".config/doma/doma.toml", &theirs);
    gate.lets_go();
    assert!(enabling.await.unwrap().is_err());
    listener.changed().await;
    assert_eq!(computer.doma_toml(), theirs);
    let limits = runtime(&computer).settings().unwrap().limits;
    assert_eq!(limits.parallel, 3);
}

#[tokio::test]
async fn a_cancelled_start_is_told_apart_from_a_failed_one() {
    let computer = computer().await;
    let gate = Gate::at(computer.outside("systemd/hold"));
    let enables = program(&computer, "enables_it_until_somebody_cancels").output();
    let cancels = async {
        gate.reached().await;
        program(&computer, "stops_the_wait").output().await
    };
    let (enables, cancels) = in_time(async { tokio::join!(enables, cancels) }).await;
    for ran in [enables.unwrap(), cancels.unwrap()] {
        assert!(
            ran.status.success(),
            "{}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    assert_eq!(asked(&computer), [START, STOP_TOOLS, STOP]);
    assert_eq!(computer.doma_toml(), PROFILE);
    assert_eq!(runtime(&computer).wait(), None);
    is_off(&computer);
}

#[test]
#[ignore = "the preceding test supplies a private home, session bus and systemd"]
fn enables_it_until_somebody_cancels() {
    assert!(std::env::var_os("DOMA_TEST_BUS").is_some());
    let state = State::discover().unwrap().editing().unwrap();
    let error = state.set_enabled(true).unwrap_err();
    assert!(error.is::<StartCancelled>(), "{error:#}");
}

#[tokio::test]
async fn a_profile_that_arrives_stays_and_its_failed_start_waits_for_a_reason() {
    let computer = computer().await;
    fs::write(computer.outside("systemd/fails"), FAILS).unwrap();
    let mut listener = computer.listen().await;
    let arrived = format!("{PROFILE}\n[build-server]\nenabled = true\nmode = \"local\"\n");
    computer.write(".config/doma/doma.toml", &arrived);
    listener.changed().await;
    assert_eq!(asked(&computer), [START]);
    assert_eq!(computer.doma_toml(), arrived);
    is_off(&computer);

    let set = |key: &str, value| Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    };
    for change in [
        set("mouse.left-handed", json!(true)),
        set("build-tools", json!({"defaults":{"linker":"wild"}})),
    ] {
        computer.apply(&[change]).await.unwrap();
        listener.changed().await;
        assert_eq!(asked(&computer), [""; 0]);
    }
    let tools = runtime(&computer).tool_settings().unwrap();
    assert_eq!(tools.defaults.linker, Some(doma_build_server::Linker::Wild));

    // Now it is about this setting again.
    let text = computer.doma_toml();
    let again = text.replace("mode = \"local\"\n", "mode = \"local\"\nincoming = true\n");
    computer.write(".config/doma/doma.toml", &again);
    listener.changed().await;
    assert_eq!(asked(&computer), [START]);
    assert_eq!(computer.doma_toml(), again);

    // The next sign-in tries once, and doesn't wait for it.
    let mut computer = computer;
    computer.stop().await;
    computer.start().await;
    assert_eq!(asked(&computer), [format!("--no-block {START}")]);
    assert_eq!(computer.doma_toml(), again);
}

/// A balloon, as its title and its text.
type Balloon = (String, String);

/// Stands in for the program with the balloons.
struct Balloons(mpsc::UnboundedSender<Balloon>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Balloons {
    #[expect(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: String,
        _replaces: u32,
        _icon: String,
        title: String,
        text: String,
        _buttons: Vec<String>,
        hints: HashMap<String, zbus::OwnedVariant>,
        _time: i32,
    ) -> u32 {
        assert_eq!(*hints["x-doma-address"], "doma:builds/settings".into());
        self.0.send((title, text)).unwrap();
        1
    }
}

async fn balloons(computer: &Computer) -> (zbus::Connection, mpsc::UnboundedReceiver<Balloon>) {
    let (send, receive) = mpsc::unbounded_channel();
    let bus = computer.other().await;
    let served = bus
        .object_server()
        .at("/org/freedesktop/Notifications", Balloons(send));
    assert!(served.await.unwrap().is_none());
    bus.request_name("org.freedesktop.Notifications")
        .await
        .unwrap();
    (bus, receive)
}

/// What systemd runs as `doma-build-tools.service`.
#[test]
#[ignore = "a test below supplies a private home and Nix"]
fn gets_the_tools() {
    let nix = std::env::var_os("DOMA_TEST_NIX").unwrap();
    let state = State::discover().unwrap();
    let from = Path::new("/nix/store/build-tools.nix");
    state.get_tools(Path::new(&nix), from).unwrap();
}

/// One of the programs here, to its end.
async fn runs(computer: &Computer, test: &str) {
    let ran = in_time(program(computer, test).output()).await.unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}

/// **Stop** in the window.
#[test]
#[ignore = "a test below supplies a private home, session bus and systemd"]
fn stops_the_wait() {
    assert!(std::env::var_os("DOMA_TEST_BUS").is_some());
    let state = State::discover().unwrap().editing().unwrap();
    state.stop_waiting().unwrap();
}

/// A pipe at which half of the download is here.
fn half(computer: &Computer) -> Gate {
    Gate::at(computer.outside("systemd/half"))
}

/// Until the windows see this.
async fn sees(state: &State, wait: Option<Wait>) {
    let state = state.clone();
    let look = move || {
        use rustix::fs::inotify::{CreateFlags, Reader, WatchFlags, add_watch, init};
        let news = init(CreateFlags::CLOEXEC).unwrap();
        let folder = state.settings_path();
        // The same as in the window. Whoever ends the wait closes its lock.
        let flags = WatchFlags::MOVED_TO | WatchFlags::CLOSE_WRITE;
        add_watch(&news, folder.parent().unwrap(), flags).unwrap();
        let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
        let mut news = Reader::new(&news, &mut buffer);
        while state.wait() != wait {
            news.next().unwrap();
        }
    };
    in_time(tokio::task::spawn_blocking(look)).await.unwrap();
}

/// The profile gets this text, and Build server follows.
async fn says(computer: &Computer, more: &str) -> String {
    let text = format!("{PROFILE}{more}");
    if computer.doma_toml() != text {
        let mut listener = computer.listen().await;
        computer.write(".config/doma/doma.toml", &text);
        listener.changed().await;
    }
    text
}

/// **Finish** in the wizard, with the local build server. It answers before anything is downloaded.
async fn chooses_local(computer: &Computer) {
    let proxy = computer.proxy().await;
    let (target, builds) = proxy.preferences("builds").await.unwrap();
    let builds: doma_bus::preferences::Builds = serde_json::from_str(&builds).unwrap();
    let mut wish = builds.server.clone();
    wish.enabled = true;
    wish.mode = doma_profile::BuildMode::Local;
    let [before, after] = [&builds.server, &wish].map(|v| serde_json::to_string(v).unwrap());
    let asked = proxy.apply_preferences("build-server", &target, &before, &after);
    in_time(asked).await.unwrap();
}

const TOOLS: &str = "start doma-build-tools.service";
const STOP_TOOLS: &str = "stop doma-build-tools.service";
const REMOTE: &str =
    "\n[build-server]\nenabled = true\nmode = \"remote\"\nremote = \"100.64.0.2:42173\"\n";
const LOCAL: &str = "\n[build-server]\nenabled = true\nmode = \"local\"\n";
const HALF: Option<Wait> = Some(Wait::Tools(Some(50)));

#[tokio::test]
async fn nothing_changes_before_the_tools_are_here_and_nobody_else_has_to_wait() {
    let computer = fresh().await;
    let (_bus, mut balloons) = balloons(&computer).await;
    let before = says(&computer, REMOTE).await;
    let state = runtime(&computer);
    let gate = half(&computer);
    chooses_local(&computer).await;
    in_time(gate.reached()).await;

    // Every window sees it, and Cargo goes on with the remote server.
    sees(&state, HALF).await;
    assert_eq!(state.settings().unwrap().mode_in_use(), BuildMode::Remote);
    assert_eq!(computer.doma_toml(), before);
    let other = Change::Set {
        key: "mouse.left-handed".into(),
        value: json!(true),
        computers: Computers::All,
    };
    in_time(computer.apply(&[other])).await.unwrap();
    assert_eq!(state.wait(), HALF);

    gate.lets_go();
    let (title, text) = in_time(balloons.recv()).await.unwrap();
    assert_eq!(title, "The build server is ready");
    assert_eq!(text, "From now on, Cargo on this computer uses it.");
    assert_eq!(state.wait(), None);
    assert_eq!(asked(&computer), [TOOLS, START]);
    let setup = computer.setup().await;
    assert!(setup.mouse.left_handed);
    let server = setup.build_server.unwrap();
    assert!(server.enabled);
    assert_eq!(server.mode, doma_profile::BuildMode::Local);
    // The way back to the remote server needs no new address.
    assert_eq!(server.remote, Some("100.64.0.2:42173".parse().unwrap()));
    assert_eq!(state.settings().unwrap().mode_in_use(), BuildMode::Local);
}

#[tokio::test]
async fn stop_brings_back_what_was_chosen_before() {
    let computer = fresh().await;
    let state = runtime(&computer);
    for (before, mode) in [("", BuildMode::Normal), (REMOTE, BuildMode::Remote)] {
        let before = says(&computer, before).await;
        let gate = half(&computer);
        chooses_local(&computer).await;
        in_time(gate.reached()).await;
        runs(&computer, "stops_the_wait").await;
        assert_eq!(state.wait(), None);
        assert_eq!(asked(&computer), [TOOLS, STOP_TOOLS]);
        assert_eq!(computer.doma_toml(), before);
        assert_eq!(state.settings().unwrap().mode_in_use(), mode);
        fs::remove_file(computer.outside("systemd/half")).unwrap();
    }

    // Such a profile would begin with the same download at the next sign-in.
    let gate = half(&computer);
    says(&computer, LOCAL).await;
    in_time(gate.reached()).await;
    runs(&computer, "stops_the_wait").await;
    let server = computer.setup().await.build_server.unwrap();
    assert_eq!(server.mode, doma_profile::BuildMode::Remote);
    assert_eq!(state.settings().unwrap().mode_in_use(), BuildMode::Remote);
}

#[tokio::test]
async fn a_download_that_breaks_off_says_why_and_the_next_try_works() {
    let computer = fresh().await;
    let (_bus, mut balloons) = balloons(&computer).await;
    let state = runtime(&computer);
    let fails = async |reason| {
        chooses_local(&computer).await;
        sees(&state, Some(Wait::Failed(reason))).await;
        assert_eq!(computer.doma_toml(), PROFILE);
        is_off(&computer);
    };
    let breaks = computer.outside("systemd/breaks");
    let window = state.watch().unwrap();
    for (says, reason) in [
        (
            "unable to download 'https://cache.nixos.org/nar/0a.nar.xz': Could not resolve host",
            Reason::Offline,
        ),
        ("writing to file: No space left on device", Reason::DiskFull),
        ("syntax error", Reason::Tools),
    ] {
        fs::write(&breaks, says).unwrap();
        fails(reason).await;
    }
    drop(window);
    // Without an answer from its cache, Nix would compile a compiler. The pipe would hold it there.
    let gate = half(&computer);
    fs::rename(&breaks, computer.outside("systemd/alone")).unwrap();
    fails(Reason::Offline).await;
    drop(gate);
    // The window has said it before, and is closed now.
    let (title, text) = in_time(balloons.recv()).await.unwrap();
    assert_eq!(title, "The build server couldn’t start");
    assert!(text.starts_with("The download broke off. Check"), "{text}");

    // The tools arrive, but the server doesn't start with them. The last try leaves nothing of that.
    fs::remove_file(computer.outside("systemd/half")).unwrap();
    fs::remove_file(computer.outside("systemd/alone")).unwrap();
    let broken = computer.outside("systemd/fails");
    fs::write(&broken, FAILS).unwrap();
    fails(Reason::Server).await;
    fs::remove_file(broken).unwrap();
    asked(&computer);
    chooses_local(&computer).await;
    assert_eq!(state.wait(), None);
    assert_eq!(asked(&computer), [START]);
    assert!(computer.setup().await.build_server.unwrap().enabled);
}

/// The service and the download end in the middle, as in a crash or a power cut.
async fn power_fails(computer: &mut Computer) {
    computer.stop().await;
    let job = computer.outside("systemd/job");
    let group = fs::read_to_string(&job).unwrap().trim().parse().unwrap();
    let group = rustix::process::Pid::from_raw(group).unwrap();
    rustix::process::kill_process_group(group, rustix::process::Signal::KILL).unwrap();
    fs::remove_file(job).unwrap();
}

#[tokio::test]
async fn a_wait_ends_with_a_crash_and_begins_again_only_if_the_profile_says_so() {
    let mut computer = fresh().await;
    let state = runtime(&computer);
    let gate = half(&computer);
    chooses_local(&computer).await;
    in_time(gate.reached()).await;
    sees(&state, HALF).await;
    power_fails(&mut computer).await;
    assert_eq!(state.wait(), None);
    asked(&computer);
    computer.start().await;
    computer.setup().await;
    assert_eq!(asked(&computer), [""; 0]);
    is_off(&computer);

    // A profile from another computer.
    let arrived = says(&computer, LOCAL).await;
    in_time(gate.reached()).await;
    sees(&state, HALF).await;
    is_off(&computer);
    power_fails(&mut computer).await;
    assert_eq!(state.wait(), None);
    computer.start().await;
    in_time(gate.reached()).await;
    sees(&state, HALF).await;
    asked(&computer);
    gate.lets_go();
    sees(&state, None).await;
    assert_eq!(asked(&computer), [START]);
    assert_eq!(computer.doma_toml(), arrived);
    assert_eq!(state.settings().unwrap().mode_in_use(), BuildMode::Local);

    // Now a sign-in finds everything here, and systemd starts the server by itself.
    computer.stop().await;
    computer.start().await;
    computer.setup().await;
    assert_eq!(asked(&computer), [""; 0]);
}

#[tokio::test]
async fn a_profile_that_finds_no_network_tries_again_with_the_next_one() {
    let computer = fresh().await;
    let network = Network::on(&computer).await;
    let state = runtime(&computer);
    let failed = Some(Wait::Failed(Reason::Offline));
    let breaks = computer.outside("systemd/breaks");
    let offline = || fs::write(&breaks, "Could not resolve host").unwrap();
    offline();
    says(&computer, LOCAL).await;
    sees(&state, failed).await;
    fs::remove_file(&breaks).unwrap();
    network.connected().await;
    // It has gone away by itself, and the server runs.
    sees(&state, None).await;
    assert_eq!(asked(&computer), [TOOLS, TOOLS, START]);
    assert_eq!(state.settings().unwrap().mode_in_use(), BuildMode::Local);
}

#[tokio::test]
async fn whoever_turns_it_off_ends_the_wait_and_so_does_ctrl_c_in_a_terminal() {
    let computer = fresh().await;
    let state = runtime(&computer);
    let gate = half(&computer);
    says(&computer, LOCAL).await;
    in_time(gate.reached()).await;
    asked(&computer);
    says(&computer, "").await;
    sees(&state, None).await;
    assert_eq!(asked(&computer), [format!("--no-block {STOP_TOOLS}")]);
    is_off(&computer);

    // `doma-build-server enable`, first with Ctrl+C.
    let command = || {
        let mut command = program(&computer, "enables_it_in_a_terminal");
        command.stdout(std::process::Stdio::piped());
        command
    };
    let running = command().env("DOMA_TEST_STOPS", "1").spawn().unwrap();
    in_time(gate.reached()).await;
    let pid = rustix::process::Pid::from_raw(running.id().unwrap() as i32).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::INT).unwrap();
    let ran = in_time(running.wait_with_output()).await.unwrap();
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(asked(&computer), [TOOLS, STOP_TOOLS]);
    assert_eq!(computer.doma_toml(), PROFILE);
    is_off(&computer);

    let running = command().spawn().unwrap();
    in_time(gate.reached()).await;
    gate.lets_go();
    let ran = in_time(running.wait_with_output()).await.unwrap();
    assert!(ran.status.success(), "{ran:?}");
    let said = String::from_utf8_lossy(&ran.stdout).into_owned();
    assert!(said.contains("Downloading the compiler"), "{said}");
    assert_eq!(asked(&computer), [TOOLS, START]);
    assert!(computer.setup().await.build_server.unwrap().enabled);
}

#[test]
#[ignore = "the preceding test supplies a private home, session bus and systemd"]
fn enables_it_in_a_terminal() {
    assert!(std::env::var_os("DOMA_TEST_BUS").is_some());
    let stops = std::env::var_os("DOMA_TEST_STOPS").is_some();
    let state = State::discover().unwrap().editing().unwrap();
    match state.enable(false) {
        Ok(()) => assert!(!stops),
        Err(error) => assert!(stops && error.is::<StartCancelled>(), "{error:#}"),
    }
}
