//! What the activation helper promises, asked over a real message bus.

mod common;

use common::{Computer, error, in_time, machine, prepare, prepare_open, proxy};
use doma_activation_helper::flake::{Apps, FLAKE_NIX, Flake, Passwords};
use doma_activation_helper::helper::{prepared_id, prepared_id_with};
use doma_activation_helper::nix::Nix;
use doma_activation_helper::places::{Places, Units};
use futures_util::StreamExt;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

#[tokio::test]
async fn an_approved_snapshot_becomes_the_running_system() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    computer.write("next/would", "would stop the following units: cups.service, old.service\nwould start the following units: cups.service\n");

    let prepared = computer.prepare(&snapshot).await.unwrap();
    assert_eq!(prepared.snapshot, snapshot.id);
    assert_eq!(prepared.id, prepared_id(&snapshot.id, &machine()).unwrap());
    assert!(!prepared.needs_restart);
    assert_eq!(prepared.restarts, ["cups.service"]);
    // Until the owner's click, nothing has changed.
    assert_eq!(computer.running(), "first");
    assert_eq!(computer.numbers().await, [2, 1]);
    // What Nix ran is the constant, and nothing of the profile.
    assert_eq!(computer.read("evaluated"), FLAKE_NIX);

    computer
        .proxy()
        .await
        .switch(&prepared.id, "now")
        .await
        .unwrap();
    assert_eq!(computer.running(), "next");
    let versions = computer.versions().await;
    assert_eq!(versions[0].number, 3);
    assert_eq!(versions[0].system, prepared.system);
    assert_eq!(versions[0].snapshot, Some(snapshot.id));
    assert!(versions[0].current && !versions[0].booted);
    assert!(!versions[1].current && versions[1].booted);
}

#[tokio::test]
async fn preparing_runs_nothing_of_the_new_system() {
    let computer = Computer::started().await;
    computer.prepare(&computer.snapshot()).await.unwrap();
    // The program of the running system looked at the files of the new one, and found no scripts to run.
    assert_eq!(
        computer.calls(),
        [
            "nix eval --json",
            "nix build --json",
            "dry-activate asked about next, scripts from /var/empty",
        ]
    );
}

/// The owner's programs make that, without root.
#[tokio::test]
async fn the_set_of_apps_is_none_of_the_helpers_business() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    computer.prepare(&snapshot).await.unwrap();
    assert!(computer.read("files").contains("./apps-apart\n"));
    let store = || {
        let entries = fs::read_dir(computer.path("store")).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names
            .filter(|name| name.ends_with("-doma-apps.drv"))
            .count()
    };
    assert_eq!(store(), 0);

    // Whoever tries an update asks for both at once.
    let nix = Nix::new(Places {
        nix: computer.path("bin"),
        store: computer.path("store"),
        units: Units::None,
        ..Places::default()
    });
    let into = computer.path("flake");
    let flake = Flake::write(&snapshot.folder, Some(&machine()), Apps::Apart, &into).unwrap();
    let system = nix.evaluate(&flake).await.unwrap();
    assert_eq!(system.set(), None);
    assert_eq!(store(), 0);
    let both = nix.evaluate_with_apps(&flake).await.unwrap();
    let set = nix.build_set(both.set().unwrap(), None, |_| {}).await;
    assert!(set.unwrap().join("doma/apps.json").exists());
    // A Doma build from before has them in the system.
    computer.write("apps-in-system", "");
    assert_eq!(nix.evaluate_with_apps(&flake).await.unwrap(), system);
}

#[tokio::test]
async fn asking_twice_works_out_nothing_twice() {
    let mut computer = Computer::started().await;
    let snapshot = computer.snapshot();
    let first = computer.prepare(&snapshot).await.unwrap();
    // Also when another helper is asked, because the first one has ended meanwhile.
    drop(computer.proxy().await);
    computer.restart().await;
    let second = computer.prepare(&snapshot).await.unwrap();
    assert_eq!(first, second);
    let evaluations = computer
        .calls()
        .iter()
        .filter(|call| call.starts_with("nix eval"))
        .count();
    assert_eq!(evaluations, 1);
}

#[tokio::test]
async fn two_at_once_share_the_work() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    let other = computer.other_caller().await;
    let (one, two) = tokio::join!(computer.prepare(&snapshot), prepare(&other, &snapshot));
    assert_eq!(one.unwrap(), two.unwrap());
    let evaluations = computer
        .calls()
        .iter()
        .filter(|call| call.starts_with("nix eval"))
        .count();
    assert_eq!(evaluations, 1);
}

#[tokio::test]
async fn a_changed_snapshot_is_refused_before_nix_sees_it() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    let setup = snapshot.folder.join("setup.json");
    let text = fs::read_to_string(&setup)
        .unwrap()
        .replace("firefox", "firefux");
    for place in [&snapshot.folder, &setup] {
        fs::set_permissions(place, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(&setup, text).unwrap();
    let (name, _) = error(computer.prepare(&snapshot).await);
    assert_eq!(name, "Refused");
    // Something that is no snapshot at all, and one with a link to a file that only root can read.
    let folder = File::open(computer.path("profile")).unwrap();
    assert_eq!(
        error(prepare_open(&computer.connection, &folder).await).0,
        "Refused"
    );
    fs::remove_file(&setup).unwrap();
    symlink("/etc/shadow", &setup).unwrap();
    assert_eq!(error(computer.prepare(&snapshot).await).0, "Refused");
    assert!(computer.calls().is_empty(), "{:?}", computer.calls());
}

#[tokio::test]
async fn only_what_was_prepared_can_be_activated() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    // A system that is complete, but that the helper hasn't worked out itself.
    let built = computer
        .path("store")
        .join(format!("{:032}-nixos-system-zero", 1));
    for name in [
        built.to_str().unwrap(),
        "",
        "../../etc",
        "0123456789abcdef-0123456789abcdef",
        "0123456789abcdef-0123456789abcdef/../x",
        "main",
    ] {
        assert_eq!(
            error(proxy.switch(name, "now").await).0,
            "NotFound",
            "{name}"
        );
    }
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    assert_eq!(
        error(proxy.switch(&prepared.id, "later").await).0,
        "Refused"
    );
    assert_eq!(error(proxy.go_to(77, "now").await).0, "NotFound");
    assert_eq!(computer.running(), "first");
}

#[tokio::test]
async fn a_new_kernel_waits_for_a_restart() {
    let computer = Computer::started().await;
    fs::remove_file(computer.path("next/kernel")).unwrap();
    symlink(
        computer.path("store/kernel-b"),
        computer.path("next/kernel"),
    )
    .unwrap();
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    assert!(prepared.needs_restart);

    let proxy = computer.proxy().await;
    let (name, text) = error(proxy.switch(&prepared.id, "now").await);
    assert_eq!(name, "Refused");
    assert_eq!(
        text,
        "This version changes the kernel, so it can only start with a restart."
    );
    assert_eq!(computer.numbers().await, [2, 1]);

    proxy.switch(&prepared.id, "next-boot").await.unwrap();
    assert_eq!(computer.running(), "first");
    assert_eq!(computer.starts_with(), "next");
    assert!(computer.read("boot-menu").starts_with("system-3-link\n"));
}

#[tokio::test]
async fn a_restart_is_the_way_when_nixos_cant_tell() {
    let computer = Computer::started().await;
    computer.write("dry-ends", "1");
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    assert!(prepared.needs_restart);
}

#[tokio::test]
async fn the_running_system_makes_the_entries_ready_for_the_builder_of_the_next_one() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::started().await;
    let program = "run/current-system/doma/before-switch";
    let here = computer.path("").display().to_string();
    fs::create_dir_all(computer.path("run/current-system/doma")).unwrap();
    computer.write(
        program,
        &format!("#!/bin/sh\necho before >> {here}/calls\nexit 1\n"),
    );
    let whole = fs::Permissions::from_mode(0o755);
    fs::set_permissions(computer.path(program), whole).unwrap();
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    let proxy = computer.proxy().await;
    // Also if it can't.
    proxy.switch(&prepared.id, "now").await.unwrap();
    assert_eq!(computer.calls()[3..], ["before", "next switch"]);
}

#[tokio::test]
async fn a_switch_that_fails_partway_goes_back() {
    let computer = Computer::started().await;
    computer.write("next/ends-switch", "4");
    computer.write(
        "next/says",
        "Failed to start cups.service\nwarning: the following units failed: cups.service\n",
    );
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    let proxy = computer.proxy().await;
    let (name, text) = error(proxy.switch(&prepared.id, "now").await);
    assert_eq!(name, "Failed");
    assert_eq!(
        text,
        "The new version couldn't be activated: cups.service didn't start. Doma went back to the version before."
    );
    assert_eq!(computer.running(), "first");
    assert_eq!(computer.starts_with(), "first");
    // The version that failed isn't in the boot menu either.
    assert_eq!(
        computer.read("boot-menu"),
        "system-2-link\nsystem-1-link\nsystem-2-link\n"
    );
    assert_eq!(computer.calls()[3..], ["next switch", "first switch"]);
    // The owner can still try it with a restart.
    proxy.switch(&prepared.id, "next-boot").await.unwrap();
    assert_eq!(computer.starts_with(), "next");
}

