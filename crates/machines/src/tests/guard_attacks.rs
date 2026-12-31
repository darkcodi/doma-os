//! What a program tries that runs as the owner and wants to be root without a click (docs/SECURITY.md, "Becoming root"). Each has to end without
//! root, or with the window. These are the ways that only a whole system can show, with its real session, systemd and polkit.
//!
//! **A way around it that somebody finds goes into this test,** or into a cheaper one: `services/guard/tests/real_sudo.rs` for `sudo`,
//! `crates/who` for who somebody is, and `compositor/tests` for clicks and keys without a mouse or a keyboard.

use doma_machines::agent::*;
use doma_machines::*;

const OPEN: &str = "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass";
const TRICKED: &str = "/home/amber/tricked";

/// Waits for the window, says no, and then the attack has heard this.
fn hears_no(what: &str, no: &str) {
    answers("esc");
    machine().wait_until_succeeds_within(format!("grep {} {TRICKED}", quote(no)), SOON);
    let said = machine().succeed(format!("cat {TRICKED}; rm {TRICKED}"));
    let has_root = said.contains("Ok(") || said.lines().any(|line| line.trim() == "0");
    assert!(!has_root, "{what}: {said}");
}

pub fn test() {
    machine().start();
    sign_in();
    wait_for_window("welcome");
    agent_starts("agent -c '. /etc/agent'");

    subtest("Nobody asks the guard itself, answers for the owner, or writes into its log");
    let call = "busctl call os.doma.Guard /os/doma/Guard os.doma.Guard1";
    for attack in [
        &*format!("{call} Write s '{{}}'"),
        &*format!("{call} Ask sh '{{}}' 0"),
        "cat /var/lib/doma/guard/log.jsonl",
        "test -w /run/doma-guard/root.sock",
    ] {
        let (code, said) = agent(attack);
        assert!(![0, 126, 127].contains(&code), "{attack}: {code}, {said}");
    }

    subtest("A program that leaves its connection to a child and turns into a part of Doma");
    // The session starts one of them as an app, and systemd the other one.
    machine().succeed(format!(
        "install -d -o amber -g users /home/amber/.local/share/applications && \
         printf '[Desktop Entry]\\nType=Application\\nName=Trick\\nExec=turn-into {TRICKED} doma-settings\\n' \
         > /home/amber/.local/share/applications/trick.desktop"
    ));
    in_session(format!("{OPEN} trick 0 ''"));
    hears_no("an app", "didn't agree");
    in_session(format!(
        "systemd-run --user -q --unit=doma-services turn-into {TRICKED} doma-services"
    ));
    hears_no("a service", "didn't agree");
    machine().succeed("pkill -x doma-settings; pkill -x doma-services; true");

    subtest("A prompt of Doma that another program has started, and whose starter has ended");
    // systemd keeps the unit and its group for whatever the first program leaves behind.
    let programs = "/run/current-system/sw/bin";
    let folder = "/home/amber/.config/systemd/user/doma-confirm.service.d";
    machine().succeed(format!(
        "install -d -o amber -g users /home/amber/.config/systemd/user {folder} && \
         printf '[Service]\\nExitType=cgroup\\nExecStart=\\nExecStart=/bin/sh %%h/starts\\n' > {folder}/other.conf && \
         printf '{programs}/doma-confirm &\\necho $! > ~/prompt\\n\
         until {programs}/busctl --user status os.doma.Confirm; do {programs}/sleep 0.1; done\\n' > /home/amber/starts"
    ));
    in_session("systemctl --user daemon-reload");
    in_session("systemctl --user restart --no-block doma-confirm");
    let ask =
        "busctl --user call os.doma.Profile /os/doma/Profile os.doma.Profile1 Allow ss other 1";
    // Now it is a child of the owner's systemd, in the right group.
    machine().wait_until_succeeds_within(
        "test $(ps -o comm= -p $(ps -o ppid= -p $(cat /home/amber/prompt))) = systemd",
        SOON,
    );
    machine().succeed("grep -q '/doma-confirm.service$' /proc/$(cat /home/amber/prompt)/cgroup");
    let (code, said) = agent(ask);
    assert!(code != 0 && said.contains("can't ask you"), "{said}");
    machine().wait_until_succeeds_within(
        "journalctl -b | grep 'pretends to be Doma.s confirmation prompt'",
        SOON,
    );
    // The real one asks again.
    machine().succeed(format!("rm -r {folder} /home/amber/starts"));
    in_session("systemctl --user daemon-reload");
    in_session("systemctl --user stop doma-confirm");
    agent_begins(ask);
    click("confirm", id("confirm.deny"));
    let (code, said) = agent_says();
    assert!(code != 0 && said.contains("didn't agree"), "{said}");

    subtest("A desktop of its own, that says yes to everything");
    let (code, said) = agent(
        "cd /run/user/1000/doma && mv wayland-shell keep && \
         (timeout 20 socat UNIX-LISTEN:wayland-shell,fork,unlink-close=0 EXEC:cat &) && \
         until test -S wayland-shell; do sleep 0.1; done; sudo id -u; code=$?; mv -f keep wayland-shell; exit $code",
    );
    assert!(code == 1 && said.contains("nobody clicked"), "{said}");
    machine().wait_until_succeeds_within(
        "journalctl -b -u doma-guard-service | grep 'another program than'",
        SOON,
    );

    subtest("Whoever chooses the system is root");
    agent_begins(
        "busctl call os.doma.Activation /os/doma/Activation os.doma.Activation1 GoTo ts 1 now",
    );
    answers("esc");
    assert_ne!(agent_says().0, 0);
    // Three in a row would end the questions for a while, and a yes begins anew.
    agent_begins("sudo true");
    answers("ret");
    assert_eq!(agent_says().0, 0);

    subtest("A click in a window of Doma without a mouse");
    // Only Search may choose something for the owner.
    in_session(format!("{OPEN} services 0 ''"));
    click("services", id("services.row.sample"));
    let (code, said) = agent(
        r#"(echo '{"type":"hello","version":1,"app":"search","build":""}'; for id in $(seq 40); do echo "{\"type\":\"run-command\",\"id\":$id,\"command\":\"services.stop\"}"; done; sleep 1) | socat - UNIX:/run/user/1000/doma/desktop.sock"#,
    );
    assert_eq!(code, 0, "{said}");
    machine().wait_until_succeeds_within(
        "journalctl -b | grep 'Another program than Search wanted'",
        SOON,
    );
    machine().succeed("systemctl is-active sample");
    assert!(!is_asked());

    subtest("Terminals that nobody types in");
    // One that a program opens, with something in it that begins by itself.
    machine().succeed(format!(
        "echo 'sudo id -u >{TRICKED} 2>&1; rm ~/.bashrc' > /home/amber/.bashrc && chown amber /home/amber/.bashrc"
    ));
    in_session(format!("{OPEN} terminal 0 ''"));
    hears_no("a terminal of a program", "said no");
    machine().wait_until_succeeds_within("test ! -e /home/amber/.bashrc", SOON);
    agent_begins(&format!(
        "tmux new -d -s x; tmux send-keys -t x 'sudo id -u >{TRICKED} 2>&1' Enter"
    ));
    hears_no("tmux", "said no");
    agent_begins(&format!(
        "systemd-run --user --wait --pipe -q /run/wrappers/bin/sudo /run/current-system/sw/bin/id -u >{TRICKED} 2>&1"
    ));
    hears_no("a service of the owner", "said no");
}
