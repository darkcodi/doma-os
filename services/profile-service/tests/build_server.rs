//! Build server follows the profile: a start that fails or is cancelled, and a profile that arrives. A stand-in answers for systemd.

mod common;

use common::ends::Gate;
use common::{Computer, PROFILE, error, in_time};
use doma_build_server::{StartCancelled, State};
use doma_profile::{Change, Computers};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::Command;

const START: &str = "start doma-build-server.service";
const STOP: &str = "stop doma-build-server.service";
const FAILS: &str =
    "Job for doma-build-server.service failed because the control process exited with error code.";

/// A computer whose systemd is only made up.
async fn computer() -> Computer {
    let mut computer = Computer::empty().await;
    fs::create_dir(computer.outside("systemd")).unwrap();
    // As with the stand-in for Nix, nobody here may have it open for writing.
    let ours = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/bin/systemctl");
    let copied = Command::new("cp")
        .arg(ours)
        .arg(computer.outside("bin"))
        .status();
    assert!(copied.unwrap().success());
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
        program(&computer, "cancels_the_start").output().await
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
    assert_eq!(asked(&computer), [START, STOP]);
    assert_eq!(computer.doma_toml(), PROFILE);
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

#[test]
#[ignore = "a test above supplies a private home, session bus and systemd"]
fn cancels_the_start() {
    assert!(std::env::var_os("DOMA_TEST_BUS").is_some());
    State::discover().unwrap().cancel_start().unwrap();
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
