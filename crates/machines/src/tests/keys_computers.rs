//! Doma Keys on two computers (docs/DOMA_KEYS.md, "The 24 words"). What somebody puts in on `desktop` is on `laptop`, which has nothing but the
//! repository of the profile and the words. The Git host in between has a real `sshd`, and can read nothing of it.
//!
//! Every step is tried without a machine, too: `services/keys/tests/travel.rs` has two computers that exchange files, also after one of them
//! has got the name of the other one, and so has `crates/vault/tests/two_computers.rs`. That nobody is asked twice after typing the words is in
//! `apps/keys/src/profile/tests.rs`.

use doma_machines::agent::answers;
use doma_machines::*;

const VALUE: &str = "made-up-value-42";
const REPOSITORY: &str = "/srv/git/amber/profile.git";

/// A paper that everybody knows. It belongs to nobody.
fn paper() -> String {
    format!("{}vote", "zoo ".repeat(23))
}

/// Has the Git host say this as the user of all repositories.
fn git_host(command: &str) -> String {
    let command = format!("export HOME=/srv/git; cd; {command}");
    let printed =
        machine_named("home").succeed(format!("runuser -u git -- bash -euc {}", quote(&command)));
    printed.trim().into()
}

/// Lets this computer in at the Git host, and puts a setup for it there, as if it had pushed one before it was installed anew. The system was made
/// from the same one, so nothing has to be built.
fn is_expected(name: &str, address: &str) {
    machine().succeed(as_owner(&format!(
        "mkdir -m 700 -p ~/.ssh && ssh-keygen -q -t ed25519 -N '' -C doma-{name} -f ~/.ssh/doma_ed25519"
    )));
    let key = machine().succeed("cat /home/amber/.ssh/doma_ed25519.pub");
    let lock = machine().succeed("cat /run/current-system/doma/flake.lock");
    let profile = format!(
        "schema = 1\nname = \"Installed\"\nbuild = \"1.0\"\n\n[account]\nname = \"amber\"\nfull-name = \"Amber\"\n\n\
         [services]\nbluetooth = false\n\n[system]\ntime-zone = \"Europe/Lisbon\"\n\n[git]\nprivate = \"{address}\"\n"
    );
    let home = machine_named("home");
    home.succeed(format!("echo {} >> /run/git-keys", quote(key.trim())));
    home.write_file("/run/doma.toml", profile.as_bytes());
    home.write_file("/run/flake.lock", lock.as_bytes());
    // Only one computer is in there at a time, or Doma would ask which one this is.
    git_host(&format!(
        "rm -rf work && git clone -q {REPOSITORY} work 2>/dev/null && cd work && rm -rf hosts && mkdir -p hosts/{name} && \
         cat /run/doma.toml > hosts/{name}/doma.toml && cat /run/flake.lock > hosts/{name}/flake.lock && \
         cat /proc/sys/kernel/random/uuid > hosts/{name}/installation && git add --all && \
         git -c user.name=Amber -c user.email=amber@example.org commit -q -m 'Set up {name}' && git push -q origin HEAD:main"
    ));
}

/// Somebody opens the repository on a computer without a profile.
fn opens_the_repository(address: &str) {
    click("welcome", id("welcome.open-profile"));
    write_into("about", id("source.address"), address);
    click("about", id("source.go"));
    click("about", id("use.confirm"));
    // Nobody has to wait for anything else in this window.
    machine().wait_until_succeeds_within("test -s /home/amber/.local/state/doma/local.toml", SOON);
}

fn opens_the_page(page: &str) {
    in_session(format!(
        "busctl --user -- call os.doma.Session /os/doma/Session os.doma.Session1 Open sass keys 1 --page={page} ''"
    ));
}

/// `doma keys`, as a program of the owner starts it.
fn keys(line: &str) -> String {
    machine().succeed(as_owner(&format!("cd; doma keys {line}")))
}

fn types_the_words() {
    click("keys", id("computers.words"));
    // A computer without a paper asks first whether there is one, and takes a moment to find that out.
    let mut asks = false;
    wait_until(SOON, "nobody wants the words", || {
        asks = is_there("words.have");
        asks || is_there("words.field")
    });
    if asks {
        click("keys", id("words.have"));
    }
    write_into("keys", id("words.field"), &paper());
    click("keys", id("words.next"));
}

