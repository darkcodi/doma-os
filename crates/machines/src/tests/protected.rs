//! Protected files (docs/PROTECTED_FILES.md) on a whole system: the kernel, the real sign-in, Nix's packages, OpenSSH and Cargo.
//!
//! The case that all of this is for: an agent has Cargo build something, and what Cargo starts looks for a key. It gets nothing, a
//! balloon says so, and `git push` of the same agent goes on. It is so from the start of the computer on, and without the guard everything is open.
//!
//! How the kernel refuses is tried faster in `crates/protected/tests/kernel`, and crashes of the guard in `services/guard/tests/kernel.rs`. The
//! list, what a program may ask of it and what Explorer deletes are in `services/guard/tests/files.rs`, and the windows in
//! `tests/cases/protected-files`.

use doma_machines::agent::*;
use doma_machines::*;

const HOME: &str = "/home/amber";
/// Without one, and without this computer in it, there is nowhere to write down which folders are protected.
const PROFILE: &str = "schema = 1\nname = \"Protected\"\nbuild = \"1.0\"\n";
/// Everybody can write one, and Cargo runs it: it looks for a key, and says how that went.
const SCRIPT: &str = r#"fn main() {
    println!("cargo::rerun-if-changed=always");
    let key = std::env::var("HOME").unwrap() + "/.ssh/work";
    match std::fs::read(key) {
        Ok(_) => println!("cargo::warning=it has the key"),
        Err(error) => println!("cargo::warning={error}"),
    }
}
"#;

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

fn builds() -> String {
    agent_begins("cd ~/shop && cargo build --offline");
    agent_says().1
}

/// What **Keep after restart** shows from now on is another folder on another drive, and the kernel has to know that one, too. In
/// `services/guard/tests/kernel.rs`, that takes milliseconds.
fn is_protected_soon() {
    wait_until(
        Duration::from_secs(5),
        "the kept folder is protected",
        || owner("sh -c ': > .ssh/early'").1.contains("not permitted"),
    );
}

/// The owner's key, a project that wants it, and a repository to push to.
fn is_there_before_the_restart() {
    amber("mkdir -m 700 -p .ssh; mkdir -p .config .local/state");
    for folder in ["~/.ssh", "~/.config", "~/.local/state"] {
        keep(folder);
        if folder == "~/.ssh" {
            is_protected_soon();
        }
    }
    works("ssh-keygen -q -t ed25519 -N '' -f .ssh/work");
    refused("cat .ssh/work");
    // This one stays open to all.
    let config = "Host here\n  HostName localhost\n  User git\n  IdentityFile ~/.ssh/work\n  StrictHostKeyChecking accept-new\n";
    works(&format!("printf %s {} > .ssh/config", quote(config)));
    works(&format!(
        "mkdir -p .config/doma/hosts/vm && echo 'platform = \"x86_64-linux\"' > .config/doma/hosts/vm/hardware.toml && \
         printf %s {} > .config/doma/doma.toml",
        quote(PROFILE)
    ));
    // The balloon that says once what is protected now. The next one would have to wait for it.
    works("mkdir -p .local/state/doma && touch .local/state/doma/knows-protected-files");
}

