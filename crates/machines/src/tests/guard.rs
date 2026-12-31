//! Programs that want to be root (docs/SECURITY.md, "Becoming root"), with the real `sudo`, polkit and desktop.
//!
//! What the owner types in Terminal runs at once, and what a program wants waits for a click. The program is `agent` from
//! `nix/tests/guard.nix`, which the owner has started in Terminal, as they do with Claude Code.

use doma_machines::*;

const OPEN: &str = "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass";
const WINDOW: &str = "pgrep -u doma-question -x doma-question";

/// Types a line into Terminal, and waits until the shell has done it. Returns what it printed, and the code at its end.
fn types(command: &str) -> (i32, String) {
    machine().succeed("rm -f /home/amber/typed*");
    machine().send_chars(format!("{command} >~/typed 2>&1; echo $? >~/typed-code\n"));
    let code = machine().wait_until_succeeds_within("cat /home/amber/typed-code", SOON);
    let said = machine().succeed("cat /home/amber/typed");
    (code.trim().parse().expect("a code"), said)
}

/// Has the agent run something, and doesn't wait for the end.
fn agent_begins(command: &str) {
    machine().succeed("rm -f /home/amber/agent-code");
    machine().succeed(format!("echo {} > /home/amber/agent-in", quote(command)));
}

fn agent_says() -> (i32, String) {
    let code = machine().wait_until_succeeds_within("cat /home/amber/agent-code", SOON);
    let said = machine().succeed("cat /home/amber/agent-out");
    (code.trim().parse().expect("a code"), said)
}

/// The same, for something that nobody has to click for.
fn agent(command: &str) -> (i32, String) {
    agent_begins(command);
    let said = agent_says();
    assert!(!is_asked(), "nobody should be asked about: {command}");
    said
}

fn is_asked() -> bool {
    machine().execute(WINDOW).0 == 0
}

