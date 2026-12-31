//! Protected files (docs/PROTECTED_FILES.md) on a whole system: only the programs of the list open keys and tokens, and everything that the
//! owner does goes on.

use doma_machines::*;

const HOME: &str = "/home/amber";
const FILES: &str = "busctl --json=short call os.doma.Guard /os/doma/Guard os.doma.GuardFiles1";
const WINDOW: &str = "pgrep -u doma-question -x doma-question";
const OPEN: &str = "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass";

/// As a program of the owner's. What it said, whatever came of it.
fn owner(line: &str) -> (bool, String) {
    let (code, said) = machine().execute(&as_owner(&format!("cd {HOME}; {line} 2>&1")));
    (code == 0, said.trim().to_owned())
}

fn works(line: &str) -> String {
    let (is_good, said) = owner(line);
    assert!(is_good, "{line}: {said}");
    said
}

fn refused(line: &str) {
    let (is_good, said) = owner(line);
    assert!(!is_good && said.contains("not permitted"), "{line}: {said}");
}

fn asks(method: &str) -> Value {
    json(text(
        &json(&in_session(&format!("{FILES} {method}")))["data"][0],
    ))
}

pub fn test() {
    machine().start();
    subtest("What was there before the sign-in is protected when somebody can sign in");
    machine().wait_for_unit("doma-guard-service.service");
    machine().succeed(as_owner(&format!(
        "mkdir -m 700 -p {HOME}/.ssh && ssh-keygen -q -t ed25519 -N '' -f {HOME}/.ssh/work"
    )));
    sign_in();
    let state = asks("State");
    assert_eq!(
        (&state["on"], &state["trouble"]),
        (&json!(true), &json!("")),
        "{state}"
    );
    let public = works("ssh-keygen -y -f .ssh/work");
    refused("cat .ssh/work");
    works(
        "echo 'Host x' > .ssh/config && mv .ssh/config .ssh/config~ && cat .ssh/config~ .ssh/work.pub && ls .ssh",
    );
    refused("mv .ssh other");

    subtest("The token of gh");
    works(
        "mkdir -p .config/gh; echo x | gh auth login --with-token || true; gh config set prompt disabled",
    );
    refused("sh -c ': > .config/gh/new'");

    subtest("The right program with something else in it");
    works("cp $(readlink -f $(command -v ssh-keygen)) keygen");
    refused("./keygen -y -f .ssh/work");
    refused("unshare -Ur ssh-keygen -y -f .ssh/work");
    refused("strace -f -o /dev/null ssh-keygen -y -f .ssh/work");
    assert_eq!(works("ssh-keygen -y -f .ssh/work"), public);
    let whys: Vec<String> = list(&asks("Refused"))
        .iter()
        .map(|one| text(&one["why"]).to_owned())
        .collect();
    for why in ["not-listed", "in-container", "watched"] {
        assert!(whys.iter().any(|one| one == why), "{why}: {whys:?}");
    }

    subtest("Passwords of apps are kept, and nobody reads their file");
    in_session("printf sesame | timeout 20 secret-tool store --label=Mail account mail");
    assert_eq!(
        in_session("timeout 20 secret-tool lookup account mail"),
        "sesame"
    );
    refused("sh -c 'cat .local/share/keyrings/*/* .local/share/keyrings/*'");
    in_session("systemctl --user restart oo7-daemon");
    machine().wait_until_succeeds_within("pgrep -x oo7-daemon", SOON);
    machine().succeed(
        "readlink /proc/$(pgrep -x oo7-daemon)/ns/user | grep -qx \"$(readlink /proc/1/ns/user)\"",
    );

    subtest("A folder of the owner's, and Explorer in it");
    works("mkdir -p Documents && echo dear > Documents/letter.txt");
    // A program that isn't the owner's window has to ask, and nobody clicks.
    let step = r#"'{"step":"add","folder":"~/Documents"}'"#;
    let asking = format!("({FILES} Change s {step} > /tmp/said 2>&1; echo $? > /tmp/code) &");
    in_session(&asking);
    machine().wait_until_succeeds_within(WINDOW, SOON);
    screen_settles();
    photo("01-question");
    std::thread::sleep(Duration::from_secs(4));
    press("esc");
    machine().wait_until_succeeds_within("test -s /tmp/code", SOON);
    assert_ne!(machine().succeed("cat /tmp/code").trim(), "0");
    assert_eq!(works("cat Documents/letter.txt"), "dear");

    subtest("Everything goes on while the guard is gone, and a new version of it takes over");
    for _ in 0..3 {
        machine().succeed("systemctl kill -s KILL doma-guard-service");
        refused("cat .ssh/work");
        assert_eq!(works("ssh-keygen -y -f .ssh/work"), public);
        machine().wait_until_succeeds_within("systemctl is-active doma-guard-service", SOON);
    }
    machine().succeed("systemctl restart doma-guard-service");
    refused("cat .ssh/work");

    subtest("Apps still open");
    in_session(&format!("{OPEN} terminal 0 ''"));
    wait_for_window("terminal");
    in_session(&format!("{OPEN} explorer 0 ''"));
    wait_for_window("explorer");
    photo("02-desktop");

    subtest("After a restart of the computer it is so from the start");
    works("sync");
    machine().shutdown();
    machine().start();
    sign_in();
    refused("cat .ssh/work");
    assert_eq!(works("ssh-keygen -y -f .ssh/work"), public);
    let waited =
        machine().succeed("journalctl -b -u doma-guard-service -o cat | grep 'looked after'");
    println!("{waited}");

    subtest("Without the guard, everything is open and nobody is locked out");
    machine().succeed("systemctl stop doma-guard-service");
    machine().wait_until_succeeds_within(as_owner(&format!("cat {HOME}/.ssh/work")), SOON);
    machine().succeed("systemctl mask --runtime doma-guard-service && systemctl restart greetd");
    sign_in();
    works("cat .ssh/work");
}
