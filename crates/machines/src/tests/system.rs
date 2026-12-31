//! The system around Doma's programs, in one start: signing in with the real PAM, who may do what, and what a session finds.
//! What stays after a restart is in `kept.rs`, and a new password in `password.rs`.

use doma_machines::*;

/// What amber's own shell says to this.
fn as_her(command: &str) -> String {
    format!("runuser -u amber -- bash -c {}", quote(command))
}

fn nothing_failed() {
    let failed = machine().succeed("systemctl --failed --no-legend --plain");
    assert_eq!(failed, "", "these have failed");
}

pub fn test() {
    machine().start();
    machine().wait_for_unit("multi-user.target");
    nothing_failed();

    subtest("Both helpers answer, and refuse everyone but the owner");
    for (name, method) in [("Folders", "List"), ("Activation", "Generations")] {
        let call =
            format!("busctl --system call os.doma.{name} /os/doma/{name} os.doma.{name}1 {method}");
        machine().succeed(as_her(&call));
        let said = machine().fail(format!("runuser -u nobody -- {call} 2>&1"));
        assert!(said.contains("amber") || said.contains("owner"), "{said}");
    }

    subtest("Previous roots are nobody's business, and nothing in them can be run or changed");
    machine().fail(as_her("ls /run/doma"));
    let options = machine().succeed(format!("findmnt -no OPTIONS {OLD_ROOTS}"));
    for option in ["ro", "nosuid", "nodev", "noexec"] {
        let has = options.trim().split(',').any(|one| one == option);
        assert!(has, "{option} is missing: {options}");
    }
    let owners = machine().succeed(format!(
        "stat -c %U:%a /nix /persistent {OLD_ROOTS} /persistent/doma /persistent/home"
    ));
    let owners: Vec<&str> = owners.split_whitespace().collect();
    assert_eq!(owners, ["root:755"; 5]);

    subtest("systemd makes no subvolumes inside the root, which could then not be erased");
    assert_eq!(machine().succeed("btrfs subvolume list -o /"), "");

    subtest("Only the owner reads the passwords of networks, and only as root");
    let password = machine()
        .succeed(r"nmcli -s -g 802-11-wireless-security.psk connection show 'Home; sweet \ home'");
    let password = password.trim_end_matches('\n').replace(r"\\", r"\");
    assert_eq!(password, fact("wifi"));
    let names = machine().succeed("nmcli -e no -g NAME connection show");
    let names: Vec<&str> = names.lines().collect();
    assert!(
        names.contains(&"Café") && !names.contains(&"Office"),
        "{names:?}"
    );
    machine().fail(as_her(
        "cat /run/NetworkManager/system-connections/doma-1.nmconnection",
    ));
    machine().fail(as_her("cat /run/agenix/home"));

    subtest("The owner signs in with the password from persistent storage");
    sign_in_at_the_terminal("amber");
    machine().wait_until_succeeds_within(
        r#"loginctl list-sessions --json=short | jq -e 'any(.user == "amber" and .seat == "seat0")'"#,
        SOON,
    );

    subtest("Nothing asks her for a password after that, and nobody else has her rights");
    machine().succeed(as_her("sudo -n true"));
    machine().succeed(as_her(
        "pkcheck --action-id org.freedesktop.login1.reboot --process $$",
    ));
    machine().fail("runuser -u nobody -- sudo -n true");

    subtest("The lock screen can tell the right password from a wrong one");
    assert_eq!(check_password("amber"), (0, "granted".into()));
    let (status, said) = check_password("ember");
    assert!(status != 0 && said == "denied", "{status}: {said}");

    subtest("Asking for the profile starts its service, through the bus and systemd");
    let answer = machine().succeed(as_owner(
        "busctl --user call os.doma.Profile /os/doma/Profile os.doma.Profile1 Setup 2>&1 || true",
    ));
    // There is no profile yet, and the service says so itself.
    assert!(answer.contains("profile"), "{answer}");
    machine().succeed(as_owner(
        "systemctl --user is-active doma-profile-service.service",
    ));
    nothing_failed();
}