#[tokio::test]
async fn a_service_that_was_broken_before_stops_nothing() {
    let computer = Computer::started().await;
    computer.write(
        "broken-units",
        "flaky.service loaded failed failed A flaky service\n",
    );
    computer.write("next/ends-switch", "4");
    computer.write(
        "next/says",
        "warning: the following units failed: flaky.service\n",
    );
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    computer
        .proxy()
        .await
        .switch(&prepared.id, "now")
        .await
        .unwrap();
    assert_eq!(computer.running(), "next");
}

#[tokio::test]
async fn a_switch_that_is_killed_goes_back() {
    let computer = Computer::started().await;
    computer.write("next/dies-switch", "");
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    let (name, text) = error(computer.proxy().await.switch(&prepared.id, "now").await);
    assert_eq!(name, "Failed");
    assert_eq!(
        text,
        "The change was interrupted. Doma went back to the version before."
    );
    assert_eq!(computer.running(), "first");
    assert_eq!(computer.starts_with(), "first");
    assert_eq!(computer.numbers().await, [2, 1]);
}

#[tokio::test]
async fn an_interrupted_switch_is_undone_only_until_the_next_start() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    let zero = fs::canonicalize(computer.path("profiles/system-1-link")).unwrap();
    // As if a switch from version 1 to version 2 had been cut off.
    let note = |boot: &str| {
        let note = serde_json::json!({
            "boot": boot, "default": 1, "running": zero, "newest": 2, "live": true,
        });
        computer.write("state/under-way.json", &note.to_string());
    };
    note("an earlier start");
    proxy.tidy(7).await.unwrap();
    assert_eq!(computer.running(), "first");
    assert!(!computer.path("state/under-way.json").exists());

    note(&fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap());
    proxy.tidy(7).await.unwrap();
    assert_eq!(computer.running(), "zero");
    assert_eq!(computer.starts_with(), "zero");
}

#[tokio::test]
async fn there_and_back() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    proxy.go_to(1, "now").await.unwrap();
    assert_eq!(
        (computer.running(), computer.starts_with()),
        ("zero".into(), "zero".into())
    );
    assert_eq!(computer.numbers().await, [2, 1]);
    proxy.go_to(2, "now").await.unwrap();
    assert_eq!(
        (computer.running(), computer.starts_with()),
        ("first".into(), "first".into())
    );
    proxy.go_to(1, "next-boot").await.unwrap();
    assert_eq!(
        (computer.running(), computer.starts_with()),
        ("first".into(), "zero".into())
    );
    // Nix isn't asked for a version that is still on the disk.
    assert!(
        computer
            .calls()
            .iter()
            .all(|call| !call.starts_with("nix "))
    );
}

/// As from History: a version from before gets a new number, like any other that somebody switches to.
#[tokio::test]
async fn a_version_from_before_is_switched_to_like_a_new_one() {
    let mut computer = Computer::started().await;
    let proxy = computer.proxy().await;
    for name in ["Kept", "Left"] {
        computer.new_version(name).await;
    }
    let systems = async |computer: &Computer| -> Vec<(u64, String)> {
        let versions = computer.versions().await.into_iter();
        versions.map(|one| (one.number, one.system)).collect()
    };
    let before = systems(&computer).await;
    let [(4, left), (3, kept), ..] = &before[..] else {
        panic!("{before:?}")
    };
    let asked = computer.calls().len();
    let runs = || fs::read_link(computer.path("run/current-system")).unwrap();

    // Like any other change, it leaves everything as it was if it doesn't work.
    let ends = Path::new(kept).join("ends-switch");
    fs::write(&ends, "1").unwrap();
    proxy.switch_again(3, "now").await.unwrap_err();
    assert_eq!(systems(&computer).await, before);
    assert_eq!(runs(), Path::new(left));
    fs::remove_file(ends).unwrap();

    proxy.switch_again(3, "now").await.unwrap();
    assert_eq!(runs(), Path::new(kept));
    let after = systems(&computer).await;
    assert_eq!(after[0], (5, kept.clone()));
    assert_eq!(after[1..], before);
    // Asked twice, it is still the same version.
    proxy.switch_again(3, "next-boot").await.unwrap();
    assert_eq!(systems(&computer).await, after);
    // Nix has nothing to work out for it.
    let calls = computer.calls().split_off(asked);
    assert!(calls.iter().all(|call| !call.starts_with("nix ")));

    // One that didn't start gets new tries.
    computer.reboot_without_success();
    proxy.switch_again(4, "next-boot").await.unwrap();
    computer.reboot_without_success();
    proxy.switch_again(4, "next-boot").await.unwrap();
    let numbers = computer.numbers().await;
    assert_eq!(numbers[1..], [6, 5, 4, 3, 2, 1]);
    assert!(numbers[0] > 6);

    // If the next one doesn't start, systemd-boot takes the newest that does. That has to be the version that was kept.
    proxy.switch_again(3, "now").await.unwrap();
    computer.reboot();
    computer.restart().await;
    computer.new_version("New").await;
    assert_eq!(systems(&computer).await[1].1, *kept);
    computer.proxy().await.tidy(0).await.unwrap();
    // And one that ran before that.
    let stay = systems(&computer).await;
    assert_eq!((stay.len(), &stay[1].1), (3, kept));
}

fn runs(computer: &Computer) -> PathBuf {
    fs::canonicalize(computer.path("run/current-system")).unwrap()
}

fn starts(computer: &Computer) -> PathBuf {
    fs::canonicalize(computer.path("profiles/system")).unwrap()
}

/// NixOS writes only the newest 20 versions into the boot menu. One that is no longer among them comes back to its top, and so do
/// the lines that name its system.
#[tokio::test]
async fn a_version_that_the_boot_menu_has_forgotten_is_at_its_top_again() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    for name in ["Kept", "Left"] {
        computer.new_version(name).await;
    }
    let link = |number: u64| computer.path(&format!("profiles/system-{number}-link"));
    let system = |number: u64| fs::read_link(link(number)).unwrap();
    let (kept, left) = (system(3), system(4));
    for number in 5..=30 {
        symlink(&left, link(number)).unwrap();
    }
    proxy.go_to(30, "now").await.unwrap();
    let offer = [(7, 1_798_000_000, kept.to_str().unwrap(), "Kept")];
    proxy.offer_versions(0, &offer).await.unwrap();

    for when in ["next-boot", "now"] {
        proxy.switch_again(3, when).await.unwrap();
        assert_eq!(system(31), kept);
        assert_eq!(computer.numbers().await[0], 31);
        let default = fs::read_link(computer.path("profiles/system")).unwrap();
        assert_eq!(default, Path::new("system-31-link"));
        let menu = computer.read("state/versions");
        assert!(menu.contains("\ncommit 7 31 "), "{menu}");
    }
    // What ran before is the next one in the menu, for the case that this one doesn't start.
    assert_eq!(runs(&computer), kept);
    assert_eq!(system(30), left);

    // Something new is taken back before the restart that it needs.
    computer.rename_profile("Taken back");
    let new = computer.prepare(&computer.snapshot()).await.unwrap();
    proxy.switch(&new.id, "next-boot").await.unwrap();
    proxy.go_to(31, "now").await.unwrap();
    assert_eq!(starts(&computer), kept);
    assert_eq!(computer.numbers().await[..2], [32, 31]);
}

/// The program that switches is killed, or the power fails before the boot menu is written.
#[tokio::test]
async fn a_switch_to_a_version_from_before_can_end_at_any_moment() {
    let mut computer = Computer::started().await;
    for name in ["Kept", "Left"] {
        computer.new_version(name).await;
    }
    let link = |number: u64| computer.path(&format!("profiles/system-{number}-link"));
    let (kept, left) = (
        fs::read_link(link(3)).unwrap(),
        fs::read_link(link(4)).unwrap(),
    );
    for (dies, when) in [("dies-switch", "now"), ("dies-boot", "next-boot")] {
        fs::write(kept.join(dies), "").unwrap();
        let answer = error(computer.proxy().await.switch_again(3, when).await);
        let why = "The change was interrupted. Doma went back to the version before.";
        assert_eq!(answer, ("Failed".into(), why.into()), "{when}");
        assert_eq!(runs(&computer), left);
        assert_eq!(starts(&computer), left);
        assert_eq!(computer.numbers().await, [4, 3, 2, 1]);
        fs::remove_file(kept.join(dies)).unwrap();
    }

    // Number 5 is on the list, and the boot menu has never heard of it. So the computer starts with number 4.
    let note = serde_json::json!({
        "boot": "an earlier start", "default": 4, "running": left, "newest": 4, "live": false,
    });
    computer.write("state/under-way.json", &note.to_string());
    symlink(&kept, link(5)).unwrap();
    fs::remove_file(computer.path("profiles/system")).unwrap();
    symlink("system-5-link", computer.path("profiles/system")).unwrap();
    computer.reboot_into(4);
    computer.restart().await;
    assert_eq!(runs(&computer), left);
    computer.proxy().await.switch_again(3, "now").await.unwrap();
    assert_eq!(runs(&computer), kept);
    assert_eq!(starts(&computer), kept);
    // The number that didn't start has no tries left, as far as anybody knows. This one is new and at the top.
    let versions = computer.versions().await;
    assert!(
        versions[0].current && versions[0].number > 5,
        "{versions:?}"
    );
    assert!(!computer.path("state/under-way.json").exists());
}

