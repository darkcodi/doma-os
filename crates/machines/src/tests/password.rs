//! Another password with the real `passwd` and PAM, on a whole computer. The power fails right before the disk has the new one,
//! and then the old one signs in and opens the passwords that apps have saved. Otherwise nobody could open those any more. The
//! second time all of it goes well, and the new one does both.
//!
//! What Users and Passwords makes of it is in `apps/lock/tests` and `apps/settings`, and every way in which it can go wrong in
//! `apps/lock/tests/real_password.rs`.

use doma_machines::*;

const HASH: &str = "/persistent/doma/accounts/amber.hash";
const NEW: &str = "blue boat";

/// As its owner does it, in the terminal of the session. Returns once the account has the new one.
fn change(old: &str, new: &str) {
    machine().send_chars("passwd; echo status $?\n");
    answer("(?i)current.*password:", old);
    answer("(?i)new password:", new);
    answer("(?i)retype.*password:", new);
    machine().wait_until_tty_matches(1, "status 0");
}

/// Waits until oo7 hands out what an app has saved. It opens its files with the password of the sign-in.
fn mail_opens() {
    let look_up = as_owner("timeout 20 secret-tool lookup account mail");
    machine().wait_until_succeeds_within(format!(r#"test "$({look_up})" = sesame"#), SOON);
}

pub fn test() {
    machine().start();
    started();
    // Every profile keeps it. The passwords of apps are in there.
    amber("mkdir -p .local/share");
    keep("~/.local/share");
    sign_in_at_the_terminal("amber");
    machine().succeed(as_owner(
        "printf sesame | timeout 20 secret-tool store --label=Mail account mail",
    ));
    let on_disk = || machine().succeed(format!("cat {HASH}"));
    let old = on_disk();

    subtest("The power fails before the disk has the new one, and the old one signs in");
    machine().succeed(
        "mkdir -p /run/systemd/system/doma-keep-password.service.d && cd $_ && \
         printf '[Service]\\nTimeoutStartSec=infinity\\nExecStartPre=/run/current-system/sw/bin/sleep infinity\\n' > slow.conf && \
         systemctl daemon-reload",
    );
    // Only the password is on its way when the power goes.
    machine().succeed("sync");
    change("amber", NEW);
    let counts = machine().succeed("getent shadow amber | cut -d: -f2");
    assert!(counts != old && on_disk() == old, "{counts}{old}");
    cut_the_power();
    sign_in_at_the_terminal("amber");
    // The disk has neither of the two, so they still belong together.
    mail_opens();

    subtest("The second time, the disk has it, and the new one opens what apps have saved");
    change("amber", NEW);
    password_is_stored();
    assert_ne!(on_disk(), old);
    machine().succeed("loginctl terminate-user amber");
    machine().wait_until_fails_within("systemctl is-active user@1000.service", SOON);
    // The greeter has cleared the terminal, and asks again.
    machine().wait_until_fails_within("grep -qa 'status 0' /dev/vcs1", SOON);
    sign_in_at_the_terminal(NEW);
    mail_opens();
}