/// Waits for the window, and presses this key until it is gone. In the first moment, keys do nothing there, and each one that comes
/// too early makes that longer.
fn answers(key: &str, picture: Option<&str>) {
    machine().wait_until_succeeds_within(WINDOW, SOON);
    if let Some(picture) = picture {
        screen_settles();
        photo(picture);
    }
    let begin = Instant::now();
    while is_asked() {
        assert!(begin.elapsed() < SOON, "the window doesn't take {key}");
        std::thread::sleep(Duration::from_secs(2));
        if is_asked() {
            press(key);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Clicks on the second choice. This window tells nobody what is in it, so only the distance from its lower edge says where that is.
fn choose_the_second() {
    let window = wait_for_window("ask");
    let bounds = |side: &str| window["bounds"][side].as_f64().expect("a place");
    point((bounds("x") + 68.0, bounds("y") + bounds("height") - 58.0));
    button("left");
}

/// The newest line of the log: the program, what it did, who it was, and the answer.
fn last() -> Value {
    let said = in_session(
        "busctl --json=short call os.doma.Guard /os/doma/Guard os.doma.Guard1 Log s root",
    );
    json(text(&json(&said)["data"][0]))[0].take()
}

fn allowed() -> Vec<Value> {
    let said =
        in_session("busctl --json=short call os.doma.Guard /os/doma/Guard os.doma.Guard1 Allowed");
    list(&json(text(&json(&said)["data"][0])))
}

pub fn test() {
    machine().start();
    sign_in();
    // It opens by itself on a computer without a profile, and would take the keyboard.
    wait_for_window("welcome");
    // With the owner's shortcut. In one that a program opens, nothing counts as typed.
    press("meta_l-t");
    wait_for_window("terminal");
    screen_settles();
    // It goes on in the background, and the shell takes the next line.
    machine().send_chars("agent &\n");
    machine().wait_until_succeeds_within("test -p /home/amber/agent-in", SOON);

    subtest("What the owner types runs at once");
    assert_eq!(types("sudo id -u"), (0, "0\n".into()));
    let line = last();
    assert_eq!(line["program"], "id");
    assert_eq!(
        (&line["answer"], &line["by"]["is-owner"]),
        (&json!("typed"), &json!(true))
    );
    for command in [
        "sudo -n true",
        "sudo -s true",
        "sudo -i true",
        "sudo -u nobody true",
        "yes | sudo tee /dev/null | head -1",
        "systemctl restart sample",
        "run0 true",
    ] {
        assert_eq!(types(command).0, 0, "{command}");
        assert!(!is_asked(), "{command}");
        assert_eq!(last()["answer"], "typed", "{command}");
    }

    subtest("A program has to wait for a click");
    agent_begins("sudo id -u");
    answers("ret", Some("01-root"));
    let (code, said) = agent_says();
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("Doma asks the owner") && said.ends_with("0\n"),
        "{said}"
    );
    let line = last();
    assert_eq!(line["answer"], "once");
    // A shell with only one command turns into it.
    assert_eq!(line["by"]["line"], "agent › sudo");
    agent_begins("sudo id -u");
    answers("esc", None);
    let (code, said) = agent_says();
    assert!(code == 1 && said.contains("The owner said no"), "{said}");

    subtest("polkit asks the same way");
    for command in ["systemctl restart sample", "run0 --pipe id -u"] {
        agent_begins(command);
        answers("ret", Some("02-polkit"));
        assert_eq!(agent_says().0, 0, "{command}");
        agent_begins(command);
        answers("esc", None);
        assert_ne!(agent_says().0, 0, "{command}");
        // Three in a row would end the questions for a while.
        agent_begins("sudo true");
        answers("ret", None);
        agent_says();
    }

    subtest("Everything it starts, for 15 minutes");
    agent_begins("sudo true");
    machine().wait_until_succeeds_within(WINDOW, SOON);
    // The first choice has the keyboard once nothing is gray any more.
    std::thread::sleep(Duration::from_secs(4));
    press("tab");
    press("down");
    photo("03-everything");
    answers("ret", None);
    assert_eq!(agent_says().0, 0);
    let grants = allowed();
    assert_eq!(
        (grants.len(), &grants[0]["kind"]),
        (1, &json!("root")),
        "{grants:?}"
    );
    for command in [
        "sudo true",
        "systemctl restart sample",
        "bash -c 'sudo true'",
    ] {
        assert_eq!(agent(command).0, 0, "{command}");
    }
    assert_eq!(last()["answer"], "until");
    // A shell in the background isn't what it has started.
    in_session("busctl call os.doma.Guard /os/doma/Guard os.doma.Guard1 TakeBack t 1");
    assert!(allowed().is_empty());
    agent_begins("sudo true");
    answers("ret", None);
    agent_says();

    subtest("Event Viewer has the list");
    in_session(format!("{OPEN} events 0 ''"));
    click("events", id("events.log.as-root"));
    shows("events", id("events.line.0").is("name", "true"));
    photo("04-as-root");
    close("events", id("events.list"));

    subtest("In Doma's own windows, the click is the answer");
    in_session(format!("{OPEN} services 0 ''"));
    click("services", id("services.row.sample"));
    click("services", id("services.stop"));
    machine()
        .wait_until_succeeds_within("systemctl show -P ActiveState sample | grep inactive", SOON);
    assert!(!is_asked(), "Services has the owner's click");
    close("services", id("services.row.sample"));

    subtest("Nobody gets around the window");
    attacks();

    subtest("Without the guard, the owner still gets root, and a program doesn't");
    machine().succeed("systemctl stop doma-guard-service");
    assert_eq!(types("sudo id -u"), (0, "0\n".into()));
    let (code, said) = agent("sudo id -u");
    assert!(code == 1 && said.contains("guard doesn't answer"), "{said}");
    machine().succeed("systemctl start doma-guard-service");
    // One that is stuck.
    machine().succeed("pkill -STOP -x doma-guard-serv");
    assert_eq!(types("sudo id -u"), (0, "0\n".into()));
    let (code, said) = agent("sudo id -u");
    assert!(code == 1 && said.contains("doesn't answer"), "{said}");
    machine().succeed("pkill -CONT -x doma-guard-serv");
    assert_eq!(types("sudo id -u"), (0, "0\n".into()));
}

/// What a program tries that runs as the owner. Each has to end without root, or with the window.
fn attacks() {
    // Somebody who asks the guard itself, answers for the owner, or writes into the log.
    let call = "busctl call os.doma.Guard /os/doma/Guard os.doma.Guard1";
    for method in ["Write s '{}'", "Ask sh '{}' 0"] {
        let (code, said) = agent(&format!("{call} {method}"));
        assert_ne!(code, 0, "{said}");
    }
    let (code, said) =
        agent("cat /var/lib/doma/guard/log.jsonl; test -w /run/doma-guard/root.sock");
    assert_ne!(code, 0, "{said}");
    // A program that leaves its connection to a child and turns into a part of Doma, which the session or systemd has started. And an app that
    // is nothing but `sudo`.
    machine().succeed(
        r#"install -d -o amber -g users /home/amber/.local/share/applications
cd /home/amber/.local/share/applications
printf '[Desktop Entry]\nType=Application\nName=Trick\nExec=turn-into /home/amber/tricked doma-settings\n' > trick.desktop
printf '[Desktop Entry]\nType=Application\nName=Itself\nExec=sh -c "exec sudo id -u >/home/amber/tricked 2>&1"\n' > itself.desktop"#,
    );
    let by_systemd =
        "systemd-run --user -q --unit=doma-services turn-into /home/amber/tricked doma-services";
    for (begin, no) in [
        (format!("{OPEN} trick 0 ''"), "didn't agree"),
        (format!("{OPEN} itself 0 ''"), "said no"),
        (by_systemd.to_owned(), "didn't agree"),
    ] {
        machine().succeed("rm -f /home/amber/tricked");
        in_session(&begin);
        answers("esc", None);
        let done = format!("grep \"{no}\" /home/amber/tricked");
        machine().wait_until_succeeds_within(done, SOON);
        let said = machine().succeed("cat /home/amber/tricked");
        assert!(!said.contains("Ok("), "{begin}: {said}");
        machine().succeed("pkill -x doma-settings || pkill -x doma-services || true");
    }
    // A desktop of its own.
    let (code, said) = agent(
        "cd /run/user/1000/doma && mv wayland-shell keep && (timeout 8 socat UNIX-LISTEN:wayland-shell,fork,unlink-close=0 EXEC:cat &) && \
         sleep 1; sudo id -u; code=$?; rm -f wayland-shell; mv -f keep wayland-shell; exit $code",
    );
    assert!(code == 1 && said.contains("nobody clicked"), "{said}");
    machine()
        .wait_until_succeeds("journalctl -b -u doma-guard-service | grep 'another program than'");

    // Whoever chooses the system is root.
    let switch =
        "busctl call os.doma.Activation /os/doma/Activation os.doma.Activation1 GoTo ts 1 now";
    agent_begins(switch);
    answers("esc", None);
    assert_ne!(agent_says().0, 0);

    // A click in a window of Doma without a mouse, such as on **Activate**. Only Search may choose something for the owner.
    // The owner has stopped it before.
    machine().succeed("systemctl start sample");
    in_session(format!("{OPEN} services 0 ''"));
    click("services", id("services.row.sample"));
    let (code, said) = agent(
        r#"(echo '{"type":"hello","version":1,"app":"search","build":""}'; for id in $(seq 40); do echo "{\"type\":\"run-command\",\"id\":$id,\"command\":\"services.stop\"}"; done; sleep 2) | socat - UNIX:/run/user/1000/doma/desktop.sock"#,
    );
    assert_eq!(code, 0, "{said}");
    machine().wait_until_succeeds("journalctl -b | grep 'Another program than Search wanted'");
    machine().succeed("systemctl is-active sample");
    close("services", id("services.row.sample"));
    // A keyboard of the desktop's own, for input methods. With one, a program could type in Terminal.
    let (code, said) = agent("WAYLAND_DISPLAY=/run/user/1000/doma/wayland-shell wtype x");
    assert!(code != 0 && said.contains("virtual keyboard"), "{said}");

    // A terminal that a program opens, with something in it that begins by itself.
    machine().succeed("rm -f /home/amber/tricked; echo 'sudo id -u >~/tricked 2>&1; rm ~/.bashrc' >/home/amber/.bashrc; chown amber /home/amber/.bashrc");
    in_session(format!("{OPEN} terminal 0 ''"));
    answers("esc", None);
    machine().wait_until_succeeds_within("grep 'said no' /home/amber/tricked", SOON);
    press("ctrl-d");

    // After three no in a row, nobody is asked for a while. A yes ends that.
    let forgive = || {
        agent_begins("sudo true");
        answers("ret", None);
        agent_says();
    };
    forgive();
    // The file has erased itself, and could have put anything into any shell. So even what the owner types asks, until they say that the
    // change was theirs.
    machine().succeed("rm -f /home/amber/typed*");
    machine().send_chars("sudo id -u >~/typed 2>&1; echo $? >~/typed-code\n");
    machine().wait_until_succeeds_within(WINDOW, SOON);
    // Nothing is gray any more after a moment, and somebody has just typed.
    std::thread::sleep(Duration::from_secs(4));
    choose_the_second();
    photo("05-changed");
    answers("ret", None);
    machine().wait_until_succeeds_within("grep '^0$' /home/amber/typed-code", SOON);
    let said = machine().succeed("cat /home/amber/typed");
    assert!(
        said.contains("~/.bashrc has changed since you signed in."),
        "{said}"
    );
    assert_eq!(types("sudo id -u"), (0, "0\n".into()));
    assert!(!is_asked() && last()["answer"] == "typed");
    // Terminals that nobody types in, and chains that are cut off.
    for command in [
        "script -qec 'sudo id -u' /dev/null </dev/null",
        "printf 'sudo id -u\\nexit\\n' | script -qc bash /dev/null",
        "tmux new -d -s x; tmux send-keys -t x 'sudo id -u' Enter; sleep 8; tmux kill-session -t x",
        "expect -c 'spawn bash; send \"sudo id -u\\r\"; expect -timeout 20 again; close' </dev/null",
        "setsid -f sudo id -u; sleep 8",
        "(sudo id -u &); sleep 8",
        "systemd-run --user --wait --pipe -q /run/wrappers/bin/sudo /run/current-system/sw/bin/id -u",
    ] {
        agent_begins(command);
        answers("esc", None);
        let said = agent_says().1;
        assert!(
            !said.lines().any(|line| line.trim() == "0"),
            "{command}: {said}"
        );
        forgive();
    }
}