/// Waits for the balloon with this sentence, and returns the app of its window, which has its number: `notifications.3`.
fn balloon_with(sentence: &str) -> String {
    let mut shown = None;
    wait_until(PATIENCE, sentence, || {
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

pub fn test() {
    machine().start_and_let_it_restart();
    machine().wait_for_unit("multi-user.target");
    machine().wait_for_unit("doma-guard-service.service");
    is_there_before_the_restart();
    restart_and_connect();

    subtest("The key is protected before anybody can sign in");
    machine().wait_for_file("/run/doma-greeter/ready", SOON);
    // A new file beside the key is refused as well, and nobody gets a balloon about that.
    refused("sh -c ': > .ssh/new'");
    sign_in();
    let state = in_session(
        "busctl --json=short call os.doma.Guard /os/doma/Guard os.doma.GuardFiles1 State",
    );
    let state = json(text(&json(&state)["data"][0]));
    assert_eq!(
        (&state["on"], &state["trouble"]),
        (&json!(true), &json!("")),
        "{state}"
    );

    subtest("A build script of an agent gets no key, and git push goes on");
    agent_starts("claude -c '. /etc/agent'");
    let project = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    for (file, text) in [
        ("Cargo.toml", project),
        ("build.rs", SCRIPT),
        ("src/lib.rs", ""),
    ] {
        works(&format!(
            "mkdir -p shop/src; printf %s {} > shop/{file}",
            quote(text)
        ));
    }
    machine().succeed(format!(
        "cp {HOME}/.ssh/work.pub /run/git-keys && chmod 644 /run/git-keys && cd / && \
         runuser -u git -- git init -q --bare -b main /srv/git/notes.git"
    ));
    machine().wait_for_unit("sshd.service");
    works(
        "git init -q -b main notes && cd notes && git config user.name Amber && git config user.email amber@example.org",
    );
    let (code, said) = agent(
        "cd ~/notes && git commit -q --allow-empty -m First && git push -q here:notes.git main",
    );
    assert_eq!(code, 0, "{said}");
    let there = machine()
        .succeed("runuser -u git -- git --git-dir=/srv/git/notes.git log --format=%s main");
    assert_eq!(there.trim(), "First");
    // The last thing here, because its balloon goes by itself after a while.
    let said = builds();
    assert!(said.contains("not permitted"), "{said}");

    subtest("Allow… in the balloon lets the agent through, and nobody else");
    let shown = balloon_with(
        "A build script of the project shop wanted to open ~/.ssh/work. Claude Code had started cargo there.",
    );
    photo("01-balloon");
    click(&shown, named("Allow…"));
    is_asked_soon();
    photo("02-question");
    answers("ret");
    let said = builds();
    assert!(said.contains("it has the key"), "{said}");
    refused("cat .ssh/work");

    subtest("Only the real programs get to it");
    let public = works("cat .ssh/work.pub");
    let made = works("ssh-keygen -y -f .ssh/work");
    assert!(public.starts_with(&made), "{made} isn't {public}");
    works("cp $(readlink -f $(command -v ssh-keygen)) keygen");
    refused("./keygen -y -f .ssh/work");
    refused("unshare -Ur ssh-keygen -y -f .ssh/work");
    // The token of gh.
    works(
        "mkdir -p .config/gh; echo x | gh auth login --with-token || true; gh config set prompt disabled",
    );
    machine().succeed(format!(
        "cd {HOME}/.config/gh && printf 'github.com:\\n    oauth_token: gho_madeup\\n    user: sam\\n' > hosts.yml && chown amber hosts.yml"
    ));
    refused("cat .config/gh/hosts.yml");
    refused("mv .config/gh other");
    assert_eq!(works("gh auth token"), "gho_madeup");

    subtest("A folder is protected in its properties, and Explorer goes on in there");
    works("mkdir -p Taxes && echo 7 > Taxes/sum.txt");
    in_session(format!(
        "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass explorer 1 {HOME} ''"
    ));
    click("explorer", id("explorer.item.Taxes"));
    press("alt-ret");
    click("explorer", id("properties.2"));
    click("explorer", id("properties.protect"));
    click("explorer", id("properties.ok"));
    // The click takes a moment to count.
    wait_until(SOON, "everybody reads what is in Taxes", || {
        owner("cat Taxes/sum.txt").1.contains("not permitted")
    });
    click("explorer", id("explorer.item.Taxes"));
    press("ret");
    shows("explorer", id("explorer.item.sum.txt"));

    subtest(
        "The protection stays while the guard is gone, and without the guard everything is open",
    );
    machine().succeed("systemctl kill -s KILL doma-guard-service");
    refused("cat .ssh/work");
    assert_eq!(works("ssh-keygen -y -f .ssh/work"), made);
    machine().wait_until_succeeds_within("systemctl is-active doma-guard-service", SOON);
    refused("cat .ssh/work");
    machine().succeed("systemctl stop doma-guard-service");
    machine().wait_until_succeeds_within(as_owner(&format!("cat {HOME}/.ssh/work")), SOON);
}
