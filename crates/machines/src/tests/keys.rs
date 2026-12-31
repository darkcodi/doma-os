    // The journal has no room for what the service says, but an app gets its password only once it is open.
    sign_in_with("horse");
    has_saved//! Doma Keys and the sign-in (docs/DOMA_KEYS.md, "Sign-in, lock, sign-out"), with the real greetd, PAM, `passwd`, lock screen and systemd. It
//! opens and closes with them. **And whatever is wrong with it, nobody is locked out.**
//!
//! `services/keys/trial` tries the same in a smaller machine, which is made in a minute.

use doma_machines::*;

const UNIT: &str = "doma-keys.service";
const FOLDER: &str = "/var/lib/doma-keys";

/// So many lines of the service say this since the computer has started.
fn said(line: &str) -> usize {
    journal(UNIT)
        .lines()
        .filter(|one| one.contains(line))
        .count()
}

/// Does something, and waits until the service has said this once more.
fn and_it_says(line: &str, what: impl FnOnce()) {
    let before = said(line);
    what();
    wait_until(SOON, &format!("Doma Keys never said \"{line}\""), || {
        said(line) > before
    });
}

fn signs_out() {
    in_session(
        "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Leave s sign-out-anyway",
    );
    machine().wait_until_fails_within("pgrep -u amber -x doma-taskbar", SOON);
    greeter();
}

fn as_amber(command: &str) -> String {
    format!(
        "runuser -u amber -- env DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus timeout 40 {command}"
    )
}

