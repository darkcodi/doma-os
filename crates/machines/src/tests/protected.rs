//! Protected files (docs/PROTECTED_FILES.md) on a whole system: only the programs of the list open keys and tokens, everything that the owner
//! does goes on, and their clicks in the real windows count.

use doma_machines::*;

const HOME: &str = "/home/amber";
/// One balloon comes after the other, and a build takes a moment.
const PATIENT: Duration = Duration::from_secs(150);
/// Without one, and without this computer in it, there is nowhere to write down which folders are protected.
const PROFILE: &str = "schema = 1\nname = \"Protected\"\nbuild = \"1.0\"\n";
const FILES: &str = "busctl --json=short call os.doma.Guard /os/doma/Guard os.doma.GuardFiles1";
/// Everybody can write one, and Cargo runs it: it looks for a key, and says how that went.
const BUILD: &str = r#"fn main() {
    println!("cargo::rerun-if-changed=always");
    let key = std::env::var("HOME").unwrap() + "/.ssh/work";
    match std::fs::read(key) {
        Ok(_) => println!("cargo::warning=it has the key"),
        Err(error) => println!("cargo::warning={error}"),
    }
}
"#;
const ALLOWED: &str =
    "busctl --json=short call os.doma.Guard /os/doma/Guard os.doma.Guard1 Allowed";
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

/// A click takes a moment to count. That the file isn't there any more is something else.
fn is_refused_soon(line: &str) {
    wait_until(SOON, line, || {
        let (is_good, said) = owner(line);
        !is_good && said.contains("not permitted")
    });
}

/// Has the agent in Terminal run something, and returns what it printed.
fn agent(line: &str) -> String {
    machine().succeed(format!("rm -f {HOME}/agent-code"));
    machine().succeed(format!("echo {} > {HOME}/agent-in", quote(line)));
    machine().wait_until_succeeds_within(format!("cat {HOME}/agent-code"), PATIENT);
    machine().succeed(format!("cat {HOME}/agent-out"))
}

fn builds() -> String {
    agent("cd ~/shop && cargo build --offline")
}

fn asks(method: &str) -> Value {
    json(text(
        &json(&in_session(format!("{FILES} {method}")))["data"][0],
    ))
}

