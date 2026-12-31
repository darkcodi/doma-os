//! What a computer does with a version that shows no greeter: the script of `doma-boot-failed` in `nix/modules/boot.nix`. One that
//! gives up too early leaves a black display, and one that never gives up starts the computer again and again.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// The script, as the unit has it, with the partition in this folder and a stand-in for systemd's answer.
fn script(folder: &Path) -> String {
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix/modules/boot.nix");
    let module = fs::read_to_string(module).unwrap();
    let unit = module.split_once("doma-boot-failed = {").unwrap().1;
    let script = unit.split_once("script = ''\n").unwrap().1;
    let script = script.split_once("\n    '';").unwrap().0;
    let folder = folder.display().to_string();
    let script = script
        .replace("${bless}", &format!("{folder}/bless"))
        .replace("${config.boot.loader.efi.efiSysMountPoint}", &folder);
    assert!(!script.contains("${"), "{script}");
    script
}

/// Whether it starts the computer again. `state` is what `systemd-bless-boot status` says, or nothing if that fails.
fn starts_again(state: &str, entries: &[&str]) -> bool {
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    let program = |name: &str, text: &str| {
        fs::write(at(name), format!("#!/bin/sh\n{text}\n")).unwrap();
        fs::set_permissions(at(name), fs::Permissions::from_mode(0o755)).unwrap();
    };
    program(
        "bless",
        &format!("[ \"$1\" = status ] && [ -n \"{state}\" ] && echo {state}"),
    );
    program("systemctl", "echo \"$@\" >> \"$(dirname \"$0\")/asked\"");
    fs::create_dir_all(at("loader/entries")).unwrap();
    for entry in entries {
        fs::write(at("loader/entries").join(entry), "").unwrap();
    }
    let path = std::env::var("PATH").unwrap();
    // As NixOS starts it.
    let done = Command::new("bash")
        .args(["-e", "-c", &script(folder.path())])
        .env("PATH", format!("{}:{path}", folder.path().display()))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&done.stdout);
    assert!(done.status.success(), "{state}: {said}");
    let asked = fs::read_to_string(at("asked")).unwrap_or_default();
    let again = asked == "--no-block reboot\n";
    assert!(again || asked.is_empty(), "{asked}");
    // The test of a whole computer waits for these words.
    let words = "The greeter didn't start with this version. Trying again";
    assert_eq!(said.contains(words), again, "{said}");
    again
}

#[test]
fn a_version_gives_way_as_long_as_there_is_somewhere_to_go() {
    let good = "nixos-a.conf";
    // Tries are left.
    assert!(starts_again("indeterminate", &["nixos-b+2-1.conf"]));
    assert!(starts_again("indeterminate", &[good, "nixos-b+1-2.conf"]));
    // The last one is over.
    assert!(starts_again("dirty", &[good, "nixos-b+0-3.conf"]));
    let untried = ["nixos-a+0-3.conf", "nixos-b+0-3.conf", "nixos-c+3.conf"];
    assert!(starts_again("dirty", &untried));
}

#[test]
fn a_computer_doesnt_start_again_forever() {
    let none = ["nixos-a+0-3.conf", "nixos-b+0-3.conf", "nixos-c+0.conf"];
    assert!(!starts_again("dirty", &none));
    // One that was good before has another trouble, which another start doesn't mend.
    for state in ["good", "clean", ""] {
        assert!(!starts_again(state, &["nixos-a.conf", "nixos-b.conf"]));
    }
}