/// An app gets back what it has saved.
fn has_saved(value: &str) {
    let look_up = as_amber("secret-tool lookup account mail");
    machine().wait_until_succeeds_within(format!(r#"test "$({look_up})" = {value}"#), SOON);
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

const WINDOW: &str = "pgrep -u doma-question -x doma-question";

/// Waits for the window of the guard, and presses this key until it is gone. In the first moment, keys do nothing there.
fn answers(key: &str, picture: &str) {
    machine().wait_until_succeeds_within(WINDOW, SOON);
    photo(picture);
    wait_until(SOON, &format!("the window doesn't take {key}"), || {
        std::thread::sleep(Duration::from_secs(2));
        if machine().execute(WINDOW).0 == 0 {
            press(key);
        }
        std::thread::sleep(Duration::from_millis(500));
        machine().execute(WINDOW).0 != 0
    });
}

/// What the Git host on this computer has.
fn pushed() -> String {
    let there =
        "runuser -u git -- git --git-dir=/srv/git/shop.git log --format=%s main 2>/dev/null || true";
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
        let code = machine().wait_until_succeeds_within("cat /home/amber/code", SOON);
        (
            code.trim().to_owned(),
            machine().succeed("cat /home/amber/said"),
        )
    };
    begins("ssh-add ~/.ssh/pc");
    answers("ret", "03-a-key-goes-in");
    let (code, said) = ends();
    assert_eq!(code, "0", "{said}");
    machine().succeed("rm /home/amber/.ssh/pc");

    begins("git push -q origin main");
    answers("esc", "04-a-push");
    let (code, said) = ends();
    assert_ne!(code, "0", "a no lets it push: {said}");
    assert_eq!(pushed(), "");
    begins("git push -q origin main");
    answers("ret", "05-the-same-push");
    let (code, said) = ends();
    assert_eq!((code.as_str(), pushed().as_str()), ("0", "One"), "{said}");

    // The session has set the agent, so the command is only what somebody types.
    press("meta_l-t");
    wait_for_window("terminal");
    screen_settles();
    machine()
        .send_chars("cd ~/shop && git commit -q --allow-empty -m Two && git push -q origin main\n");
    wait_until(SOON, "what is typed doesn't get there", || {
        assert_ne!(machine().execute(WINDOW).0, 0, "a typed push asks");
        pushed() == "Two\nOne"
    });
    machine().send_chars("exit\n");
    let log = in_session("doma keys status");
    assert!(log.contains("Doma Keys is open."), "{log}");
}

/// The unit runs something else than the service.
fn instead(command: &str) {
    machine().succeed(format!(
        "mkdir -p /run/systemd/system/{UNIT}.d && \
         printf '[Service]\\nType=simple\\nExecStart=\\nExecStart={command}\\n' > /run/systemd/system/{UNIT}.d/instead.conf && \
         systemctl daemon-reload && systemctl restart {UNIT} || true"
    ));
}

fn as_before() {
    machine().succeed(format!(
        "rm -r /run/systemd/system/{UNIT}.d && systemctl daemon-reload && systemctl reset-failed {UNIT} && \
         systemctl restart doma-keys-sign-in.socket doma-keys-owner.socket {UNIT}"
    ));
}

/// Nobody can look into the window, so only the real guard can say that it is Doma's own: to Doma Keys, which shows it nothing otherwise, and
/// to the profile service, which would have the owner asked. `tests/cases/keys/new.toml` does the same without a machine, and without a guard.
fn the_window_is_believed() {
    in_session(
        "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass keys 0 ''",
    );
    shows("keys", id("keys.empty"));
    click("keys", id("keys.new"));
    click("keys", id("keys.new.note"));
    shows("keys", id("keys.editor.title").is("focused", true));
    machine().send_chars("Garden gate");
    write_into("keys", id("keys.editor.note"), "made-up digits");
    click("keys", id("keys.editor.save"));
    // The first entry leads to the 24 words, and this computer has none.
    click("keys", id("words.close"));
    shows("keys", id("keys.title").is("name", "Garden gate"));
    photo("00-first-entry");

    click("keys", id("keys.menu.tools"));
    click("keys", id("keys.options"));
    shows("keys", id("options.closes").is("disabled", false));
    click("keys", id("options.closes"));
    click("keys", id("options.ok"));
    let is_in = "This is in your profile, and counts once you activate it.";
    shows("keys", id("options.note").is("name", is_in));
    let asks = windows().iter().any(|window| window["app"] == "confirm");
    assert!(
        !asks,
        "the owner is asked about a click in Doma's own window"
    );
    click("keys", id("options.close"));
    close("keys", id("keys.title"));

    // Search knows the names of all entries, so it only belongs to the real desktop, and believes that it is there.
    in_session("pgrep -x doma-search");
    // Another program of the owner comes to the socket for the parts, and can't listen to what somebody copies. Before, this waited for ever.
    in_session(
        "sh -c 'WAYLAND_DISPLAY=/run/user/$(id -u)/doma/wayland-shell timeout 5 wl-paste --watch true; test $? -eq 1'",
    );
}

pub fn test() {
    machine().start();
    started();

    subtest("Before the update, oo7 has the passwords of apps");
    saved_by_oo7();

    subtest("A wrong password never gets to it, and the right one makes it");
    greeter();
    machine().send_chars("ember\n");
    shows(
        "greeter",
        id("greeter.message").is("value", "wrong").user("greeter"),
    );
    assert_eq!(said("Signed in"), 0);
    assert_eq!(machine().succeed(format!("ls -A {FOLDER}")), "");
    start_fresh();
    wait_for_line(UNIT, "Signed in: Open");
    machine().succeed(as_amber(
        "sh -c 'printf sesame | secret-tool store --label=Mail account mail'",
    ));
    has_saved("sesame");
    // The desk has handed over the files of oo7, although nobody else may open them. An app whose name fits gets its password back without a
    // question. `secret-tool` itself is only a tool of whoever starts it, so this is one with a name of its own.
    machine().succeed(as_owner("cp $(readlink -f $(command -v secret-tool)) ~/letters"));
    machine().wait_until_succeeds_within(
        format!(
            r#"test "$({})" = from-before"#,
            as_amber("/home/amber/letters lookup application letters")
        ),
        SOON,
    );

    subtest("The window shows what is in it, and changes the profile without a question");
    the_window_is_believed();

    subtest("A push asks if a program wants it, and not if somebody types it");
    a_push_with_and_without_a_question();

    subtest("The screen locks and opens again, and apps go on meanwhile");
    and_it_says("Locked", || press("meta_l-l"));
    has_saved("sesame");
    press("spc");
    shows("lock", id("lock.password").is("focused", true));
    and_it_says("The screen is unlocked: Open", || {
        machine().send_chars("amber\n");
    });
    shows("lock", id("lock.password").is("gone", true));

    subtest("It stays open while it is replaced, killed, and in a switch to another system");
    let again = "It was open, and it is open again";
    and_it_says(again, || {
        machine().succeed(format!("systemctl restart {UNIT}"));
    });
    and_it_says(again, || {
        machine().succeed(format!("systemctl kill -s KILL {UNIT}"));
    });
    and_it_says(again, || {
        machine()
            .succeed("/run/current-system/specialisation/newer/bin/switch-to-configuration test");
    });
    // The desk hands over the session bus again.
    has_saved("sesame");
    let shows_no_password = !journal(UNIT).contains("sesame") && !journal(UNIT).contains("amber");
    assert!(shows_no_password, "a password is in the journal");

    subtest("1Password can be turned on, and nothing of it runs before that");
    machine().succeed("systemctl is-active doma-keys-1password.socket");
    machine().succeed("! systemctl is-active -q doma-keys-1password.service");
    // Started by the session, and known to the guard.
    wait_for_line(UNIT, "The way to the app of 1Password is there");

    subtest("Without the part on the desktop, it still hears that the screen is locked");
    // It starts again by itself, so it may do that only afterwards.
    and_it_says("Locked", || {
        machine().succeed("pkill -KILL -x doma-keys-desk");
        press("meta_l-l");
    });
    press("spc");
    shows("lock", id("lock.password").is("focused", true));
    and_it_says("The screen is unlocked: Open", || {
        machine().send_chars("amber\n");
    });

    subtest("A new password opens it from then on");
    and_it_says("A new password", || {
        machine().succeed(as_amber(
            "sh -c 'printf \"amber\\nhorse\\nhorse\\n\" | /run/wrappers/bin/passwd'",
        ));
    });
    and_it_says("Signed out", signs_out);
    and_it_says("Signed in: Open", || sign_in_with("horse"));
    has_saved("sesame");

    subtest("The computer starts anew, and everything is there");
    machine().succeed("sync");
    restart();
    sign_in_with("horse");
    wait_for_line(UNIT, "Signed in: Open");
    has_saved("sesame");
    let names = in_session("doma keys list");
    assert!(names.contains("PC"), "{names}");

    subtest(
        "Turned off in the profile: the ways for programs are gone, and apps keep their passwords",
    );
    machine().succeed("/run/current-system/specialisation/off/bin/switch-to-configuration test");
    machine().succeed("! test -e /run/doma-keys/gh");
    has_saved("sesame");
    let names = in_session("doma keys list");
    assert!(names.contains("PC"), "{names}");
    machine().succeed("/run/booted-system/bin/switch-to-configuration test");
    machine().wait_until_succeeds_within("test -e /run/doma-keys/gh", SOON);
    has_saved("sesame");

    subtest(
        "Changed by root while it is closed: the new one signs in, and Doma Keys asks for the old one",
    );
    and_it_says("Signed out", signs_out);
    machine().succeed("printf 'mule\\nmule\\n' | passwd amber");
    and_it_says("Signed in: OtherPassword", || sign_in_with("mule"));
    wait_for_window("keys");
    photo("01-other-password");
    and_it_says("Signed out", signs_out);
    machine().succeed("printf 'horse\\nhorse\\n' | passwd amber");

    subtest("It hangs, it can't start, and it isn't there: each time, somebody signs in");
    for command in [
        "/run/current-system/sw/bin/sleep infinity",
        "/run/current-system/sw/bin/false",
    ] {
        instead(command);
        sign_in_with("horse");
        // The lock screen hands the password over, too, and waits for 3 seconds at most.
        press("meta_l-l");
        press("spc");
        shows("lock", id("lock.password").is("focused", true));
        machine().send_chars("horse\n");
        shows("lock", id("lock.password").is("gone", true));
        signs_out();
    }
    machine().succeed("systemctl stop doma-keys-sign-in.socket doma-keys-owner.socket");
    machine().succeed("rm -f /run/doma-keys/sign-in /run/doma-keys/owner");
    sign_in_with("horse");
    signs_out();
    as_before();
    and_it_says("Signed in: Open", || sign_in_with("horse"));

    for (how, breaks) in [
        ("deleted", "rm"),
        ("empty", "truncate -s 0"),
        ("cut off", "truncate -s 100"),
    ] {
        subtest(format!("The file with what opens it is {how}"));
        and_it_says("Signed out", signs_out);
        machine().succeed(format!(
            "{breaks} {FOLDER}/slots.json && systemctl restart {UNIT}"
        ));
        and_it_says("Signed in: Open", || sign_in_with("horse"));
        has_saved("sesame");
    }

    subtest("A full disk");
    and_it_says("Signed out", signs_out);
    // Zeros would take hours, because the disk packs them.
    machine().succeed(
        "cd /persistent && mkdir full && n=0 && for size in 512M 64M 4M 256K 16K 4K; do \
         while fallocate -l $size full/$n 2>/dev/null; do n=$((n + 1)); done; done; \
         ! head -c 300K /dev/urandom > full/last; sync",
    );
    and_it_says("Signed in: Open", || sign_in_with("horse"));
    has_saved("sesame");
    machine().succeed("rm -r /persistent/full && sync");

    subtest("Both files are gone: somebody signs in, and nothing is made anew over what is there");
    and_it_says("Signed out", signs_out);
    machine().succeed(format!(
        "rm {FOLDER}/slots.json {FOLDER}/slots.last.json && systemctl restart {UNIT}"
    ));
    let entries = format!("cd {FOLDER} && find . -type f -exec sha256sum {{}} + | sort");
    let before = machine().succeed(&entries);
    and_it_says("Signed in: Damaged", || sign_in_with("horse"));
    wait_for_window("keys");
    photo("02-damaged");
    assert_eq!(machine().succeed(&entries), before);

    subtest("The next start is as every other");
    restart();
    sign_in_with("horse");
}
