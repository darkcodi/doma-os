//! Doma Keys on two computers (docs/DOMA_KEYS.md, "The 24 words"). What somebody puts in on `desktop` is on `laptop`, which has nothing but the
//! repository of the profile and the words. The Git host in between has a real `sshd`, and can read nothing of it.

use super::story::{git_host, show_git_host_the_key};
use doma_machines::*;

/// A paper that everybody knows. It belongs to nobody.
fn paper() -> String {
    format!("{}art", "abandon ".repeat(23))
}

const WINDOW: &str = "pgrep -u doma-question -x doma-question";
const VALUE: &str = "made-up-value-42";

fn opens_the_page(page: &str) {
    in_session(format!(
        "busctl --user -- call os.doma.Session /os/doma/Session os.doma.Session1 Open sass keys 1 --page={page} ''"
    ));
}

/// Somebody clicks **Allow** in the window of the guard. In the first moment, keys do nothing there.
fn allows(picture: &str) {
    machine().wait_until_succeeds_within(WINDOW, SOON);
    photo(picture);
    wait_until(SOON, "the window doesn't take Enter", || {
        std::thread::sleep(Duration::from_secs(2));
        if machine().execute(WINDOW).0 == 0 {
            press("ret");
        }
        std::thread::sleep(Duration::from_millis(500));
        machine().execute(WINDOW).0 != 0
    });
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

/// The window has done what it was asked for, and says so.
fn is_done(what: &str) {
    let title = id("words.what").is("name", what);
    shows("keys", title.patience(PATIENCE));
}

/// Everything that the Git host has, also what no version has any more, has these words in it somewhere.
fn the_git_host_can_read(words: &str) -> bool {
    let everything = git_host(
        "cat-file --batch-all-objects --batch > /run/everything && wc -c < /run/everything",
    );
    log(&format!("the Git host has {everything} bytes"));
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
    let repository = format!("git@{}:amber/profile.git", fact("git host"));

    home.start();
    home.wait_for_unit("sshd.service");
    home.succeed(
        "runuser -u git -- git init --quiet --bare --initial-branch=main /srv/git/amber/profile.git",
    );
    home.succeed("touch /run/git-keys");
    at(&desktop);
    desktop.start_and_let_it_restart();
    started_after(1);

    subtest("A profile with a private repository");
    start_fresh();
    show_git_host_the_key();
    click("settings", id("settings.git.private"));
    machine().send_chars(format!("{repository}\n"));
    machine()
        .wait_until_succeeds_within(format!("grep -F {repository} {}", profile_file()), PATIENCE);
    close_page();
    commit("Connect my repository");
    // The taskbar only has its sign for this while there is something to commit.
    open_app("changes");
    click("changes", id("changes.push"));
    shows(
        "changes",
        id("changes.not-pushed").is("name", "Pushed just now."),
    );
    close("changes", id("changes.message"));

    subtest("The words of a paper, and the owner says that nobody else reads the repository");
    opens_the_page("computers");
    types_the_words();
    allows("01-the-words");
    is_done("Your 24 words open everything here now");
    click("keys", id("words.close"));
    // A server that only speaks SSH can't be asked whether everybody may read it.
    click("keys", id("computers.only-i"));
    photo("02-computers");
    click("keys", id("computers.close"));

    subtest("A program puts something in, after a click, and it leaves the computer sealed");
    machine().succeed(as_owner(&format!(
        "cd; (printf {VALUE} | doma keys add 'Claude API' > said 2>&1; echo $? > code) > /dev/null 2>&1 &"
    )));
    allows("03-something-new");
    let code = machine().wait_until_succeeds_within("cat /home/amber/code", SOON);
    assert_eq!(
        code.trim(),
        "0",
        "{}",
        machine().succeed("cat /home/amber/said")
    );
    // Two minutes pass between two times that something goes there.
    wait_until(2 * PATIENCE, "it never got to the Git host", || {
        keys("status").contains("Your other computers have the same entries.")
    });
    let files = git_host("ls-tree -r --name-only refs/doma/keys");
    assert!(files.contains("entries/"), "{files}");
    // Neither in a name nor in what is inside, also in no earlier version. It can read the message of a commit.
    assert!(the_git_host_can_read("Connect my repository"));
    for secret in [VALUE, "Claude API", "abandon abandon"] {
        assert!(
            !the_git_host_can_read(secret),
            "the Git host can read {secret}"
        );
    }
    desktop.shutdown();

    subtest("A new laptop opens the repository, and has found the entries of the desktop");
    at(&laptop);
    forget_starts();
    laptop.start_and_let_it_restart();
    started_after(1);
    sign_in();
    shows("welcome", id("welcome.open-profile"));
    show_git_host_the_key();
    close_page();
    click("welcome", id("welcome.open-profile"));
    write_into("about", id("source.address"), &repository);
    click("about", id("source.go"));
    shows(
        "about",
        id("use.confirm").is("disabled", false).patience(SOON),
    );
    click("about", id("use.confirm"));
    shows("about", id("use.show-changes").patience(BUILD));
    close("about", id("use.cancel"));
    wait_until(PATIENCE, "nobody has found the entries", || {
        keys("status").contains("has entries in your repository")
    });
    assert!(!keys("list").contains("Claude API"));

    subtest("The words of the paper bring them here, after the owner has seen whose they are");
    opens_the_page("computers");
    types_the_words();
    click("keys", id("words.mine"));
    is_done("This computer has the same entries now");
    photo("04-they-are-here");
    click("keys", id("words.close"));
    click("keys", id("computers.close"));
    wait_until(PATIENCE, "the entry isn't here", || {
        keys("list").contains("Claude API")
    });
    machine().succeed(as_owner(
        "cd; (doma keys get 'Claude API' > said 2>&1; echo $? > code) > /dev/null 2>&1 &",
    ));
    allows("05-its-value");
    let code = machine().wait_until_succeeds_within("cat /home/amber/code", SOON);
    let said = machine().succeed("cat /home/amber/said");
    assert_eq!((code.trim(), said.trim()), ("0", VALUE));

    subtest("After a restart it opens with the password of the laptop");
    machine().succeed("sync");
    restart_and_connect();
    started();
    sign_in();
    wait_for_line("doma-keys.service", "Signed in: Open");
    log(&keys("status"));
    wait_until(PATIENCE, "the entry isn't here any more", || {
        keys("list").contains("Claude API")
    });
}
