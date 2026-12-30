//! Nothing starts by itself: with the real systemd, the real shell and a real restart. What `services/starts/tests` can't show is that
//! it happens before anything of the owner runs, with only the rights that the unit has.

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
    let took = machine().succeed("systemd-analyze blame | grep doma-starts-boot || true");
    log(&format!("How long it took: {took}"));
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

    subtest("The first start after an update puts nothing away");
    plant("backup");
    own("printf \"alias mine='echo mine'\\n\" > .bashrc");
    own("git config --global alias.st '!git status'");
    // As if this computer had never looked.
    machine().succeed("rm /persistent/doma/starts/state.json");
    next_start();
    assert_eq!(runs("backup"), 1);
    assert!(own("cat .bashrc").contains("mine"));
    assert!(news().contains("null"), "{}", news());
    machine().fail("test -e /run/doma-starts/news");

    subtest("What a program plants later is gone, and nothing of it has run");
    plant("evil");
    own("echo 'echo ran >> ~/.local/state/shell-ran' >> .bashrc");
    own("git config --global core.pager 'evil'");
    own(
        "mkdir -p .config/environment.d && echo BASH_ENV=/tmp/evil > .config/environment.d/evil.conf",
    );
    next_start();
    assert_eq!((runs("evil"), runs("backup")), (0, 2));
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
    machine().succeed("test -e /run/doma-starts/news");
    let new = news();
    assert!(new.contains("3 others"), "{new}");
    let list = machine().succeed("doma-starts list");
    assert!(list.contains("evil.service"), "{list}");

    subtest("A program can't say that the owner allows it");
    let said = machine().fail("runuser -u amber -- doma-starts allow evil.service </dev/null 2>&1");
    log(&said);
    machine().fail(format!("test -e /home/amber/{UNITS}/evil.service"));
    machine().fail("runuser -u amber -- cat /persistent/doma/starts/state.json");

    subtest("What is allowed comes back, and stays");
    machine().succeed("doma-starts allow evil.service");
    next_start();
    assert_eq!((runs("evil"), runs("backup")), (1, 3));
    assert_eq!(own("cat .bashrc"), "alias mine='echo mine'\n");

    subtest("If it hangs, the computer starts all the same");
    machine().succeed("mv /persistent/doma/starts/state.json /persistent/doma/starts/put-aside");
    machine().succeed("mkfifo /persistent/doma/starts/state.json");
    next_start();
    machine().succeed("systemctl is-active greetd");
    assert_eq!((runs("evil"), runs("backup")), (2, 4));
    machine().succeed("mv /persistent/doma/starts/put-aside /persistent/doma/starts/state.json");
    assert!(news().contains("check what starts by itself"), "{}", news());
}