/// Whether a window shows this control right now.
fn is_there(control: &str) -> bool {
    let tree = screen(json!({ "do": "tree" })).to_string();
    tree.contains(&format!("\"{control}\""))
}

/// The window has done what it was asked for, and says so. Nobody was asked a second time by the profile service.
fn is_done(what: &str) {
    let title = id("words.what").is("name", what);
    shows("keys", title.patience(PATIENCE));
    let asked = windows().iter().any(|window| window["app"] == "confirm");
    assert!(!asked, "the profile service doesn't believe Doma Keys");
}

/// Everything that the Git host has, also what no version has any more, has these words in it somewhere.
fn the_git_host_can_read(words: &str) -> bool {
    let found =
        machine_named("home").execute(&format!("grep -aqF {} /run/everything", quote(words)));
    assert!(
        found.0 < 2,
        "nobody can look at what the Git host has: {}",
        found.1
    );
    found.0 == 0
}

pub fn test() {
    let (home, desktop, laptop) = (
        machine_named("home"),
        machine_named("desktop"),
        machine_named("laptop"),
    );
    let address = format!("git@{}:amber/profile.git", fact("git host"));

    start_all();
    home.wait_for_unit("sshd.service");
    home.succeed("install -m 644 /dev/null /run/git-keys && install -d -o git /run/said");
    git_host(&format!(
        "git init --quiet --bare --initial-branch=main {REPOSITORY}"
    ));
    // It signs in while the other one is busy.
    at(&laptop);
    greeter();
    machine().send_chars("amber\n");

    subtest("A program puts something in on the desktop, after a click");
    at(&desktop);
    greeter();
    is_expected("desktop", &address);
    sign_in();
    is_online();
    opens_the_repository(&address);
    machine().succeed(as_owner(&format!(
        "cd; (printf {VALUE} | doma keys add 'Claude API' > said 2>&1; echo $? > code) > /dev/null 2>&1 &"
    )));
    answers("ret");
    let code = machine().wait_until_succeeds_within("grep . /home/amber/code", SOON);
    let said = machine().succeed("cat /home/amber/said");
    assert_eq!(code.trim(), "0", "{said}");

    subtest("The words of a paper, and the owner says that nobody else reads the repository");
    opens_the_page("computers");
    types_the_words();
    answers("ret");
    is_done("Your 24 words open everything here now");
    machine().screenshot("01-the-words");
    click("keys", id("words.close"));
    // A server that only speaks SSH can't be asked whether everybody may read it.
    click("keys", id("computers.only-i"));

    subtest("It leaves the computer sealed");
    // By itself, half a minute after the last change. When the screen is unlocked, it looks at once.
    press("meta_l-l");
    shows("lock", id("lock.password").is("focused", true));
    machine().send_chars("amber\n");
    shows("lock", id("lock.password").is("gone", true));
    wait_until(PATIENCE, "it never got to the Git host", || {
        keys("status").contains("Your other computers have the same entries.")
    });
    let files = git_host(&format!(
        "git -C {REPOSITORY} ls-tree -r --name-only refs/doma/keys"
    ));
    assert!(files.contains("entries/"), "{files}");
    // Neither in a name nor in what is inside, also in no earlier version. It can read the message of a commit.
    git_host(&format!(
        "git -C {REPOSITORY} cat-file --batch-all-objects --batch > /run/said/everything"
    ));
    home.succeed("mv /run/said/everything /run/everything");
    assert!(the_git_host_can_read("Set up desktop"));
    for secret in [VALUE, "Claude API", "zoo zoo"] {
        assert!(
            !the_git_host_can_read(secret),
            "the Git host can read {secret}"
        );
    }

    subtest("A new laptop opens the repository, and has found the entries of the desktop");
    at(&laptop);
    desktop_is_up("amber");
    is_expected("laptop", &address);
    is_online();
    opens_the_repository(&address);
    wait_until(PATIENCE, "nobody has found the entries", || {
        keys("status").contains("has entries in your repository")
    });
    assert!(!keys("list").contains("Claude API"));

    subtest("The words of the paper bring them here, after the owner has seen whose they are");
    opens_the_page("computers");
    types_the_words();
    click("keys", id("words.mine"));
    is_done("This computer has the same entries now");
    machine().screenshot("02-they-are-here");
    wait_until(PATIENCE, "the entry isn't here", || {
        keys("list").contains("Claude API")
    });
}
