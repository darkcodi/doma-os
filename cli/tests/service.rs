//! The same commands through the real profile service, on a bus of their own.

mod common;

use common::{Bus, Computer, STUDIO};
use futures_util::StreamExt;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::{Child, Stdio};

/// A computer with a session: a bus, and the profile service on it.
struct Session {
    // The service ends before its bus does.
    service: Child,
    computer: Computer,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.service.kill();
        let _ = self.service.wait();
    }
}

impl Session {
    fn with_profile() -> Session {
        let mut computer = Computer::with_profile();
        computer.bus = Some(Bus::started(computer.dir.path()));
        let program = Path::new(env!("CARGO_BIN_EXE_doma")).with_file_name("examples");
        let program = program.join("doma-profile-service");
        assert!(
            program.exists(),
            "{} is missing. Run cargo test for the whole package.",
            program.display()
        );
        let address = computer.bus.as_ref().unwrap().address.clone();
        let start = || {
            let nothing = computer.path("nothing");
            computer
                .clean(&program)
                .args([
                    Path::new("--system"),
                    &nothing,
                    Path::new("--about"),
                    &nothing,
                ])
                .stdin(Stdio::null())
                .spawn()
                .unwrap()
        };
        let service = until_named(&address, doma_bus::PROFILE.bus, start);
        Session { service, computer }
    }
}

/// Starts a program and waits until it has its name on the bus. Without that, the command would do the work itself.
fn until_named(address: &str, name: &str, start: impl FnOnce() -> Child) -> Child {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let bus = zbus::connection::Builder::address(address)
            .build()
            .await
            .unwrap();
        let names = zbus::fdo::DBusProxy::new(&bus).await.unwrap();
        let mut news = names.receive_name_owner_changed().await.unwrap();
        let child = start();
        let named = async {
            while let Some(news) = news.next().await {
                if news.args().unwrap().name.as_str() == name {
                    break;
                }
            }
        };
        let limit = std::time::Duration::from_secs(30);
        tokio::time::timeout(limit, named)
            .await
            .expect("the service never came");
        child
    })
}

#[test]
fn the_command_and_the_service_give_the_same_file() {
    let session = Session::with_profile();
    let alone = Computer::with_profile();
    for computer in [&session.computer, &alone] {
        computer.write("home/Pictures/harbor.jpg", "a picture");
        fs::create_dir(computer.path("home/Sample")).unwrap();
        for line in [
            "doma profile add software.apps blender",
            "doma profile add shortcut super+b --open blender",
            "doma profile set appearance.wallpaper \"{ file = \\\"$HOME/Pictures/harbor.jpg\\\", fit = \\\"fill\\\" }\"",
            "doma profile set services.printing true",
            "doma profile set system.time-zone Europe/Berlin",
            "doma profile add keep.folders ~/Sample",
            "doma profile unset services.printing",
            "doma exclude ~/Sample/nothing",
        ] {
            computer.shell(line).ok();
        }
    }
    assert_eq!(session.computer.profile(), alone.profile());
    assert_ne!(alone.profile(), STUDIO);
    for computer in [&session.computer, &alone] {
        assert_eq!(
            computer.read("home/.config/doma/assets/harbor.jpg"),
            "a picture"
        );
    }
    for line in [
        "doma profile show --json",
        "doma profile folder ~/Sample/x --json",
    ] {
        let [there, here] =
            [&session.computer, &alone].map(|computer| computer.shell(line).ok().json());
        assert_eq!(there, here, "{line}");
    }
}

#[test]
fn a_job_ends_before_the_command_does() {
    let session = Session::with_profile();
    let computer = &session.computer;
    computer.write("home/Sample/notes.txt", "Notes\n");
    let job = computer
        .shell("doma profile keep ~/Sample --json")
        .ok()
        .json();
    assert_eq!(
        (&job["kind"], &job["state"]),
        (&json!("keep"), &json!("done"))
    );
    assert_eq!(job["result"]["path"], "~/Sample");
    assert_eq!(
        computer.shell("doma profile folder ~/Sample").ok().out,
        "persistent\n"
    );
    let started = computer
        .shell("doma profile keep ~/Sample --no-wait")
        .ok()
        .out;
    assert!(started.starts_with("job-"), "{started}");
}

#[test]
fn what_the_service_refuses_has_its_code() {
    let session = Session::with_profile();
    let computer = &session.computer;
    for (line, exit, code) in [
        ("doma profile set system.kernl latest", 7, "unknown-key"),
        ("doma profile keep ~/Nowhere", 4, "not-found"),
        ("doma profile get system.kernl", 4, "not-found"),
    ] {
        let answer = computer.shell(&format!("{line} --json"));
        assert_eq!(
            (answer.exit, answer.error().as_str()),
            (exit, code),
            "{line}: {}",
            answer.out
        );
    }
    // In the middle of an edit by hand, nothing is written over it.
    let broken = STUDIO.replace("[software]", "[software");
    computer.write("home/.config/doma/doma.toml", &broken);
    let refused = computer.shell("doma profile add software.apps blender --json");
    assert_eq!(
        (refused.exit, refused.error().as_str()),
        (7, "invalid-profile"),
        "{}",
        refused.out
    );
    assert_eq!(computer.profile(), broken);
    assert_eq!(computer.shell("doma profile check").exit, 7);
}

#[test]
fn another_profile_is_none_of_the_services_business() {
    let session = Session::with_profile();
    let computer = &session.computer;
    computer.write("home/other/doma.toml", STUDIO);
    computer
        .shell("doma profile --profile other add software.apps blender")
        .ok();
    assert_eq!(computer.profile(), STUDIO);
    assert!(computer.read("home/other/doma.toml").contains("blender"));
    // The same folder by another way is still the service's.
    computer
        .shell("doma profile --profile .config/doma add software.apps blender")
        .ok();
    assert!(computer.profile().contains("blender"));
}
