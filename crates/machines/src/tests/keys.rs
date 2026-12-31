//! Doma Keys and the sign-in (docs/DOMA_KEYS.md, "Sign-in, lock, sign-out"), with the real greetd, PAM, `passwd`, lock screen, guard and systemd. It
//! opens and closes with them, and has the passwords that oo7 had before.
//!
//! `keys_trouble.rs` breaks it. That everything is there after a restart is in `password.rs`. `services/keys/trial` tries far more of this in a
//! smaller machine, and `services/keys/tests` without one.

use doma_machines::agent::*;
use doma_machines::*;

pub const UNIT: &str = "doma-keys.service";

/// So many lines of the service say this since the computer has started.
fn said(line: &str) -> usize {
    journal(UNIT)
        .lines()
        .filter(|one| one.contains(line))
        .count()
}

/// Does something, and waits until the service has said this once more.
pub fn and_it_says(line: &str, what: impl FnOnce()) {
    let before = said(line);
    what();
    wait_until(SOON, &format!("Doma Keys never said \"{line}\""), || {
        said(line) > before
    });
}

pub fn signs_out() {
    in_session(
        "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Leave s sign-out-anyway",
    );
    machine().wait_until_fails_within("pgrep -u amber -x doma-taskbar", SOON);
    greeter();
}

/// `secret-tool` stands for any app that saves a password.
pub fn saves(value: &str) {
    machine().succeed(as_owner(&format!(
        "printf {value} | timeout 40 secret-tool store --label=Mail account mail"
    )));
}