/// The number is all that a caller says about the system.
#[tokio::test]
async fn whoever_lies_about_a_version_from_before_changes_nothing() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    computer.new_version("Three").await;
    computer.new_version("Four").await;
    // It has another kernel than the running one.
    let kernel = computer.path("profiles/system-3-link/kernel");
    fs::remove_file(&kernel).unwrap();
    symlink(computer.path("store/kernel-b"), kernel).unwrap();
    let own = computer.path("mine");
    fs::create_dir_all(own.join("bin")).unwrap();
    fs::write(own.join("bin/switch-to-configuration"), "").unwrap();
    let link = |number: u64| computer.path(&format!("profiles/system-{number}-link"));
    // Outside of the store, and something in it that isn't a system.
    symlink(&own, link(7)).unwrap();
    let other = computer.path("store").join(format!("{:032}-other", 7));
    fs::create_dir_all(other.join("doma")).unwrap();
    fs::write(other.join("doma/snapshot.json"), r#"{"id":"sha256-x"}"#).unwrap();
    symlink(&other, link(8)).unwrap();
    let state = || {
        let default = fs::read_link(computer.path("profiles/system")).unwrap();
        (default, computer.running(), computer.calls())
    };
    let before = state();
    for (number, when, why) in [
        (0, "now", "NotFound"),
        (6, "now", "NotFound"),
        (7, "now", "NotFound"),
        (u64::MAX, "next-boot", "NotFound"),
        (8, "now", "Refused"),
        // It is there, but nothing says that Doma has made it.
        (1, "now", "Refused"),
        // Only with a restart, whatever a caller says.
        (3, "now", "Refused"),
        (3, "never", "Refused"),
        (3, "", "Refused"),
    ] {
        let answer = error(proxy.switch_again(number, when).await);
        assert_eq!(answer.0, why, "{number} {when:?}: {}", answer.1);
        assert_eq!(state(), before, "{number} {when:?}");
    }
    // Nobody gets further with something else than a number.
    let body = (own.to_str().unwrap(), "now");
    let call = computer.connection.call_method(
        Some(doma_bus::ACTIVATION.bus),
        doma_bus::ACTIVATION.path,
        Some(doma_bus::ACTIVATION.interface),
        "SwitchAgain",
        &body,
    );
    call.await.unwrap_err();
    assert_eq!(state(), before);
}

#[tokio::test]
async fn a_build_that_fails_changes_nothing() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    computer.write(
        "eval-fails",
        "error:\n       … while evaluating\n\n       error: attribute 'blendr' missing\n",
    );
    let (name, text) = error(computer.prepare(&snapshot).await);
    assert_eq!(name, "BuildFailed");
    assert!(text.ends_with("\n\nattribute 'blendr' missing"), "{text}");

    fs::remove_file(computer.path("eval-fails")).unwrap();
    computer.write("build-fails", "");
    let (name, text) = error(computer.prepare(&snapshot).await);
    assert_eq!(name, "BuildFailed");
    assert!(
        text.ends_with("\n\nbuilder failed with exit code 3"),
        "{text}"
    );
    assert_eq!(computer.running(), "first");
    // Trying again would change nothing.
    assert_eq!(computer.read("builds").lines().count(), 1);

    // Once the trouble is gone, the same snapshot works.
    fs::remove_file(computer.path("build-fails")).unwrap();
    computer.prepare(&snapshot).await.unwrap();
}

