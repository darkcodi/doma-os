//! What all of Doma's programs find on a real system, and not only on a virtual screen: PAM for the lock screen, and a
//! message bus that starts them when somebody asks.

use doma_machines::*;

fn as_owner(command: &str) -> String {
    let environment =
        "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus";
    let command = quote(command);
    format!("runuser -u amber -- env {environment} bash -c {command}")
}

/// The result of the program behind the lock screen, and the last thing that it said.
fn check_password(password: &str) -> (i32, String) {
    let answer = quote(&json!({"answer": password}).to_string());
    let command = as_owner(&format!("echo {answer} | doma-check-password"));
    let (status, said) = machine().execute(&command);
    log(&said);
    let lines: Vec<Value> = said.lines().map(json).collect();
    let last = lines.last().expect("it said nothing");
    (status, text(&last["say"]).to_owned())
}

pub fn test() {
    machine().start();
    machine().wait_for_unit("multi-user.target");

    subtest("The lock screen can tell the right password from a wrong one");
    assert_eq!(check_password("amber"), (0, "granted".into()));
    let (status, said) = check_password("ember");
    assert!(status != 0 && said == "denied", "{status}: {said}");

    subtest("An app for a terminal opens in Doma's own, also if another one is there");
    machine().succeed("test -x /run/current-system/sw/bin/xdg-terminal-exec");
    let command = machine().succeed(as_owner("xdg-terminal-exec --print-cmd=' ' true"));
    assert!(command.contains("doma-terminal"), "{command}");

    machine().succeed("systemctl start user@1000.service");

    subtest("The bus knows every program that it has to start");
    let listed = machine().succeed(as_owner("busctl --user --activatable --json=short list"));
    let listed = list(&json(&listed));
    let names: BTreeSet<&str> = listed.iter().map(|entry| text(&entry["name"])).collect();
    for name in [
        "os.doma.Profile",
        "os.doma.Confirm",
        "org.freedesktop.Notifications",
        "org.freedesktop.impl.portal.desktop.doma",
    ] {
        assert!(names.contains(name), "{name}: {names:?}");
    }

    subtest("Asking for the profile starts its service, through systemd");
    let answer = machine().succeed(as_owner(
        "busctl --user call os.doma.Profile /os/doma/Profile os.doma.Profile1 Setup 2>&1 || true",
    ));
    // There is no profile yet, and the service says so itself.
    assert!(answer.contains("profile"), "{answer}");
    machine().succeed(as_owner(
        "systemctl --user is-active doma-profile-service.service",
    ));
    let limit = machine().succeed(as_owner(
        "systemctl --user show -P MemoryHigh doma-profile-service.service",
    ));
    assert_eq!(limit.trim(), (512 * 1024 * 1024).to_string());
}