/// An app gets back what it has saved.
pub fn has_saved(value: &str) {
    let look_up = as_owner("timeout 40 secret-tool lookup account mail");
    machine().wait_until_succeeds_within(format!(r#"test "$({look_up})" = {value}"#), SOON);
}

fn locks() {
    press("meta_l-l");
    shows("lock", id("lock.password").is("focused", true));
}

/// Locks the screen, and opens it with this password. Doma Keys may stay open for that, because it waits a second before it closes.
pub fn locks_and_unlocks(password: &str) {
    locks();
    unlocks(password);
}

fn unlocks(password: &str) {
    machine().send_chars(format!("{password}\n"));
    shows("lock", id("lock.password").is("gone", true));
}

/// Doma as it was: oo7 had the passwords of apps, in files that the password of the sign-in opens. An update finds them in the home folder.
fn saved_by_oo7() {
    machine().succeed("loginctl enable-linger amber");
    machine().wait_until_succeeds_within("test -S /run/user/1000/bus", SOON);
    machine().succeed(as_owner(
        "cd; oo7=$(systemctl --user cat oo7-daemon | grep -o '/nix/store/[^ ]*/libexec/oo7-daemon' | tail -1); \
         test -x \"$oo7\"; printf amber > secret; \"$oo7\" --login < secret > /dev/null 2>&1 & echo $! > ~/oo7",
    ));
    machine().wait_until_succeeds_within(
        as_owner("busctl --user status org.freedesktop.secrets"),
        SOON,
    );
    machine().succeed(as_owner(
        "printf from-before | timeout 40 secret-tool store --label=Old application letters",
    ));
    machine().succeed("ls /home/amber/.local/share/keyrings/v1/* && kill $(cat /home/amber/oo7)");
    machine().succeed("rm /home/amber/oo7 /home/amber/secret && loginctl disable-linger amber && loginctl terminate-user amber || true");
    machine().wait_until_fails_within("systemctl is-active -q user@1000", SOON);
}

/// What the Git host on this computer has.
fn pushed() -> String {
    let there = "runuser -u git -- git --git-dir=/srv/git/shop.git log --format=%s main 2>/dev/null || true";
    machine().succeed(there).trim().into()
}

/// A key for a Git host is in Doma Keys and nowhere else. What the owner types needs no window, and a program has to wait for one.
fn a_push_with_and_without_a_question() {
    machine().succeed(as_owner(
        "cd; mkdir -m 700 -p .ssh; ssh-keygen -q -t ed25519 -N '' -C PC -f .ssh/pc; mkdir -p shop; cd shop; git init -q -b main; \
         git config user.name Amber; git config user.email amber@example.org; git remote add origin git@localhost:shop.git; \
         printf 'Host localhost\n  StrictHostKeyChecking accept-new\n  BatchMode yes\n' > ~/.ssh/config; \
         git commit -q --allow-empty -m One",
    ));
    machine().succeed(
        "cp /home/amber/.ssh/pc.pub /run/git-keys && chmod 644 /run/git-keys && cd / && \
         runuser -u git -- git init -q --bare -b main /srv/git/shop.git",
    );
    machine().wait_for_unit("sshd.service");
    // `ssh-add` puts it in, after a question, because a program has started it here. Then its file goes.
    let agent = "SSH_AUTH_SOCK=/run/doma-keys/ssh";
    let begins = |line: &str| {
        machine().succeed("rm -f /home/amber/code");
        machine().succeed(as_owner(&format!(
            "cd ~/shop; ({agent} {line} > ~/said 2>&1; echo $? > ~/code) > /dev/null 2>&1 &"
        )));
    };
    let ends = || {
        let code = machine().wait_until_succeeds_within("grep . /home/amber/code", SOON);
        (
            code.trim().to_owned(),
            machine().succeed("cat /home/amber/said"),
        )
    };
    begins("ssh-add ~/.ssh/pc");
    answers("ret");
    let (code, said) = ends();
    assert_eq!(code, "0", "{said}");
    machine().succeed("rm /home/amber/.ssh/pc");

    begins("git push -q origin main");
    is_asked_soon();
    photo("01-a-push");
    assert_eq!(pushed(), "");
    answers("ret");
    let (code, said) = ends();
    assert_eq!((code.as_str(), pushed().as_str()), ("0", "One"), "{said}");

    // The session has set the agent, so the command is only what somebody types.
    press("meta_l-t");
    wait_for_window("terminal");
    screen_settles();
    machine()
        .send_chars("cd ~/shop && git commit -q --allow-empty -m Two && git push -q origin main\n");
    wait_until(SOON, "what is typed doesn't get there", || {
        assert!(!is_asked(), "a typed push asks");
        pushed() == "Two\nOne"
    });
    machine().send_chars("exit\n");
}

pub fn test() {
    machine().start();
    machine().wait_for_unit("multi-user.target");
    saved_by_oo7();

    subtest("A wrong password never gets to it, and the right one makes it");
    greeter();
    machine().send_chars("ember\n");
    shows(
        "greeter",
        id("greeter.message").is("value", "wrong").user("greeter"),
    );
    assert_eq!(said("Signed in"), 0);
    assert_eq!(machine().succeed("ls -A /var/lib/doma-keys"), "");
    start_fresh();
    wait_for_line(UNIT, "Signed in: Open");
    saves("sesame");
    has_saved("sesame");

    subtest("What oo7 had goes to the app whose name fits, without a question");
    // The desk has handed over the files of oo7, although nobody else may open them. `secret-tool` itself is only a tool of whoever starts it, so
    // this is one with a name of its own.
    machine().succeed(as_owner(
        "cp $(readlink -f $(command -v secret-tool)) ~/letters",
    ));
    let look_up = as_owner("timeout 40 ~/letters lookup application letters");
    machine().wait_until_succeeds_within(format!(r#"test "$({look_up})" = from-before"#), SOON);

    subtest("The guard knows its window, and nobody else sees what is copied");
    in_session(
        "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass keys 0 ''",
    );
    // To a window that isn't Doma's own, it shows nothing at all.
    shows("keys", id("keys.empty"));
    close("keys", id("keys.empty"));
    // A program that comes to the socket for the parts of the desktop.
    in_session(
        "sh -c 'WAYLAND_DISPLAY=/run/user/$(id -u)/doma/wayland-shell timeout 5 wl-paste --watch true; test $? -eq 1'",
    );

    subtest("A push asks if a program wants it, and not if somebody types it");
    a_push_with_and_without_a_question();

    subtest("It locks with the screen, and stays open when it is killed");
    // Whoever unlocks the screen within the first second finds it open, and this test can be that fast.
    and_it_says("Locked", locks);
    and_it_says("The screen is unlocked: Open", || {
        unlocks("amber");
    });
    and_it_says("It was open, and it is open again", || {
        machine().succeed(format!("systemctl kill -s KILL {UNIT}"));
    });
    // The desk hands over the session bus again.
    has_saved("sesame");
    let journal = journal(UNIT);
    let shows_no_password = !journal.contains("sesame") && !journal.contains("amber");
    assert!(shows_no_password, "a password is in the journal");

    subtest("A new password opens it from then on");
    and_it_says("A new password", || {
        machine().succeed(as_owner(
            "printf 'amber\\nhorse\\nhorse\\n' | /run/wrappers/bin/passwd",
        ));
    });
    and_it_says("Signed out", signs_out);
    and_it_says("Signed in: Open", || sign_in_with("horse"));
    has_saved("sesame");
}
