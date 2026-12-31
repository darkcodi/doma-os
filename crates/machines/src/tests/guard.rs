//! Programs that want to be root (docs/SECURITY.md, "Becoming root"), with the real `sudo`, polkit and desktop: what the owner types in Terminal
//! runs at once, what a program wants waits for a click, and without the guard the owner still gets root.
//!
//! `guard_attacks.rs` has programs that try to get around it. Every other way to call `sudo`, what is allowed for a while, a changed `~/.bashrc`
//! and a guard that is stuck are in `services/guard/tests/real_sudo.rs` and `service.rs`.

use doma_machines::agent::*;
use doma_machines::*;

/// Types a line into Terminal, and waits until the shell has done it. Returns what it printed, and the code at its end.
fn types(command: &str) -> (i32, String) {
    machine().succeed("rm -f /home/amber/typed*");
    machine().send_chars(format!("{command} >~/typed 2>&1; echo $? >~/typed-code\n"));
    let code = machine().wait_until_succeeds_within("grep . /home/amber/typed-code", SOON);
    let said = machine().succeed("cat /home/amber/typed");
    (code.trim().parse().expect("a code"), said)
}

/// The newest line of the log: the program, what it did, who it was, and the answer.
fn last() -> Value {
    let said = in_session(
        "busctl --json=short call os.doma.Guard /os/doma/Guard os.doma.Guard1 Log s root",
    );
    json(text(&json(&said)["data"][0]))[0].take()
}

pub fn test() {
    machine().start();
    sign_in();
    // It opens by itself on a computer without a profile, and would take the keyboard.
    wait_for_window("welcome");
    // It goes on in the background, and the shell takes the next line.
    agent_starts("claude -c '. /etc/agent' &");

    subtest("What the owner types runs at once");
    assert_eq!(types("sudo id -u"), (0, "0\n".into()));
    let line = last();
    assert_eq!(line["program"], "id");
    assert_eq!(
        (&line["answer"], &line["by"]["is-owner"]),
        (&json!("typed"), &json!(true))
    );
    for command in ["systemctl restart sample", "run0 true"] {
        assert_eq!(types(command).0, 0, "{command}");
        assert!(!is_asked(), "{command}");
        assert_eq!(last()["answer"], "typed", "{command}");
    }

    subtest("A program has to wait for a click, with sudo and with polkit");
    agent_begins("sudo id -u");
    is_asked_soon();
    photo("01-root");
    answers("ret");
    let (code, said) = agent_says();
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("Doma asks the owner") && said.ends_with("0\n"),
        "{said}"
    );
    let line = last();
    assert_eq!(line["answer"], "once");
    assert_ne!(line["by"]["is-owner"], true, "{line}");
    agent_begins("sudo id -u");
    answers("esc");
    let (code, said) = agent_says();
    assert!(code == 1 && said.contains("The owner said no"), "{said}");
    agent_begins("systemctl restart sample");
    answers("ret");
    assert_eq!(agent_says().0, 0);
    agent_begins("run0 --pipe id -u");
    answers("esc");
    let (code, said) = agent_says();
    assert!(code != 0 && !said.lines().any(|line| line == "0"), "{said}");

    subtest("In Doma's own windows, the click is the answer");
    in_session(
        "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass services 0 ''",
    );
    click("services", id("services.row.sample"));
    click("services", id("services.stop"));
    machine()
        .wait_until_succeeds_within("systemctl show -P ActiveState sample | grep inactive", SOON);
    assert!(!is_asked(), "Services has the owner's click");
    close("services", id("services.row.sample"));

    subtest("Without the guard, the owner still gets root, and a program doesn't");
    machine().succeed("systemctl stop doma-guard-service");
    bring(&["terminal"]);
    assert_eq!(types("sudo id -u"), (0, "0\n".into()));
    let (code, said) = agent("sudo id -u");
    assert!(code == 1 && said.contains("guard doesn't answer"), "{said}");
}
