//! docs/SECURITY.md, "How it works": passwords for services are decrypted by agenix, with the ordinary `age` program.

mod common;

use common::*;
use doma_secrets::{AGENIX_LIST, For, ForAgenix, RecoveryKey};
use std::path::Path;
use std::process::Command;

const KEY_AT_BOOT: &str = "/persistent/home/amber/.local/state/doma/key";

fn names(folder: &Path) -> Vec<String> {
    files(folder).into_keys().collect()
}

#[test]
fn nixos_gets_the_passwords_of_this_computer_and_a_list() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut nas = Computer::new("nas");
    desktop.let_in(&mut nas, &mut host);
    let secrets = &desktop.secrets;
    let put = |name: &str, content: &[u8], to: &For| {
        secrets.encrypt_password(name, content, to).unwrap();
    };
    put("wifi-home", b"correct horse", &For::All);
    put("vpn", b"shared", &For::All);
    put("vpn", b"mine", &only("desktop"));
    put("raid", b"not mine", &only("nas"));
    desktop.write("~/.aws/credentials", "a file, and none of NixOS's business");
    secrets
        .encrypt_file(&desktop.home(), "~/.aws/credentials", &For::All)
        .unwrap();
    // Somebody has put something here that would break the activation, or run in it.
    desktop.put("secrets/broken.age", b"nonsense");
    desktop.put("secrets/$(reboot).age", b"nonsense");

    let out = desktop.home().join("snapshot/secrets");
    let list = secrets.for_agenix(&out, Path::new(KEY_AT_BOOT)).unwrap();
    assert_eq!(list.identity, Path::new(KEY_AT_BOOT));
    assert_eq!(
        list.secrets.keys().collect::<Vec<_>>(),
        ["vpn", "wifi-home"]
    );
    assert_eq!(list.locked, ["broken"]);
    assert_eq!(names(&out), ["secrets.json", "vpn.age", "wifi-home.age"]);
    let open = |file: &str| {
        let bytes = std::fs::read(out.join(file)).unwrap();
        secrets.decrypt(file, &bytes).unwrap().to_vec()
    };
    assert_eq!(open(&list.secrets["vpn"]), b"mine", "its own one wins");
    assert_eq!(open(&list.secrets["wifi-home"]), b"correct horse");

    // The names that the module reads.
    let text = std::fs::read(out.join(AGENIX_LIST)).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&text).unwrap();
    assert_eq!(json["identity"], KEY_AT_BOOT);
    assert_eq!(json["secrets"]["vpn"], "vpn.age");
    assert_eq!(serde_json::from_slice::<ForAgenix>(&text).unwrap(), list);

    // Into the same folder again: what is gone goes there too.
    secrets.remove_password("vpn", &For::All).unwrap();
    secrets.remove_password("vpn", &only("desktop")).unwrap();
    secrets.for_agenix(&out, Path::new(KEY_AT_BOOT)).unwrap();
    assert_eq!(names(&out), ["secrets.json", "wifi-home.age"]);
}

#[test]
fn a_profile_without_secrets_builds_too() {
    let computer = Computer::new("desktop");
    let out = computer.home().join("out");
    let list = computer
        .secrets
        .for_agenix(&out, Path::new(KEY_AT_BOOT))
        .unwrap();
    assert!(list.secrets.is_empty() && list.locked.is_empty());
    assert_eq!(names(&out), ["secrets.json"]);
}

/// What agenix runs at activation, with the real program. `DOMA_AGE` names it, version 1.3 or newer.
#[test]
#[ignore = "needs the age program in DOMA_AGE"]
fn the_age_program_opens_everything() {
    let age = std::env::var_os("DOMA_AGE").expect("DOMA_AGE names the age program");
    let (desktop, recovery) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("wifi", b"correct horse", &For::All)
        .unwrap();
    desktop.write("~/large", vec![42; 1_000_000]);
    desktop
        .secrets
        .encrypt_file(&desktop.home(), "~/large", &For::All)
        .unwrap();
    // The words, written down and typed into another computer years later.
    let recovery = RecoveryKey::parse(&recovery.words()).unwrap();
    let written_down = desktop.home().join("recovery");
    std::fs::write(&written_down, recovery.text().as_bytes()).unwrap();
    for identity in [desktop.key(), written_down] {
        for (file, content) in [
            ("secrets/wifi.age", b"correct horse".to_vec()),
            ("secrets/home/large.age", vec![42; 1_000_000]),
        ] {
            let output = Command::new(&age)
                .arg("--decrypt")
                .arg("-i")
                .arg(&identity)
                .arg(desktop.repo().join(file))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.stdout == content);
        }
    }

    // And the other way round: what the program encrypts for this computer.
    let list = String::from_utf8(desktop.repository()[KEYS].clone()).unwrap();
    let keys: toml::Table = list.parse().unwrap();
    let key = keys["computers"]["desktop"]["key"].as_str().unwrap();
    desktop.write("~/plain", "by hand");
    let made = desktop.repo().join("secrets/by-hand.age");
    let status = Command::new(&age)
        .args(["--encrypt", "-r", key, "-o"])
        .arg(&made)
        .arg(desktop.home().join("plain"))
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(desktop.password("by-hand").unwrap(), b"by hand");
    // Nobody else could open it so far, which Doma notices and repairs.
    let renewed = desktop.secrets.refresh().unwrap().renewed;
    assert_eq!(renewed, ["secrets/by-hand.age"]);
}
