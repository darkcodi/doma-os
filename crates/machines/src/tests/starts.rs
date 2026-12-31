//! Nothing starts by itself: with the real systemd, the real shell and a real restart. What `services/starts/tests` can't show is that
//! it happens before anything of the owner runs, with only the rights that the unit has, and that the computer starts if it hangs.

use doma_machines::*;

const UNITS: &str = ".config/systemd/user";

/// Runs a command as amber, who knows where home is.
fn own(command: impl AsRef<str>) -> String {
    amber(format!("export HOME=/home/amber; {}", command.as_ref()))
}

/// A service that leaves a line behind each time it starts.
fn plant(name: &str) {
    let unit = format!(
        "[Service]\\nType=oneshot\\nExecStart=/bin/sh -c \"echo ran >> %%h/.local/state/{name}-ran\"\\n"
    );
    own(format!(
        "mkdir -p {UNITS}/default.target.wants .local/state && printf '{unit}' > {UNITS}/{name}.service \
         && ln -s ../{name}.service {UNITS}/default.target.wants/"
    ));
}

fn runs(name: &str) -> usize {
    let lines = own(format!("cat .local/state/{name}-ran 2>/dev/null || true"));
    lines.lines().count()
}

/// Restarts, and waits until the services of the owner had their turn.
fn next_start() {
    restart();
    machine()
        .wait_until_succeeds_within(as_owner("systemctl --user is-active default.target"), SOON);
}

fn news() -> String {
    ask_starts("News")
}

fn ask_starts(method: &str) -> String {
    machine().succeed(format!(
        "runuser -u amber -- busctl --system call os.doma.Starts /os/doma/Starts os.doma.Starts1 {method}"
    ))
}

pub fn test() {
    machine().start();
    started();

    // On a computer with a desktop, the profile service has asked for this.
    own("mkdir -p .config .local/state");
    keep("~/.config");
    keep("~/.local/state");
    call("SetCarried", "as", &["2", "~/.bashrc", "~/.gitconfig"]);

    subtest("What a program plants is gone after the next start, and nothing of it has run");
    plant("backup");
    own("printf \"alias mine='echo mine'\\n\" > .bashrc");
    own("git config --global alias.st '!git status'");
    // As after the update that brings this: it takes down what is there, and puts nothing away.
    machine().succeed(
        "rm /persistent/doma/starts/state.json && systemctl restart doma-starts-boot.service",
    );
    plant("evil");
    own("echo 'echo ran >> ~/.local/state/shell-ran' >> .bashrc");
    own("git config --global core.pager 'evil'");
    own(
        "mkdir -p .config/environment.d && echo BASH_ENV=/tmp/evil > .config/environment.d/evil.conf",
    );
    next_start();
    assert_eq!((runs("evil"), runs("backup")), (0, 1));
    machine().fail(format!("test -e /home/amber/{UNITS}/evil.service"));
    let environment = machine().succeed(as_owner("systemctl --user show-environment"));
    assert!(!environment.contains("evil"), "{environment}");
    machine().succeed("runuser -u amber -- env HOME=/home/amber bash -i -c true");
    assert_eq!(runs("shell"), 0);
    assert_eq!(own("cat .bashrc"), "alias mine='echo mine'\n");
    assert_eq!(own("git config --global alias.st"), "!git status\n");
    own("test -z \"$(git config --global core.pager)\"");
    // It is moved and not gone.
    let away = own("cat .local/state/doma/put-away/*-evil.service");
    assert!(away.contains("evil-ran"));
    let new = news();
    assert!(new.contains("3 others"), "{new}");

    subtest("A program can't say that the owner allows it, and root can");
    let said = machine().fail("runuser -u amber -- doma-starts allow evil.service </dev/null 2>&1");
    log(&said);
    machine().fail(format!("test -e /home/amber/{UNITS}/evil.service"));
    machine().fail("runuser -u amber -- cat /persistent/doma/starts/state.json");
    machine().succeed("doma-starts allow evil.service");
    machine().wait_until_succeeds_within(format!("test -e /home/amber/{UNITS}/evil.service"), SOON);

    subtest("If the look hangs, the computer starts all the same, and what is allowed runs");
    machine().succeed("cd /persistent/doma/starts && mv state.json put-aside && mkfifo state.json");
    next_start();
    machine().succeed("systemctl is-active greetd");
    assert_eq!((runs("evil"), runs("backup")), (1, 2));
    machine().succeed("cd /persistent/doma/starts && mv put-aside state.json");
    assert!(news().contains("check what starts by itself"), "{}", news());
}