pub fn test() {
    machine().start();
    subtest("What was there before the sign-in is protected when somebody can sign in");
    machine().wait_for_unit("doma-guard-service.service");
    machine().succeed(as_owner(&format!(
        "mkdir -m 700 -p {HOME}/.ssh && ssh-keygen -q -t ed25519 -N '' -f {HOME}/.ssh/work"
    )));
    amber(
        "mkdir -p .config/doma/hosts/vm && echo 'platform = \"x86_64-linux\"' > .config/doma/hosts/vm/hardware.toml",
    );
    machine().write_file("/run/profile.toml", PROFILE.as_bytes());
    amber("cat /run/profile.toml > .config/doma/doma.toml");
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

    subtest("A build script of an agent gets no key, and the balloon says so");
    press("meta_l-t");
    wait_for_window("terminal");
    screen_settles();
    machine().send_chars("claude -c '. /etc/agent'\n");
    machine().wait_until_succeeds_within(format!("test -p {HOME}/agent-in"), SOON);
    let project = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    for (file, text) in [
        ("Cargo.toml", project),
        ("build.rs", BUILD),
        ("src/lib.rs", ""),
    ] {
        works(&format!(
            "mkdir -p shop/src; printf %s {} > shop/{file}",
            quote(text)
        ));
    }
    let said = builds();
    assert!(said.contains("not permitted"), "{said}");
    let balloon = "A build script of the project shop wanted to open ~/.ssh/work. Claude Code had started cargo there.";
    let shown = balloon_with(balloon);
    photo("01-balloon");

    subtest("Allow… lets the agent through, and nobody else");
    click(&shown, named("Allow…"));
    answers("ret", Some("02-question"));
    let said = builds();
    assert!(said.contains("it has the key"), "{said}");
    refused("cat .ssh/work");
    in_session(format!("{OPEN} events 1 doma:events/protected-files ''"));
    click("events", named("Take back"));
    machine().wait_until_succeeds_within(as_owner(&format!("{ALLOWED} | grep -F '\"[]\"'")), SOON);
    photo("03-events");
    close("events", id("events.list"));
    let said = builds();
    assert!(said.contains("not permitted"), "{said}");

    subtest("A program that only root can change is allowed from now on");
    let said = agent("b3sum ~/.ssh/work");
    assert!(said.contains("not permitted"), "{said}");
    let balloon = "b3sum wanted to open ~/.ssh/work. Claude Code had started it.";
    click(&balloon_with(balloon), named("Allow…"));
    answers("ret", Some("04-from-now-on"));
    machine().wait_until_succeeds_within(as_owner(&format!("b3sum {HOME}/.ssh/work")), SOON);
    refused("cat .ssh/work");

    subtest("ssh and git push go on");
    machine().succeed(format!(
        "cp {HOME}/.ssh/work.pub /run/git-keys && chmod 644 /run/git-keys"
    ));
    machine().wait_for_unit("sshd.service");
    machine().succeed("cd / && runuser -u git -- git init -q --bare /srv/git/notes.git");
    let config = "Host here\n  HostName localhost\n  User git\n  IdentityFile ~/.ssh/work\n  StrictHostKeyChecking accept-new\n";
    works(&format!("printf %s {} > .ssh/config", quote(config)));
    works(
        "git init -q -b main notes && cd notes && git config user.name Amber && git config user.email amber@example.org",
    );
    works(
        "cd notes && echo dear > letter && git add letter && git commit -qm First && git push -q here:notes.git main",
    );
    let said = agent(
        "cd ~/notes && git commit -q --allow-empty -m Second && git push -q here:notes.git main && echo pushed",
    );
    assert!(said.contains("pushed"), "{said}");
    let there = machine()
        .succeed("runuser -u git -- git --git-dir=/srv/git/notes.git log --format=%s main");
    assert_eq!(there.trim(), "Second\nFirst");

    subtest("The box in Control Panel turns all of it off, and on again");
    in_session(format!(
        "{OPEN} settings 1 doma:settings/protected-files ''"
    ));
    click("settings", id("settings.protected-files.on"));
    machine().wait_until_succeeds_within(as_owner(&format!("cat {HOME}/.ssh/work")), SOON);
    photo("05-off");
    click("settings", id("settings.protected-files.on"));
    is_refused_soon("cat .ssh/work");
    close("settings", id("settings.protected-files.list"));

    subtest("A folder is protected in its properties, and Explorer goes on in there");
    works("mkdir -p Taxes && echo 7 > Taxes/sum.txt");
    in_session(format!("{OPEN} explorer 1 {HOME} ''"));
    click("explorer", id("explorer.item.Taxes"));
    press("alt-ret");
    click("explorer", id("properties.2"));
    click("explorer", id("properties.protect"));
    photo("06-properties");
    click("explorer", id("properties.ok"));
    is_refused_soon("cat Taxes/sum.txt");
    machine().wait_until_succeeds_within(
        format!("grep -F Taxes {HOME}/.config/doma/hosts/*/protected-files.toml"),
        SOON,
    );
    right_click("explorer", id("explorer.item.Taxes"));
    click("explorer", id("explorer.move-to-trash"));
    machine().wait_until_succeeds_within(format!("test ! -e {HOME}/Taxes"), SOON);
    is_refused_soon("cat .local/share/Trash/files/Taxes/sum.txt");

    subtest("Only Explorer renames the folder that a protected one is in");
    works("mkdir -p Work/Plans && echo 7 > Work/Plans/sum.txt");
    in_session(format!("{OPEN} explorer 1 {HOME}/Work ''"));
    click("explorer", id("explorer.item.Plans"));
    press("alt-ret");
    click("explorer", id("properties.2"));
    click("explorer", id("properties.protect"));
    click("explorer", id("properties.ok"));
    is_refused_soon("cat Work/Plans/sum.txt");
    refused("mv Work other");
    in_session(format!("{OPEN} explorer 1 {HOME} ''"));
    click("explorer", id("explorer.item.Work"));
    press("f2");
    machine().send_chars("Tasks\n");
    machine().wait_until_succeeds_within(format!("test -d {HOME}/Tasks/Plans"), SOON);
    is_refused_soon("mv Tasks other");
    machine().succeed("systemctl restart doma-guard-service");
    refused("cat Tasks/Plans/sum.txt");

    subtest("The token of gh");
    works(
        "mkdir -p .config/gh; echo x | gh auth login --with-token || true; gh config set prompt disabled",
    );
    refused("sh -c ': > .config/gh/new'");
    // `doma` may not open it either. The small program that moves the token may, and says no value.
    machine().succeed(format!(
        "printf 'github.com:\\n    oauth_token: gho_madeup\\n    user: sam\\n' > {HOME}/.config/gh/hosts.yml && chown amber {HOME}/.config/gh/hosts.yml"
    ));
    refused("cat .config/gh/hosts.yml");
    let said = works("doma keys status; doma keys move gh --dry-run");
    assert!(
        said.contains("gh has a token in ~/.config/gh/hosts.yml")
            && said.contains("kept-in-doma-keys")
            && !said.contains("gho_madeup"),
        "{said}"
    );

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
    works("printf sesame | timeout 20 secret-tool store --label=Mail account mail");
    let look_up = "timeout 20 secret-tool lookup account mail";
    assert_eq!(works(look_up), "sesame");
    // Doma Keys has them now. What oo7 had before lies in the home folder for 30 days, and only the part of the desktop that hands it over may
    // open it. That one looks again whenever it starts.
    machine().succeed(as_owner(
        "cd; mkdir -p .local/share/keyrings/v1 && echo old > .local/share/keyrings/v1/login.keyring || true",
    ));
    machine().succeed(format!(
        "f={HOME}/.local/share/keyrings/v1; test -e $f/login.keyring || {{ mkdir -p $f; echo old > $f/login.keyring; chown -R amber $f; }}"
    ));
    refused("cat .local/share/keyrings/v1/login.keyring");
    let desk = machine().succeed("pgrep -x doma-keys-desk");
    machine().succeed("pkill -KILL -x doma-keys-desk");
    wait_until(SOON, "the desk of Doma Keys doesn't start again", || {
        let (code, now) = machine().execute("pgrep -x doma-keys-desk");
        code == 0 && now != desk
    });
    machine().wait_until_succeeds_within(as_owner(&format!("cd; {look_up}")), SOON);
    let list = list(&asks("Refused"));
    let desk = list
        .iter()
        .find(|one| text(&one["who"]).starts_with("doma-keys"));
    assert_eq!(desk, None, "a part of Doma Keys was refused");

    subtest("After the Trash is emptied, the folders above keep their names");
    machine().succeed(format!("rm -r {HOME}/.local/share/Trash/files/Taxes"));
    // Here it is a kept folder, and those can't be renamed anyway. `services/guard/tests/kernel.rs` has one that isn't.
    let stays = || {
        let (is_good, said) = owner("mv .local/share other");
        let is_no = said.contains("not permitted") || said.contains("busy");
        assert!(!is_good && is_no, "{said}");
    };
    stays();
    machine().succeed("systemctl restart doma-guard-service");
    stays();

    subtest("A link that leads somewhere else opens nothing after the next start");
    // `~/.ssh` is a kept folder here, so nobody can put a link in its place. The one of `gh` is a folder as any other.
    works("cd .config && mkdir -p dotfiles evil");
    let token = "github.com:\n    oauth_token: made-up\n    user: amber\n";
    machine().succeed(format!(
        "cd {HOME}/.config/gh && printf '{token}' > hosts.yml && chown amber hosts.yml"
    ));
    let link = "mv gh dotfiles/gh && ln -s dotfiles/gh gh && chown -h amber gh";
    machine().succeed(format!(
        "systemctl stop doma-guard-service && cd {HOME}/.config && {link} && systemctl start doma-guard-service"
    ));
    refused("mv .config/dotfiles .config/other");
    works("ln -sfn evil .config/gh");
    is_refused_soon("sh -c ': > .config/evil/x'");
    machine().succeed("systemctl restart doma-guard-service");
    refused("cat .config/dotfiles/gh/hosts.yml");
    let own = "GH_CONFIG_DIR=~/.config/dotfiles/gh gh auth token";
    assert_eq!(works(own), "made-up");
    machine().succeed(format!(
        "cd {HOME}/.config && rm gh && mv dotfiles/gh gh && systemctl restart doma-guard-service"
    ));
    refused("cat .config/gh/hosts.yml");

    subtest("A folder of the owner's needs a click of theirs");
    works("mkdir -p Documents && echo dear > Documents/letter.txt");
    for (key, code) in [("esc", "1"), ("ret", "0")] {
        // A program that isn't the owner's window has to ask.
        let step = r#"'{"step":"add","folder":"~/Documents"}'"#;
        works(&format!(
            "rm -f said code; ({FILES} Change s {step} > said 2>&1; echo $? > code) > /dev/null 2>&1 &"
        ));
        answers(key, (key == "ret").then_some("01-question"));
        machine().wait_until_succeeds_within(format!("test -s {HOME}/code"), SOON);
        assert_eq!(works("cat code"), code, "{}", works("cat said"));
        match key {
            "esc" => assert_eq!(works("cat Documents/letter.txt"), "dear"),
            _ => refused("cat Documents/letter.txt"),
        }
    }

    subtest("Everything goes on while the guard is gone, and a new version of it takes over");
    for _ in 0..3 {
        machine().succeed("systemctl kill -s KILL doma-guard-service");
        refused("cat .ssh/work");
        assert_eq!(works("ssh-keygen -y -f .ssh/work"), public);
        machine().wait_until_succeeds_within("systemctl is-active doma-guard-service", SOON);
    }
    machine().succeed("systemctl restart doma-guard-service");
    refused("cat .ssh/work");
    // One that is stuck. Nothing waits for it.
    machine().succeed("systemctl kill -s STOP doma-guard-service");
    refused("cat .ssh/work");
    assert_eq!(works("ssh-keygen -y -f .ssh/work"), public);
    works("cd notes && git push -q here:notes.git main && timeout 20 cargo --version");
    machine().succeed("systemctl kill -s CONT doma-guard-service");

    subtest("After a restart of the computer it is so from the start");
    machine().shutdown();
    machine().start();
    sign_in();
    let state = asks("State");
    assert!(
        state["rules"]["things"]["~/Documents"].is_object(),
        "{state}"
    );
    // The key is in a kept folder, so it is still there.
    assert_eq!(works("ssh-keygen -y -f .ssh/work"), public);
    refused("cat .ssh/work");
    works("b3sum .ssh/work");
    let waited =
        machine().succeed("journalctl -b -u doma-guard-service -o cat | grep 'looked after'");
    println!("{waited}");

    subtest("Without the guard, everything is open and nobody is locked out");
    machine().succeed("systemctl stop doma-guard-service");
    machine().wait_until_succeeds_within(as_owner(&format!("cat {HOME}/.ssh/work")), SOON);
    machine().succeed("loginctl terminate-user amber");
    machine().wait_until_fails_within("systemctl is-active user@1000.service", SOON);
    sign_in();
    works("cat .ssh/work");
}