#[tokio::test]
async fn an_official_build_asks_no_cache_that_nobody_signs() {
    let computer = Computer::started().await;
    let lock = computer.read("profile/flake.lock");
    computer.write(
        "profile/flake.lock",
        &lock.replace(r#""repo":"doma""#, r#""repo":"doma-os""#),
    );
    // Nix gives up when GitHub doesn't answer. It is asked once more, and compiles what it can't get.
    computer.write("github-is-down", "");
    computer.prepare(&computer.snapshot()).await.unwrap();
    let builds = computer.read("builds");
    let builds: Vec<&str> = builds.lines().collect();
    assert!(
        matches!(builds[..], [first, second] if !first.contains("--fallback")
            && second.contains("--fallback")),
        "{builds:?}"
    );
    assert!(!builds.concat().contains("substituters"), "{builds:?}");
}

/// Its caches are gone from GitHub since Doma 0.3.0.
#[tokio::test]
async fn an_older_doma_without_its_programs_is_refused_and_never_compiled() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    let gone =
        |path: &str| format!(r#"@nix {{"action":"msg","level":3,"msg":"  {path}.drv"}}"#) + "\n";
    for listed in [NAMED, ""] {
        let path = doma(&computer, listed, "null");
        computer.write("gone", &gone(&path));
        computer.write("needs-it", "");
        computer.write("builds", "");
        let (name, text) = error(computer.prepare(&snapshot).await);
        assert_eq!(name, "BuildFailed");
        assert!(text.contains("would take hours"), "{text}");
        // The windows only show the first paragraph.
        assert!(!text.contains('\n'), "{text}");
        // Nix was only asked what it would do.
        let builds = computer.read("builds");
        assert_eq!(builds.lines().count(), 2, "{builds}");
        assert!(
            builds.lines().all(|call| call.contains(" --dry-run ")),
            "{builds}"
        );
    }
    assert_eq!(computer.running(), "first");
    assert_eq!(computer.starts_with(), "first");
    // Whoever has it in a folder wants it compiled.
    let (folder, _) = folder_snapshots(&computer);
    computer.prepare(&folder).await.unwrap();
}

/// History needs nothing of what is gone: neither for a version that is here, nor for one that is made again from what is here,
/// such as with another password.
#[tokio::test]
async fn an_older_doma_on_this_computer_needs_no_download() {
    let computer = Computer::started().await;
    let path = doma(&computer, NAMED, r#"{"narHash":"sha256-right"}"#);
    let older = computer.snapshot();
    let prepared = computer.prepare(&older).await.unwrap();
    let proxy = computer.proxy().await;
    proxy.switch(&prepared.id, "now").await.unwrap();
    computer.write("listed", "null");
    computer.new_version("Newer").await;

    let gone = format!(r#"@nix {{"action":"msg","level":3,"msg":"  {path}.drv"}}"#);
    computer.write("gone", &gone);
    computer.write("needs-it", "");
    computer.write("github-is-down", "");
    computer.write("builds", "");
    proxy.switch_again(3, "now").await.unwrap();
    assert_eq!(computer.running(), "next");
    assert_eq!(
        fs::read_link(computer.path("run/current-system")).unwrap(),
        Path::new(&prepared.system)
    );
    proxy.go_to(4, "now").await.unwrap();
    proxy.go_to(3, "now").await.unwrap();
    assert_eq!(computer.prepare(&older).await.unwrap().id, prepared.id);
    assert_eq!(computer.read("builds"), "");

    // The program that draws the name of the computer isn't kept, and this system has its picture already.
    fs::remove_file(computer.path("needs-it")).unwrap();
    fs::remove_file(computer.path("github-is-down")).unwrap();
    doma(&computer, NAMED, "null");
    computer.rename_profile("Another password");
    computer.prepare(&computer.snapshot()).await.unwrap();
}

/// What the source and Nix say about Doma's program. `store` is what the path in the store has.
fn doma(computer: &Computer, listed: &str, store: &str) -> String {
    let path = computer.path("store/00000000000000000000000000000008-doma-1.0");
    let path = path.to_str().unwrap().to_owned();
    computer.write(
        "listed",
        &format!(
            r#"{{"needs":[{{"plan":"{path}.drv","path":"{path}"}}],"programs":{{{listed}}}}}"#
        )
        .replace("DOMA", &path),
    );
    computer.write("known", &format!(r#"{{"{path}":{store}}}"#));
    path
}

const NAMED: &str = r#""DOMA":{"narHash":"sha256-right","narSize":1}"#;

/// The same base as before, with one archive installed by the system derivation.
fn patch(computer: &Computer) -> serde_json::Value {
    let path = doma(computer, NAMED, r#"{"narHash":"sha256-right"}"#);
    let mut listed: serde_json::Value = serde_json::from_str(&computer.read("listed")).unwrap();
    listed["archives"] = serde_json::json!([{
        "path": format!("{path}.tar.zst"),
        "program": format!("{path}-calculator"),
        "fileSize": 19_889_337,
    }]);
    computer.write("listed", &listed.to_string());
    listed
}

#[tokio::test]
async fn a_trial_adds_compressed_bytes_that_nix_lists_as_builds_only_once() {
    let computer = Computer::new().await;
    let listed = patch(&computer);
    let nix = Nix::new(Places {
        nix: computer.path("bin"),
        store: computer.path("store"),
        units: Units::None,
        ..Places::default()
    });
    let flake = Flake::write(
        &computer.snapshot().folder,
        Some(&machine()),
        Apps::Apart,
        &computer.path("flake"),
    )
    .unwrap();
    let plan = nix.evaluate_with_apps(&flake).await.unwrap();
    computer.write(
        "app-plan",
        r#"@nix {"action":"result","fields":[101,1258000],"id":2,"type":106}"#,
    );
    assert_eq!(nix.download_size(&plan).await, Some(1_258_000 + 19_889_337));
    for field in ["path", "program"] {
        let present = listed["archives"][0][field].as_str().unwrap();
        fs::write(present, "").unwrap();
        assert_eq!(nix.download_size(&plan).await, Some(1_258_000));
        fs::remove_file(present).unwrap();
    }
}

#[tokio::test]
async fn a_complete_cargo_release_counts_archives_without_trying_the_unsigned_cache() {
    let computer = Computer::new().await;
    let nix = Nix::new(Places {
        nix: computer.path("bin"),
        store: computer.path("store"),
        units: Units::None,
        ..Places::default()
    });
    let flake = Flake::write(
        &computer.snapshot().folder,
        Some(&machine()),
        Apps::Apart,
        &computer.path("flake"),
    )
    .unwrap();
    let path = computer.path("store/00000000000000000000000000000008-doma.tar.zst");
    let program = computer.path("store/00000000000000000000000000000009-doma-assemble-doma");
    let archive = serde_json::json!({"path":path, "program":program, "fileSize":1000});
    for (key, value) in [
        ("path", serde_json::json!("/etc/shadow")),
        ("program", serde_json::json!("/bin/sh")),
        ("fileSize", serde_json::json!(536_870_913)),
    ] {
        let mut bad = archive.clone();
        bad[key] = value;
        computer.write("artifacts", &serde_json::json!([bad]).to_string());
        nix.evaluate(&flake).await.unwrap_err();
    }
    computer.write("artifacts", &serde_json::json!([archive]).to_string());
    computer.write("listed", r#"{"needs":[],"programs":{}}"#);
    nix.evaluate(&flake).await.unwrap_err();
    computer.write("listed", "null");
    let plan = nix.evaluate_with_apps(&flake).await.unwrap();
    assert!(nix.download_programs(&plan, |_| {}).await.unwrap());
    assert!(computer.read("builds").is_empty());
    computer.write("app-plan", concat!(
        r#"@nix {"action":"msg","level":3,"msg":"  /nix/store/00000000000000000000000000000001-doma-assemble-doma.drv"}"#, "\n",
        r#"@nix {"action":"result","fields":[101,2000],"id":2,"type":106}"#,
    ));
    assert_eq!(nix.download_size(&plan).await, Some(3000));
    for present in [path, program] {
        fs::write(&present, "").unwrap();
        assert_eq!(nix.download_size(&plan).await, Some(2000));
        fs::remove_file(present).unwrap();
    }
    computer.write("github-is-down", "");
    nix.build(&plan, None, |_| {}).await.unwrap_err();
    let builds = computer.read("builds");
    assert_eq!(builds.lines().count(), 4, "{builds}");
    for call in builds.lines() {
        assert!(
            call.contains("--option substituters https://cache.nixos.org/ https://cache.example")
        );
        assert!(!call.contains("trusted=") && !call.contains("--fallback"));
    }
}

#[tokio::test]
async fn a_patch_needs_a_checked_base_and_never_falls_back_to_compiling() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    let listed = patch(&computer);
    for (field, invalid) in [
        ("needs", serde_json::json!([])),
        ("programs", serde_json::json!({})),
        (
            "archives",
            serde_json::json!([{"path": "/etc/passwd", "program": "/bin/sh", "fileSize": 1}]),
        ),
    ] {
        let mut bad = listed.clone();
        bad[field] = invalid;
        computer.write("listed", &bad.to_string());
        computer.prepare(&snapshot).await.unwrap_err();
    }
    assert!(computer.read("builds").is_empty());
    computer.write("listed", &listed.to_string());
    computer.write("known", "{}");
    computer.prepare(&snapshot).await.unwrap_err();
    let base = listed["needs"][0]["path"].as_str().unwrap();
    let local = serde_json::json!({base: {"narHash": "sha256-other", "ultimate": true}});
    computer.write("known", &local.to_string());
    computer.prepare(&snapshot).await.unwrap_err();
    assert!(!computer.path("deleted").exists());
    assert!(!computer.read("builds").contains("nixos-system"));

    patch(&computer);
    computer.write("github-is-down", "");
    computer.prepare(&snapshot).await.unwrap_err();
    let builds = computer.read("builds");
    assert!(builds.contains("--max-jobs 0"), "{builds}");
    assert!(!builds.contains("--fallback"), "{builds}");
    let system = builds.lines().last().unwrap();
    assert!(system.contains("nixos-system") && system.contains("https://cache.nixos.org/"));
    assert!(!system.contains("programs-") && !system.contains("--extra-substituters"));
    assert_eq!(computer.running(), "first");
    assert_eq!(computer.starts_with(), "first");
}

#[tokio::test]
async fn a_patch_checks_the_programs_behind_the_links_before_deleting_anything() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    let mut listed = patch(&computer);
    let child = computer.path("store/00000000000000000000000000000007-doma-mail-1.0");
    let child = child.to_str().unwrap();
    listed["programs"][child] = serde_json::json!({"narHash":"sha256-mail"});
    computer.write("listed", &listed.to_string());
    // The whole package has the right links. The file behind one of them differs.
    let mut known: serde_json::Value = serde_json::from_str(&computer.read("known")).unwrap();
    known[child] = serde_json::json!({"narHash":"sha256-other", "ultimate":true});
    computer.write("known", &known.to_string());
    let (_, why) = error(computer.prepare(&snapshot).await);
    assert!(why.contains("don't match this update"), "{why}");

    // Nor may a download that is in use be ignored or removed.
    known[child]["ultimate"] = false.into();
    computer.write("known", &known.to_string());
    computer.write("runs", &format!("{child}\n"));
    let (_, why) = error(computer.prepare(&snapshot).await);
    assert!(why.contains("don't match this update"), "{why}");
    fs::remove_file(computer.path("runs")).unwrap();
    let (_, why) = error(computer.prepare(&snapshot).await);
    assert!(why.contains("Nothing was deleted"), "{why}");
    assert!(!computer.path("deleted").exists());
    assert!(!computer.read("builds").contains("nixos-system"));

    // Once known to be unused, a bad download is still removed.
    computer.write("runs", "");
    computer.prepare(&snapshot).await.unwrap_err();
    assert!(computer.read("deleted").contains(child));
    known[child] = serde_json::json!({"narHash":"sha256-mail", "ultimate":true});
    computer.write("known", &known.to_string());
    computer.prepare(&snapshot).await.unwrap();
}

#[tokio::test]
async fn going_back_restores_the_program_before_the_patch_without_downloading_it() {
    let computer = Computer::started().await;
    patch(&computer);
    computer.write("run/current-system/bin/doma-calculator", "original");
    computer.write("next/bin/doma-calculator", "patched");
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    let proxy = computer.proxy().await;
    proxy.switch(&prepared.id, "now").await.unwrap();
    let builds = computer.read("builds");
    let calculator = || computer.read("run/current-system/bin/doma-calculator");
    assert_eq!(calculator(), "patched");
    computer.write("github-is-down", "");
    proxy.go_to(2, "now").await.unwrap();
    assert_eq!(calculator(), "original");
    assert_eq!(computer.starts_with(), "first");
    proxy.go_to(3, "now").await.unwrap();
    assert_eq!(calculator(), "patched");
    assert_eq!(computer.read("builds"), builds);
}

#[tokio::test]
async fn a_swapped_program_is_refused_before_anything_is_made_with_it() {
    let computer = Computer::started().await;
    let swapped = r#"{"narHash":"sha256-swapped","ultimate":false}"#;
    let path = doma(&computer, NAMED, swapped);
    computer.write("runs", "");
    let snapshot = computer.snapshot();
    let (name, text) = error(computer.prepare(&snapshot).await);
    assert_eq!(name, "BuildFailed");
    assert!(
        text.starts_with("This download isn't the program that Doma's source names: doma-1.0."),
        "{text}"
    );
    assert!(text.ends_with("the next try downloads it again."), "{text}");
    // Only Doma's own program was asked for. It is gone, with everything that was made with it.
    let builds = computer.read("builds");
    assert_eq!(builds.lines().count(), 2, "a look, and the download");
    let asked = format!("{path}.drv^out");
    assert!(builds.lines().all(|call| call.ends_with(&asked)));
    let deleted = computer.read("deleted");
    let both = format!("{path} {}", path.replace("8-doma-1.0", "9-made-with-it"));
    assert!(deleted.trim_end().ends_with(&both), "{deleted}");

    // Something needs it, and it stays.
    computer.write("in-use", "");
    let (_, text) = error(computer.prepare(&snapshot).await);
    assert!(text.contains("It couldn't be deleted"), "{text}");
    assert!(text.ends_with("it is still alive."), "{text}");

    // The next try gets the right one.
    doma(&computer, NAMED, &swapped.replace("swapped", "right"));
    computer.prepare(&snapshot).await.unwrap();
}

#[tokio::test]
async fn whatever_else_a_cache_with_programs_brings_is_refused() {
    let computer = Computer::started().await;
    let right = r#"{"narHash":"sha256-right","ultimate":false}"#;
    let path = doma(&computer, NAMED, right);
    let other = path.replace("8-doma-1.0", "7-another-app");
    computer.write(
        "known",
        &format!(r#"{{"{path}":{right},"{other}":{right}}}"#),
    );
    computer.write("runs", "");
    computer.write("brings", &other);
    let (_, text) = error(computer.prepare(&computer.snapshot()).await);
    assert!(text.contains("names: another-app. "), "{text}");
}

#[tokio::test]
async fn a_program_from_this_computer_can_be_another_one() {
    let computer = Computer::started().await;
    // Not every program is the same each time it is made.
    let built_here = r#"{"narHash":"sha256-another","ultimate":true}"#;
    let path = doma(&computer, NAMED, built_here);
    computer.prepare(&computer.snapshot()).await.unwrap();
    // One that came with the installation runs already.
    doma(&computer, NAMED, r#"{"narHash":"sha256-another"}"#);
    computer.write("runs", &format!("{path}\n"));
    computer.rename_profile("Next");
    computer.prepare(&computer.snapshot()).await.unwrap();
    assert!(!computer.path("deleted").exists());
}

#[tokio::test]
async fn programs_that_the_source_does_not_name_are_compiled() {
    let computer = Computer::started().await;
    let (snapshot, _) = folder_snapshots(&computer);
    let built_here = r#"{"narHash":"sha256-another","ultimate":true}"#;
    doma(&computer, "", built_here);
    let compiles = computer.gate("compiles");
    let mut progress = computer.proxy().await.receive_preparing().await.unwrap();
    let hears_it = async {
        loop {
            let signal = in_time(progress.next()).await.expect("it says so");
            if signal.args().unwrap().text()
                == "Compiling Doma. 1 of 3 packages built. Building doma"
            {
                assert_eq!(*signal.args().unwrap().percent(), 33);
                break compiles.lets_go();
            }
        }
    };
    let (prepared, _) = tokio::join!(computer.prepare(&snapshot), hears_it);
    prepared.unwrap();
    // Nobody could tell a wrong one, so no cache with finished programs is asked for them.
    let builds = computer.read("builds");
    let builds: Vec<&str> = builds.lines().collect();
    let caches = "--option substituters https://cache.nixos.org/ https://cache.example ";
    assert!(
        matches!(builds[..], [first, second] if first.contains(caches) && !second.contains("substituters")),
        "{builds:?}"
    );
}

#[tokio::test]
async fn a_system_has_to_say_where_it_comes_from() {
    let computer = Computer::started().await;
    computer.write("says-nothing", "");
    let (name, text) = error(computer.prepare(&computer.snapshot()).await);
    assert_eq!(name, "BuildFailed");
    assert!(
        text.contains("don't say which version they come from"),
        "{text}"
    );
}

#[tokio::test]
async fn tidying_keeps_the_way_back() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    for name in ["Two", "Three"] {
        computer.rename_profile(name);
        let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
        proxy.switch(&prepared.id, "now").await.unwrap();
    }
    assert_eq!(computer.numbers().await, [4, 3, 2, 1]);
    // Everything is from today.
    assert_eq!(proxy.tidy(7).await.unwrap(), 0);
    // Number 2 is the one this computer was started with, and number 1 the one before that.
    assert_eq!(proxy.tidy(0).await.unwrap(), 0);
    let running = fs::read_link(computer.path("run/current-system")).unwrap();
    fs::remove_file(computer.path("run/booted-system")).unwrap();
    symlink(running, computer.path("run/booted-system")).unwrap();
    assert_eq!(proxy.tidy(0).await.unwrap(), 2);
    assert_eq!(computer.numbers().await, [4, 3]);
    // The boot menu doesn't offer what is gone.
    assert_eq!(
        computer.read("boot-menu"),
        "system-4-link\nsystem-3-link\nsystem-4-link\n"
    );
}

#[tokio::test]
async fn going_back_doesnt_make_the_version_in_use_an_old_one() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    for name in ["Three", "Four", "Bad update"] {
        computer.new_version(name).await;
    }
    computer.reboot();
    // The owner goes back to version 3 in History, keeps it, and installs an app some time later.
    proxy.go_to(3, "now").await.unwrap();
    computer.reboot();
    computer.new_version("One more app").await;
    computer.reboot();
    proxy.tidy(0).await.unwrap();
    // The way back leads to what ran until a moment ago, and not to the update that was rejected.
    assert_eq!(computer.numbers().await, [6, 3]);
}

#[tokio::test]
async fn a_version_that_didnt_start_gets_new_tries() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    proxy.switch(&prepared.id, "next-boot").await.unwrap();
    // Asked twice before the restart, it is still the same version.
    proxy.switch(&prepared.id, "next-boot").await.unwrap();
    assert_eq!(computer.numbers().await, [3, 2, 1]);

    // Its entry in the boot menu has no tries left, and NixOS keeps an entry that says the same as before. The entry
    // has the number in it, so another number is another entry.
    computer.reboot_without_success();
    proxy.go_to(3, "next-boot").await.unwrap();
    assert_eq!(computer.starts_with(), "next");
    let versions = computer.versions().await;
    let numbers: Vec<_> = versions.iter().map(|version| version.number).collect();
    assert_eq!(numbers, [5, 3, 2, 1]);
    assert_eq!(versions[0].system, prepared.system);
    assert_eq!(
        computer.read("boot-menu"),
        "system-5-link\nsystem-1-link\nsystem-2-link\nsystem-3-link\nsystem-5-link\n"
    );
    // One new version is enough, however it is asked for.
    proxy.switch(&prepared.id, "next-boot").await.unwrap();
    proxy.go_to(3, "next-boot").await.unwrap();
    assert_eq!(computer.numbers().await, [5, 3, 2, 1]);

    // And the same after **Activate**.
    computer.reboot_without_success();
    proxy.switch(&prepared.id, "now").await.unwrap();
    assert_eq!(computer.numbers().await, [7, 5, 3, 2, 1]);
    assert_eq!(computer.running(), "next");
    computer.reboot();
    proxy.go_to(2, "now").await.unwrap();
    proxy.go_to(7, "now").await.unwrap();
    assert_eq!(computer.numbers().await, [7, 5, 3, 2, 1]);
}

#[tokio::test]
async fn a_boot_menu_that_couldnt_be_written_is_written_the_next_time() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    for name in ["Three", "Four"] {
        computer.new_version(name).await;
    }
    computer.reboot();
    let menu = computer.read("boot-menu");
    computer.write("run/current-system/ends-boot", "1");
    computer.write("run/current-system/says", "No space left on device\n");
    let (name, text) = error(proxy.tidy(0).await);
    assert_eq!(name, "Failed");
    assert_eq!(
        text,
        "The boot menu couldn't be written, so it still offers versions that were removed: No space left on device. \
         Doma tries again the next time it removes old versions."
    );
    assert_eq!(computer.read("boot-menu"), menu);
    // Their files stay for as long as somebody can pick them.
    assert!(!computer.calls().contains(&"nix store gc".to_owned()));

    fs::remove_file(computer.path("run/current-system/ends-boot")).unwrap();
    let cleared = computer.gate("gc-ends");
    assert_eq!(proxy.tidy(0).await.unwrap(), 2);
    assert_eq!(
        computer.read("boot-menu"),
        "system-4-link\nsystem-3-link\nsystem-4-link\n"
    );
    in_time(cleared.reached()).await;
    cleared.lets_go();
    // Once is enough.
    let calls = computer.calls().len();
    assert_eq!(proxy.tidy(0).await.unwrap(), 0);
    assert_eq!(computer.calls().len(), calls);
}

#[tokio::test]
async fn strangers_cant_keep_the_space_from_being_freed() {
    let computer = Computer::started().await;
    for name in ["Three", "Four"] {
        computer.new_version(name).await;
    }
    computer.reboot();
    let snapshot = computer.snapshot();
    let (begins, ends) = (computer.gate("gc-begins"), computer.gate("gc-ends"));
    assert_eq!(computer.proxy().await.tidy(0).await.unwrap(), 2);
    in_time(begins.reached()).await;

    let stranger = rustix::process::getuid().as_raw() + 1;
    computer.write("system.json", &format!(r#"{{"uid":{stranger}}}"#));
    for _ in 0..3 {
        assert_eq!(error(computer.prepare(&snapshot).await).0, "Denied");
    }
    begins.lets_go();
    in_time(ends.reached()).await;
    let calls = computer.calls();
    let begun = calls.iter().filter(|call| *call == "nix store gc").count();
    assert_eq!(begun, 1);
}

#[tokio::test]
async fn stored_passwords_reach_the_system() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    let folder = computer.path("passwords");
    fs::create_dir(&folder).unwrap();
    let list = r#"{"identity":"/persistent/home/x/.local/state/doma/key","secrets":{"wifi-home":"wifi-home.age"},"locked":[]}"#;
    fs::write(folder.join("secrets.json"), list).unwrap();
    let encrypted = |content: &str| {
        let text = format!("age-encryption.org/v1\n{content}");
        fs::write(folder.join("wifi-home.age"), text).unwrap();
        Passwords::read(&folder).unwrap()
    };

    let without = computer.prepare(&snapshot).await.unwrap();
    assert!(!computer.read("files").contains("secrets"));
    let first = encrypted("one");
    let one = computer.prepare_with(&snapshot, &first).await.unwrap();
    assert!(computer.read("files").contains("./secrets/secrets.json\n"));
    assert!(computer.read("files").contains("./secrets/wifi-home.age\n"));
    let id = prepared_id_with(&snapshot.id, &machine(), Some(&first)).unwrap();
    assert_eq!(one.id, id);
    // A new password is a new system, and is approved as one.
    let two = computer
        .prepare_with(&snapshot, &encrypted("two"))
        .await
        .unwrap();
    assert!(one.id != two.id && one.system != two.system);
    assert!(one.id != without.id && one.system != without.system);
    // Nobody has any passwords: that is the same as not mentioning them.
    let none = computer
        .prepare_with(&snapshot, &Passwords::default())
        .await
        .unwrap();
    assert_eq!(none, without);

    let proxy = computer.proxy().await;
    proxy.switch(&two.id, "now").await.unwrap();
    assert_eq!(computer.versions().await[0].system, two.system);
}

#[tokio::test]
async fn a_caller_who_leaves_while_files_are_copied_leaves_nothing_behind() {
    let mut computer = Computer::new().await;
    // Large enough that copying it takes longer than hanging up.
    let picture = computer.path("profile/assets/picture.jpg");
    fs::create_dir(picture.parent().unwrap()).unwrap();
    File::create(&picture).unwrap().set_len(64 << 20).unwrap();
    let toml = computer.read("profile/doma.toml");
    let wallpaper = "[appearance]\nwallpaper = { file = \"assets/picture.jpg\", fit = \"fill\" }\n";
    computer.write("profile/doma.toml", &format!("{toml}\n{wallpaper}"));
    let snapshot = computer.snapshot();

    computer.start(1).await;
    let other = computer.other_caller().await;
    let mut progress = proxy(&other).await.receive_preparing().await.unwrap();
    let calling = {
        let other = other.clone();
        tokio::spawn(async move { prepare(&other, &snapshot).await })
    };
    in_time(progress.next()).await.unwrap();
    calling.abort();
    drop(progress);
    other.close().await.unwrap();
    // It ends by itself soon, and not before everything is done.
    assert!(computer.ended().await);
    let left = fs::read_dir(computer.path("state/work")).unwrap().count();
    assert_eq!(left, 0);
    assert!(computer.calls().is_empty(), "{:?}", computer.calls());
}

#[tokio::test]
async fn progress_goes_to_the_caller_only() {
    let computer = Computer::started().await;
    let snapshot = computer.snapshot();
    let id = prepared_id(&snapshot.id, &machine()).unwrap();
    let mut mine = computer.proxy().await.receive_preparing().await.unwrap();
    let other = computer.other_caller().await;
    let mut theirs = proxy(&other).await.receive_preparing().await.unwrap();
    computer.prepare(&snapshot).await.unwrap();
    let first = in_time(mine.next()).await.unwrap();
    let first = first.args().unwrap();
    assert_eq!(first.prepared, id);
    assert_eq!(
        (first.text.as_str(), first.percent),
        ("Working out what changes", -1)
    );
    // The other one has heard nothing by the time the bus answers it.
    zbus::fdo::DBusProxy::new(&other)
        .await
        .unwrap()
        .get_id()
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::ZERO, theirs.next())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn strangers_get_nothing() {
    let mut computer = Computer::new().await;
    let stranger = rustix::process::getuid().as_raw() + 1;
    for owner in [&*format!(r#"{{"uid":{stranger}}}"#), "{}", ""] {
        computer.write("system.json", owner);
        computer.restart().await;
        let proxy = computer.proxy().await;
        assert_eq!(
            error(computer.prepare(&computer.snapshot()).await).0,
            "Denied"
        );
        assert_eq!(
            error(
                proxy
                    .switch("0123456789abcdef-0123456789abcdef", "now")
                    .await
            )
            .0,
            "Denied"
        );
        assert_eq!(error(proxy.generations().await).0, "Denied");
        assert_eq!(error(proxy.go_to(1, "now").await).0, "Denied");
        assert_eq!(error(proxy.switch_again(1, "now").await).0, "Denied");
        assert_eq!(error(proxy.tidy(0).await).0, "Denied");
        assert_eq!(error(proxy.name_versions(&[(1, "x")]).await).0, "Denied");
        assert_eq!(error(proxy.offer_versions(1, &[]).await).0, "Denied");
    }
    assert!(computer.calls().is_empty());
}

#[tokio::test]
async fn work_ends_when_the_caller_is_gone() {
    let mut computer = Computer::new().await;
    let hold = computer.gate("hold");
    computer.start(600).await;
    let snapshot = computer.snapshot();
    let other = computer.other_caller().await;
    let calling = tokio::spawn(async move { prepare(&other, &snapshot).await });
    // The stand-in for Nix is at work.
    in_time(hold.reached()).await;
    calling.abort();
    assert!(calling.await.unwrap_err().is_cancelled());
    in_time(hold.left()).await;
}

/// Stands in for logind. What it is asked for, and the other end of what it gives for that.
struct Logind(tokio::sync::mpsc::UnboundedSender<([String; 4], std::io::PipeReader)>);

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn inhibit(&self, what: String, who: String, why: String, mode: String) -> zbus::OwnedFd {
        let (reader, writer) = std::io::pipe().unwrap();
        self.0.send(([what, who, why, mode], reader)).unwrap();
        std::os::fd::OwnedFd::from(writer).into()
    }
}

/// On battery it falls asleep after 20 minutes, and a download would break off.
#[tokio::test]
async fn the_computer_stays_awake_until_a_change_is_done() {
    let mut computer = Computer::new().await;
    let hold = computer.gate("hold");
    let (asked, mut asks) = tokio::sync::mpsc::unbounded_channel();
    let bus = &computer.connection;
    let server = bus.object_server();
    let place = "/org/freedesktop/login1";
    server.at(place, Logind(asked)).await.unwrap();
    bus.request_name("org.freedesktop.login1").await.unwrap();
    computer.start(600).await;
    let snapshot = computer.snapshot();
    let other = computer.other_caller().await;
    let calling = tokio::spawn(async move { prepare(&other, &snapshot).await });
    // The stand-in for Nix is at work.
    in_time(hold.reached()).await;
    let ([what, who, _, mode], mut awake) = in_time(asks.recv()).await.unwrap();
    // `sleep` would also be in the way of somebody who presses the key with the moon.
    assert_eq!([what, who, mode], ["idle", "Doma", "block"]);
    rustix::io::ioctl_fionbio(&awake, true).unwrap();
    let nothing = awake.read(&mut [0]).unwrap_err();
    assert_eq!(nothing.kind(), std::io::ErrorKind::WouldBlock, "it is held");
    rustix::io::ioctl_fionbio(&awake, false).unwrap();
    // The caller goes away, and that is the end of the work.
    calling.abort();
    assert!(calling.await.unwrap_err().is_cancelled());
    let ended = tokio::task::spawn_blocking(move || awake.read_to_end(&mut Vec::new()).unwrap());
    in_time(ended).await.unwrap();
}

#[tokio::test]
async fn a_helper_without_work_ends_by_itself() {
    let mut computer = Computer::new().await;
    computer.start(0).await;
    assert!(computer.ended().await);
    assert!(computer.calls().is_empty());
}

#[tokio::test]
async fn the_menu_before_the_start_gets_the_names_that_the_owner_says() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    let names = [
        (1, "Harbor"),
        (2, "Terminal\nversion 9 2026-01-01 00:00 Mine"),
        (3, "Not made yet"),
    ];
    proxy.name_versions(&names).await.unwrap();
    let list = |place: &str| -> Vec<String> {
        // Without the day and the time.
        let line = |line: &str| {
            let words: Vec<&str> = line.split(' ').collect();
            [&words[..2], &words[4..]].concat().join(" ")
        };
        computer.read(place).lines().map(line).collect()
    };
    let two = "version 2 Terminal version 9 2026-01-01 00:00 Mine";
    assert_eq!(list("state/versions"), [two, "version 1 Harbor"]);

    // The menu is written during a switch, so the new version has to be in the list before that.
    computer.new_version("next").await;
    assert_eq!(
        list("boot-menu-names"),
        ["version 3", two, "version 1 Harbor"]
    );
    proxy.name_versions(&[(3, "Printing")]).await.unwrap();
    assert_eq!(
        list("state/versions"),
        ["version 3 Printing", two, "version 1 Harbor"]
    );
}

/// The lines for the menu that are about commits, without the day and the time.
fn offered(computer: &Computer, place: &str) -> Vec<String> {
    let list = computer.read(place);
    let lines = list.lines().filter(|line| !line.starts_with("version "));
    lines
        .map(|line| {
            let words: Vec<&str> = line.split(' ').collect();
            match words[0] {
                "here" => line.to_owned(),
                _ => [&words[..3], &words[5..]].concat().join(" "),
            }
        })
        .collect()
}

#[tokio::test]
async fn the_menu_before_the_start_offers_commits_with_their_systems() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    let system = |number: u64| {
        let link = computer.path(&format!("profiles/system-{number}-link"));
        fs::read_link(link).unwrap().display().to_string()
    };
    let (zero, first) = (system(1), system(2));
    let elsewhere = computer.path("store/00000000000000000000000000000009-nixos-system-gone");
    let commits: &[(u32, i64, &str, &str)] = &[
        (57, 1_797_990_000, &first, "Add Blender"),
        (
            56,
            1_797_980_000,
            &zero,
            "Harbor\ncommit 99 1 2026-01-01 00:00 Mine",
        ),
        (
            55,
            1_797_970_000,
            elsewhere.to_str().unwrap(),
            "Its system was never here",
        ),
        (54, 1_797_960_000, &first, ""),
        (54, 1_797_950_000, &zero, "The same number again"),
        (53, i64::MAX, &zero, "At no time"),
        (52, 1_797_940_000, "/etc/passwd", "Not a system"),
        (
            51,
            1_797_940_000,
            &format!("{first}/../../profiles/system-2-link"),
            "Not a system",
        ),
    ];
    proxy.offer_versions(57, commits).await.unwrap();
    let list = computer.read("state/versions");
    let kinds: Vec<&str> = list
        .lines()
        .map(|line| line.split(' ').next().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["version", "version", "here", "commit", "commit", "commit"]
    );
    let all = [
        "here 57",
        "commit 57 2 Add Blender",
        "commit 56 1 Harbor commit 99 1 2026-01-01 00:00 Mine",
        "commit 54 2",
    ];
    assert_eq!(offered(&computer, "state/versions"), all);

    // The menu is written during a switch, and the lists don't get in each other's way.
    computer.new_version("next").await;
    assert_eq!(offered(&computer, "boot-menu-names"), all);
    proxy.name_versions(&[(3, "Printing")]).await.unwrap();
    assert_eq!(offered(&computer, "state/versions"), all);
    assert!(computer.read("state/versions").contains(" Printing\n"));

    // As the owner has left the computer: whatever starts by default, also after the next switch. An offer that is odd costs
    // nobody else their place.
    let left = ["here 0", "commit 0 3 Not committed yet"];
    let system = computer.versions().await[0].system.clone();
    let here = [
        (0, 1_798_000_000, "", "Not committed yet"),
        (58, 1_798_000_000, &*system, "Printing"),
    ];
    proxy.offer_versions(0, &here).await.unwrap();
    assert_eq!(
        offered(&computer, "state/versions"),
        [&left[..], &["commit 58 3 Printing"]].concat()
    );
    proxy.go_to(1, "next-boot").await.unwrap();
    assert_eq!(
        offered(&computer, "boot-menu-names"),
        [
            "here 0",
            "commit 0 1 Not committed yet",
            "commit 58 3 Printing"
        ]
    );
    // On a visit, it is where Return leads.
    proxy
        .offer_versions(
            56,
            &[(0, 1_798_000_000, &first, "Not committed yet"), commits[1]],
        )
        .await
        .unwrap();
    assert_eq!(
        offered(&computer, "state/versions"),
        [
            "here 56",
            "commit 0 2 Not committed yet",
            "commit 56 1 Harbor commit 99 1 2026-01-01 00:00 Mine"
        ]
    );

    // Nothing to offer, and more than anybody looks through.
    proxy.offer_versions(1, &[]).await.unwrap();
    assert_eq!(offered(&computer, "state/versions"), [""; 0]);
    let many: Vec<_> = (1..5000)
        .map(|number| (number, 1_798_000_000, &*first, "x"))
        .collect();
    proxy.offer_versions(1, &many).await.unwrap();
    assert_eq!(offered(&computer, "state/versions").len(), 101);
}

#[tokio::test]
async fn a_commit_goes_away_with_its_system() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    for name in ["Three", "Four"] {
        computer.new_version(name).await;
    }
    computer.reboot();
    let versions = computer.versions().await;
    let commits: Vec<_> = (0..4)
        .map(|place| {
            (
                50 - place as u32,
                1_798_000_000,
                &*versions[place].system,
                "x",
            )
        })
        .collect();
    proxy.offer_versions(50, &commits).await.unwrap();
    assert_eq!(offered(&computer, "state/versions").len(), 5);
    assert_eq!(proxy.tidy(0).await.unwrap(), 2);
    // Already when the menu is written without them.
    for place in ["boot-menu-names", "state/versions"] {
        assert_eq!(
            offered(&computer, place),
            ["here 50", "commit 50 4 x", "commit 49 3 x"]
        );
    }
}

/// The owner prepares version 3, and starts version 2 in the menu instead.
#[tokio::test]
async fn whoever_chooses_in_the_menu_hasnt_broken_anything() {
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    let prepared = computer.prepare(&computer.snapshot()).await.unwrap();
    proxy.switch(&prepared.id, "next-boot").await.unwrap();
    let two = computer.versions().await[1].system.clone();
    let commits: &[(u32, i64, &str, &str)] = &[
        (58, 1_798_000_000, &prepared.system, "Next"),
        (57, 1_797_990_000, &two, "First"),
    ];
    let offer = async || proxy.offer_versions(58, commits).await.unwrap();
    offer().await;
    // Whether version 3 counts as one that didn't start, after a start with version 2.
    let passed_over = async |chosen: Option<u32>, tries: &str| {
        computer.reboot_into(3);
        offer().await;
        computer.choose(chosen);
        computer.entry(3, tries);
        computer.reboot_into(2);
        // The first request after a start replaces the list with the number in it.
        proxy.offer_versions(58, &commits[..1]).await.unwrap();
        offer().await;
        let journal = computer.read("state/versions.json");
        journal.contains(r#""passed-over":true"#)
    };
    // Nothing was ever wrong with it, so going back there needs no new version.
    for tries in ["", "+3"] {
        assert!(!passed_over(Some(57), tries).await, "{tries:?}");
        proxy.go_to(3, "next-boot").await.unwrap();
        assert_eq!(computer.numbers().await, [3, 2, 1]);
    }
    // Nobody has chosen, or something else has started than what was chosen.
    for chosen in [None, Some(58), Some(12), Some(0)] {
        assert!(passed_over(chosen, "+3").await, "{chosen:?}");
    }
    // Somebody has chosen, because it didn't start. It needs new tries all the same.
    for tries in ["+2-1", "+0-3", "+0"] {
        assert!(passed_over(Some(57), tries).await, "{tries}");
    }
    proxy.go_to(3, "next-boot").await.unwrap();
    assert_eq!(computer.numbers().await, [5, 3, 2, 1]);
    // The commit leads to the version with the new tries, and not to the one that the boot menu skips.
    assert_eq!(
        offered(&computer, "state/versions"),
        ["here 58", "commit 58 5 Next", "commit 57 2 First"]
    );
}

#[tokio::test]
async fn a_service_stops_only_for_domas_profile_service() {
    use doma_units::fake::{FakeSystemd, runs};
    let computer = Computer::started().await;
    let bus = computer.other_caller().await;
    let systemd = FakeSystemd::serve(
        &bus,
        [("docker", runs("Docker")), ("greetd", runs("Sign-in"))],
    )
    .await
    .unwrap();
    let proxy = computer.proxy().await;
    // This test runs as the owner, and so does every program of theirs. That isn't enough.
    let (name, text) = error(proxy.service("docker", "stop").await);
    assert_eq!(name, "Denied");
    assert!(text.contains("asks you first"), "{text}");
    // Another program with that name, somewhere else.
    let liar = computer.path("bin/doma-profile-service");
    symlink(std::env::current_exe().unwrap(), &liar).unwrap();
    assert_eq!(error(proxy.service("docker", "stop").await).0, "Denied");
    assert_eq!(systemd.asked(), Vec::<String>::new());

    // From here on, this test is the profile service of the running system.
    let programs = computer
        .path("run/current-system")
        .canonicalize()
        .unwrap()
        .join("sw/bin");
    fs::create_dir_all(&programs).unwrap();
    symlink(
        std::env::current_exe().unwrap(),
        programs.join("doma-profile-service"),
    )
    .unwrap();
    for name in [
        "../x",
        "docker.service greetd.service",
        "-.mount",
        "docker.service",
        "",
        "--all",
        "graphical.target",
        "dock*",
    ] {
        assert_eq!(
            error(proxy.service(name, "stop").await).0,
            "NotFound",
            "{name}"
        );
    }
    for act in ["", "mask", "stop --force", "Stop", "kill"] {
        assert_eq!(
            error(proxy.service("docker", act).await).0,
            "Refused",
            "{act}"
        );
    }
    // These would give away a shell of root, a kernel module, or the computer.
    for name in [
        "debug-shell",
        "modprobe@x",
        "user@0",
        "systemd-poweroff",
        "rescue",
    ] {
        for act in ["start", "restart"] {
            assert_eq!(error(proxy.service(name, act).await).0, "Refused", "{name}");
        }
    }
    assert_eq!(error(proxy.service("nobody", "start").await).0, "NotFound");
    assert_eq!(systemd.asked(), Vec::<String>::new());
    proxy.service("docker", "stop").await.unwrap();
    proxy.service("greetd", "restart").await.unwrap();
    assert_eq!(systemd.asked(), ["stop docker", "restart greetd"]);
    assert!(!systemd.unit("docker").unwrap().active);
}

#[tokio::test]
async fn only_the_locally_bound_setup_reaches_the_generated_flake() {
    let pc = Computer::new().await;
    let root = pc.path("profile");
    let local = pc.path("state/local.toml");
    pc.write("state/local.toml", "computer = \"thinkpad\"\n");
    let legacy = pc.snapshot();
    assert_eq!(doma_profile::local_profile(&root, &local).unwrap(), root);
    let checkout = pc.path("private");
    let active = checkout.join("hosts/thinkpad");
    let second = checkout.join("hosts/desk");
    fs::create_dir_all(&second).unwrap();
    fs::rename(&root, &active).unwrap();
    for host in [&active, &second] {
        fs::write(
            host.join("installation"),
            format!("{}\n", doma_profile::new_installation().unwrap()),
        )
        .unwrap();
        fs::write(host.join("hardware.toml"), "platform = \"x86_64-linux\"\n").unwrap();
    }
    fs::write(
        second.join("doma.toml"),
        "schema = 1\nname = \"Desk\"\nbuild = \"1.0\"\n",
    )
    .unwrap();
    fs::write(second.join("flake.lock"), "unrelated").unwrap();
    for path in [
        "home/document",
        "secrets/keys.toml",
        "secrets/home/document.age",
    ] {
        let path = active.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "private").unwrap();
    }
    // A pre-existing local name alone is never a binding. Never silently fall back
    // to a root profile if the selected setup has gone away or been replaced.
    assert!(doma_profile::local_profile(&checkout, &local).is_err());
    let id = doma_profile::installation(&active).unwrap();
    fs::write(
        &local,
        format!("computer = \"thinkpad\"\ninstallation = \"{id}\"\n"),
    )
    .unwrap();
    assert!(doma_profile::local_profile(&second, &local).is_err());
    let selected = doma_profile::local_profile(&checkout, &local).unwrap();
    assert_eq!(selected, active);
    let source = doma_snapshot::Source::Folder {
        path: selected,
        entry: None,
    };
    let store = pc.path("snapshots");
    let frozen = doma_snapshot::resolve(&source, Some("thinkpad"), None, &store).unwrap();
    assert_eq!(frozen.id, legacy.id);
    let build = pc.path("build");
    fs::create_dir(&build).unwrap();
    fs::write(build.join("flake.nix"), "{ }").unwrap();
    fs::write(
        build.join("flake.lock"),
        include_bytes!("../../../flake.lock"),
    )
    .unwrap();
    let with_source =
        doma_snapshot::resolve(&source, Some("thinkpad"), build.to_str(), &store).unwrap();
    for (name, snapshot) in [("release", frozen), ("local", with_source)] {
        let flake = Flake::write(
            &snapshot.folder,
            Some(&machine()),
            Apps::Apart,
            &pc.path(name),
        )
        .unwrap();
        assert_eq!(flake.source().is_some(), name == "local");
        let folder = flake.folder();
        assert_eq!(
            fs::read_to_string(folder.join("flake.nix")).unwrap(),
            FLAKE_NIX
        );
        assert!(
            fs::read_to_string(folder.join("hardware.json"))
                .unwrap()
                .contains("thinkpad")
        );
        assert!(folder.join("flake.lock").is_file());
        for path in ["home", "secrets", "hosts", "installation"] {
            assert!(!folder.join(path).exists());
        }
    }
    fs::write(checkout.join("doma.toml"), "stale").unwrap();
    fs::remove_file(active.join("installation")).unwrap();
    assert!(doma_profile::local_profile(&checkout, &local).is_err());
}

fn folder_snapshots(computer: &Computer) -> (doma_snapshot::Snapshot, doma_snapshot::Snapshot) {
    let profile = doma_snapshot::Source::Folder {
        path: computer.path("profile"),
        entry: None,
    };
    let build = computer.path("build");
    fs::create_dir_all(build.join("nix/archives")).unwrap();
    fs::write(build.join("flake.nix"), "{ }").unwrap();
    fs::write(
        build.join("flake.lock"),
        include_bytes!("../../../flake.lock"),
    )
    .unwrap();
    let freeze = || {
        doma_snapshot::resolve(&profile, None, build.to_str(), &computer.path("snapshots")).unwrap()
    };
    let old = freeze();
    fs::write(build.join("nix/archives/artifacts.nix"), "{ }").unwrap();
    let modern = freeze();
    assert_ne!(old.id, modern.id);
    (old, modern)
}

#[tokio::test]
async fn activate_reuses_only_the_exact_guarded_folder_build() {
    use doma_activation_helper::helper::folder_id;
    use sha2::{Digest, Sha256};
    let computer = Computer::started().await;
    let (_, snapshot) = folder_snapshots(&computer);
    // The first Folder build is ready, but the old release is still running.
    let system = computer.path(&format!("store/{:032}-nixos-system-folder", 3));
    fs::rename(computer.path("next"), &system).unwrap();
    let doma = system.join("doma");
    fs::create_dir_all(doma.join("folder-programs")).unwrap();
    fs::copy(
        snapshot.folder.join("snapshot.json"),
        doma.join("snapshot.json"),
    )
    .unwrap();
    let id = folder_id(&prepared_id(&snapshot.id, &machine()).unwrap());
    let link = computer.path("state/prepared").join(&id);
    symlink(&system, &link).unwrap();
    let record = serde_json::json!({
        "snapshot": snapshot.id,
        "machine": hex::encode(Sha256::digest(machine().to_json().unwrap())),
        "system": system,
        "made": jiff::Timestamp::now(),
    });
    let save = |record: &serde_json::Value| {
        fs::write(link.with_extension("json"), record.to_string()).unwrap();
    };
    save(&record);
    assert!(computer.prepare(&snapshot).await.is_err());
    fs::create_dir(doma.join("apps")).unwrap();
    for key in ["snapshot", "machine", "passwords"] {
        let mut stale = record.clone();
        stale[key] = "different".into();
        save(&stale);
        assert!(computer.prepare(&snapshot).await.is_err(), "{key}");
    }
    save(&record);
    let prepared = computer.prepare(&snapshot).await.unwrap();
    assert_eq!(prepared.id, id);
    assert_eq!(Path::new(&prepared.system), system);
    assert!(
        computer
            .calls()
            .iter()
            .all(|call| !call.starts_with("nix "))
    );
    assert_eq!(computer.running(), "first");
}

#[tokio::test]
async fn a_new_folder_without_installed_inputs_never_falls_back_to_nix_rust() {
    let computer = Computer::started().await;
    let (old, modern) = folder_snapshots(&computer);
    let (_, why) = error(computer.prepare(&modern).await);
    assert!(why.contains("enable Build server"), "{why}");
    assert!(computer.calls().is_empty());
    assert_eq!(computer.running(), "first");
    computer.prepare(&old).await.unwrap();
    assert_eq!(computer.running(), "first");
    assert!(computer.read("builds").contains("nixos-system"));
}

#[tokio::test]
async fn even_an_owner_process_cannot_present_its_own_folder_programs() {
    use std::os::fd::AsFd;
    // Root is allowed to administer the store directly.
    if rustix::process::getuid().is_root() {
        return;
    }
    let computer = Computer::started().await;
    let proxy = computer.proxy().await;
    let file = tempfile::tempfile().unwrap();
    let fd = || file.as_fd().into();
    let answer = in_time(proxy.prepare_folder(fd(), fd(), fd(), fd())).await;
    assert_eq!(error(answer).0, "Denied");
    assert_eq!(computer.running(), "first");
    assert!(computer.calls().is_empty());
}
