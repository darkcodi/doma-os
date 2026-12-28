//! Another password in Users and Passwords, as its owner does it. The power fails right before the disk has the new one, and
//! then the old one signs in. The second time all of it goes well: the new one unlocks the screen, signs in after a restart,
//! and opens the passwords that apps have saved, also when the power fails right after the change.

use doma_machines::*;

const HASH: &str = "/persistent/doma/accounts/amber.hash";
const NEW: &str = "correct horse";

/// Fills in all three fields and clicks on **OK**.
fn change(old: &str, new: &str) {
    click("settings", id("settings.users.password"));
    shows("settings", id("settings.users.old").is("focused", true));
    for text in [old, new, new] {
        machine().send_chars(format!("{text}\t"));
    }
    shows("settings", id("settings.users.ok").is("disabled", false));
    click("settings", id("settings.users.ok"));
}

fn as_amber(command: &str) -> String {
    format!(
        "runuser -u amber -- env DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus timeout 20 {command}"
    )
}

/// Where Control Panel looks whether the passwords of apps have followed, as `apps/lock/src/saved.rs` finds it.
fn looked_for_in() -> String {
    let settings = wait_for_window("settings");
    let environment =
        machine().succeed(format!(r"tr '\0' '\n' < /proc/{}/environ", settings["pid"]));
    let named = |name: &str| environment.lines().find_map(|line| line.strip_prefix(name));
    let data = named("XDG_DATA_HOME=").map(String::from);
    let data = data.or_else(|| Some(format!("{}/.local/share", named("HOME=")?)));
    data.expect("Control Panel has no home folder") + "/keyrings/v1/"
}

/// Every file that oo7 has, wherever it is: its path, which file it is and when it was written, and what is in it.
fn keyrings() -> Vec<[String; 3]> {
    let found = machine().succeed(
        r#"find /home/amber -name '*.keyring' | while read -r file; do
             echo "$file|$(stat -c '%i %y' "$file")|$(sha256sum < "$file")"; done"#,
    );
    let parts = |line: &str| {
        let mut parts = line.splitn(3, '|').map(String::from);
        [(); 3].map(|()| parts.next().unwrap_or_default())
    };
    found.lines().map(parts).collect()
}

/// Waits until oo7 hands out what an app has saved. It opens its files with the password of the sign-in.
fn has_saved(account: &str, password: &str) {
    let look_up = as_amber(&format!("secret-tool lookup account {account}"));
    machine().wait_until_succeeds_within(format!(r#"test "$({look_up})" = {password}"#), SOON);
}

pub fn test() {
    machine().start();
    started();
    start_fresh();
    let old = machine().succeed(format!("cat {HASH}"));
    machine().succeed(as_amber(
        "sh -c 'printf sesame | secret-tool store --label=Mail account mail'",
    ));

    subtest("A wrong old password changes nothing");
    open_page("Users and Passwords");
    change("ember", NEW);
    shows(
        "settings",
        id("settings.users.wrong").is("name", "The old password isn't right"),
    );
    photo("01-wrong");
    assert_eq!(machine().succeed(format!("cat {HASH}")), old);
    press("esc");

    subtest("The power fails before the disk has the new one, and the old one signs in");
    // Its window says until then that both have to be remembered.
    machine().succeed(
        "mkdir -p /run/systemd/system/doma-keep-password.service.d && cd $_ && \
         printf '[Service]\\nTimeoutStartSec=infinity\\nExecStartPre=/run/current-system/sw/bin/sleep infinity\\n' > slow.conf && \
         systemctl daemon-reload",
    );
    // Only the password is on its way when the power goes.
    machine().succeed("sync");
    change("amber", NEW);
    shows(
        "settings",
        id("settings.users.step")
            .is(
                "name",
                "Storing it for the next start. Until this is done, remember both.",
            )
            .patience(SOON),
    );
    photo("02-storing");
    assert_eq!(machine().succeed(format!("cat {HASH}")), old);
    machine().crash();
    machine().start();
    started();
    sign_in();
    // The disk has neither of the two, so they still belong together.
    has_saved("mail", "sesame");

    subtest("The second time, it is stored before the window says so");
    open_page("Users and Passwords");
    let (folder, before) = (looked_for_in(), keyrings());
    assert!(
        !before.is_empty() && before.iter().all(|[path, ..]| path.starts_with(&folder)),
        "Control Panel looks in {folder}, and oo7 has {before:?}"
    );
    change("amber", NEW);
    shows(
        "settings",
        id("settings.users.ended")
            .is(
                "name",
                "Your password is changed. Doma has tried it, and it signs you in.",
            )
            .patience(SOON),
    );
    // The passwords of apps have followed, too. Otherwise it would say so.
    shows(
        "settings",
        id("settings.users.ended.more").is("name", "It is stored for the next start, too."),
    );
    photo("03-done");
    let after = keyrings();
    for [path, written, inside] in &before {
        let now = after.iter().find(|[now, ..]| now == path);
        let [_, written_now, inside_now] = now.unwrap_or_else(|| panic!("{path} is gone"));
        assert!(
            written != written_now && inside != inside_now,
            "{path} hasn't followed: {before:?}, {after:?}"
        );
    }
    // Nothing else may have to happen after these words.
    machine().crash();
    machine().start();
    started();

    subtest("The old one opens nothing any more, and the new one signs in");
    greeter();
    machine().send_chars("amber\n");
    shows(
        "greeter",
        id("greeter.message").is("value", "wrong").user("greeter"),
    );
    sign_in_with(NEW);
    assert_ne!(machine().succeed(format!("cat {HASH}")), old);
    has_saved("mail", "sesame");

    subtest("The name and a picture show on the lock screen, and the new password unlocks it");
    open_page("Users and Passwords");
    click("settings", id("settings.users.name"));
    press("ctrl-a");
    machine().send_chars("Amber Ito\t");
    shows(
        "settings",
        id("settings.users.of").is("name", "Password for Amber Ito"),
    );
    click("settings", id("settings.users.picture"));
    click("settings", id("settings.users.picture.lighthouse"));
    shows(
        "settings",
        id("settings.users.picture.lighthouse").is("checked", true),
    );
    press("esc");
    machine().wait_until_succeeds("grep -q lighthouse /persistent/doma/greeter/greeter.json");
    press("meta_l-l");
    // The space bar only brings the dialog.
    press("spc");
    shows("lock", id("lock.password").is("focused", true));
    shows("lock", id("lock.who").is("value", "Amber Ito"));
    shows("lock", id("lock.picture-of").is("name", "Lighthouse"));
    photo("04-locked");
    machine().send_chars(format!("{NEW}\n"));
    shows("lock", id("lock.password").is("gone", true));

    subtest("An ordinary change takes the passwords of apps along");
    machine().succeed(as_amber(
        "sh -c 'printf open | secret-tool store --label=Chat account chat'",
    ));
    change(NEW, "amber");
    shows("settings", id("settings.users.ended").patience(SOON));
    restart();
    greeter();
    shows(
        "greeter",
        id("greeter.picture-of")
            .is("name", "Lighthouse")
            .user("greeter"),
    );
    photo("05-greeter");
    sign_in();
    has_saved("chat", "open");
    has_saved("mail", "sesame");
}
