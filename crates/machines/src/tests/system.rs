//! The system around Doma's programs: signing in, system state on a clean root, and what a session can rely on. What happens
//! to kept folders and in a power cut is in `kept.rs`, `power_cut.rs` and `root_reset.rs`.

use doma_machines::*;

/// Amber's session, for a program that needs its bus.
const SESSION: &str = "runuser -u amber -- env XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus";

fn as_owner(command: &str) -> String {
    format!("runuser -u amber -- bash -c {}", quote(command))
}

fn nothing_failed() {
    let failed = machine().succeed("systemctl --failed --no-legend --plain");
    assert_eq!(failed, "", "these have failed");
}

/// What a command prints, without the space around it.
fn asked(command: &str) -> String {
    machine().succeed(command).trim().into()
}

/// Waits for a question on the console, and answers it.
fn answer(question: &str, answer: &str) {
    machine().wait_until_tty_matches(1, question);
    machine().send_chars(format!("{answer}\n"));
}

/// Amber's password is the same in the running system and in persistent storage.
fn password_is_stored() {
    machine().wait_until_succeeds(
        r#"test "$(cat /persistent/doma/accounts/amber.hash)" = "$(getent shadow amber | cut -d: -f2)""#,
    );
}

pub fn test() {
    machine().start();
    machine().wait_for_unit("multi-user.target");

    subtest("Every part of the system starts");
    nothing_failed();

    subtest("Doma's programs know what this system is");
    machine().succeed(
        r#"jq -e '.owner == "amber" and .uid == 1000 and .computer == "vm"' /etc/doma/system.json"#,
    );
    machine().succeed("jq -e '.schema == 1' /run/current-system/doma/setup.json");
    let release = machine().succeed("cat /etc/os-release");
    assert!(release.contains("Doma OS"), "{release}");

    subtest("Both helpers answer, and refuse everyone but the owner");
    for (name, method) in [("Folders", "List"), ("Activation", "Generations")] {
        let call =
            format!("busctl --system call os.doma.{name} /os/doma/{name} os.doma.{name}1 {method}");
        machine().succeed(as_owner(&call));
        let said = machine().fail(format!("runuser -u nobody -- {call} 2>&1"));
        assert!(said.contains("amber") || said.contains("owner"), "{said}");
    }

    subtest("Previous roots are nobody's business, and nothing in them can be run or changed");
    machine().fail(as_owner("ls /run/doma"));
    let options = asked("findmnt -no OPTIONS /run/doma/old-roots");
    for option in ["ro", "nosuid", "nodev", "noexec"] {
        assert!(options.split(',').any(|one| one == option), "{options}");
    }

    subtest("systemd makes no subvolumes inside the root, which could then not be erased");
    assert_eq!(machine().succeed("btrfs subvolume list -o /"), "");

    subtest("The greeter keeps no passwords of apps");
    let greeter = "systemctl --user --machine=greeter@.host is-active";
    machine().wait_until_succeeds(format!("{greeter} default.target"));
    machine().fail(format!("{greeter} oo7-daemon.service"));

    subtest("The owner signs in with the password from persistent storage");
    answer("login:", "amber");
    answer("Password:", "amber");
    machine().wait_until_succeeds(
        r#"loginctl list-sessions --json=short | jq -e 'any(.user == "amber" and .seat == "seat0")'"#,
    );

    subtest("Nothing asks for a password after that");
    machine().succeed(as_owner("sudo -n true"));
    machine().succeed(as_owner(
        "pkcheck --action-id org.freedesktop.login1.reboot --process $$",
    ));
    machine().fail("runuser -u nobody -- sudo -n true");

    subtest("What belongs to a session is there");
    let user = "runuser -u amber -- env XDG_RUNTIME_DIR=/run/user/1000 systemctl --user";
    machine().succeed(format!(
        "{user} cat doma-session.target doma-profile-service.service"
    ));
    machine().succeed(format!("{user} start pipewire.service"));

    subtest("There is a terminal without installing one");
    machine().succeed("test -x /run/current-system/sw/bin/doma-terminal");
    machine().succeed("test -e /run/current-system/sw/share/applications/terminal.desktop");

    subtest("Apps can store passwords, and signing in opens the place for them");
    machine().succeed(format!(
        "printf sesame | timeout 20 {SESSION} secret-tool store --label=Mail account mail"
    ));
    let look_up = format!("timeout 20 {SESSION} secret-tool lookup account mail");
    assert_eq!(machine().succeed(&look_up), "sesame");

    subtest("It also opens after the password has changed");
    // As its owner does it, in the terminal of the session.
    machine().send_chars("passwd; echo status $?\n");
    answer("(?i)current.*password:", "amber");
    answer("(?i)new password:", "correct horse battery");
    answer("(?i)retype.*password:", "correct horse battery");
    machine().wait_until_tty_matches(1, "status 0");
    password_is_stored();
    machine().succeed("loginctl terminate-user amber");
    machine().wait_until_fails("systemctl is-active user@1000.service");
    answer("login:", "amber");
    answer("Password:", "correct horse battery");
    machine().wait_until_succeeds_within("systemctl is-active user@1000.service", SOON);
    machine().wait_until_succeeds(format!(r#"test "$({look_up})" = sesame"#));

    subtest("Wi-Fi networks of the profile are known, with their passwords");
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
    machine().fail(as_owner(
        "cat /run/NetworkManager/system-connections/doma-1.nmconnection",
    ));
    machine().fail(as_owner("cat /run/agenix/home"));

    subtest("Nix waits for everybody else");
    machine().succeed("systemctl start nix-daemon.service");
    let policy = asked("chrt -p $(systemctl show -P MainPID nix-daemon.service)");
    assert!(policy.contains("SCHED_IDLE"), "{policy}");
    let limit = asked("systemctl show -P MemoryHigh nix-daemon.service");
    assert_ne!(limit, "infinity");

    subtest("A new password lasts");
    machine().succeed("echo 'amber:a new one' | chpasswd");
    password_is_stored();
    let owner = asked("stat -c %U:%a /persistent/doma/accounts/amber.hash");
    assert_eq!(owner, "root:600");
    let the_same = [
        "getent shadow amber | cut -d: -f2",
        "cat /etc/machine-id",
        "getent passwd | sort",
    ];
    let before = the_same.map(|command| machine().succeed(command));

    machine().succeed(
        "logger -t doma-test 'before the restart'; touch /etc/lost /lost; journalctl --sync",
    );
    machine().shutdown();
    machine().start();
    machine().wait_for_unit("multi-user.target");

    subtest("After a restart, the root is empty and the system is the same");
    machine().fail("ls /lost");
    machine().fail("ls /etc/lost");
    for (command, before) in the_same.iter().zip(before) {
        assert_eq!(machine().succeed(command), before, "{command}");
    }
    assert_eq!(asked("stat -c %U:%a /home/amber"), "amber:700");
    machine().succeed("journalctl -b -1 -t doma-test | grep -F 'before the restart'");
    nothing_failed();
}