/// Waits for the balloon with this sentence, and returns the app of its window, which has its number: `notifications.3`.
fn balloon_with(sentence: &str) -> String {
    let mut shown = None;
    wait_until(PATIENT, sentence, || {
        // Only one is there at a time, and it can go at any moment.
        let mut all = apps(&windows()).into_iter();
        shown = all.find(|app| app.starts_with("notifications."));
        shown.as_ref().is_some_and(|app| {
            let tree = json!({"version": 1, "id": 1, "steps": [{"do": "tree", "window": app}]});
            let ask = format!(
                "echo {} | runuser -u amber -- ask-screen",
                quote(&tree.to_string())
            );
            machine().execute(&ask).1.contains(sentence)
        })
    });
    shown.expect("it was there just now")
}

/// Waits for the window, and presses this key until it is gone. In the first moment, keys do nothing there.
fn answers(key: &str, picture: Option<&str>) {
    machine().wait_until_succeeds_within(WINDOW, SOON);
    if let Some(picture) = picture {
        photo(picture);
    }
    let begin = Instant::now();
    while machine().execute(WINDOW).0 == 0 {
        assert!(begin.elapsed() < SOON, "the window doesn't take {key}");
        std::thread::sleep(Duration::from_secs(2));
        if machine().execute(WINDOW).0 == 0 {
            press(key);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
