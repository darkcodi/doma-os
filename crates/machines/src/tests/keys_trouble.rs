//! **Whatever is wrong with Doma Keys, nobody is locked out** (docs/DOMA_KEYS.md, "Sign-in, lock, sign-out"): it hangs, it isn't there and neither
//! is the guard, or its files are gone. With the real greetd, PAM, lock screen and systemd.
//!
//! Every way in which its files can break and a full disk are in `services/keys/tests` (`service.rs`, `damaged.rs`, `bad_luck.rs`), and a
//! service that can't start is in `services/keys/trial/steps.sh`.

use super::keys::{UNIT, and_it_says, has_saved, locks_and_unlocks, saves, signs_out};
use doma_machines::*;

const FOLDER: &str = "/var/lib/doma-keys";

pub fn test() {
    machine().start();
    start_fresh();
    wait_for_line(UNIT, "Signed in: Open");
    saves("sesame");

    subtest("It hangs, and somebody signs in and unlocks the screen all the same");
    machine().succeed(format!(
        "mkdir -p /run/systemd/system/{UNIT}.d && \
         printf '[Service]\\nType=simple\\nExecStart=\\nExecStart=/run/current-system/sw/bin/sleep infinity\\n' \
         > /run/systemd/system/{UNIT}.d/instead.conf && systemctl daemon-reload"
    ));
    signs_out();
    machine().succeed(format!("systemctl restart {UNIT}"));
    sign_in();
    // The lock screen hands the password over, too, and waits for 3 seconds at most.
    locks_and_unlocks("amber");
    signs_out();

    subtest("It isn't there at all, and neither is the guard");
    machine().succeed(format!(
        "systemctl stop doma-keys-sign-in.socket doma-keys-owner.socket {UNIT} doma-guard-service && \
         rm -f /run/doma-keys/sign-in /run/doma-keys/owner"
    ));
    sign_in();
    signs_out();
    machine().succeed(format!(
        "rm -r /run/systemd/system/{UNIT}.d && systemctl daemon-reload && systemctl reset-failed && \
         systemctl start doma-guard-service && systemctl restart doma-keys-sign-in.socket doma-keys-owner.socket {UNIT}"
    ));
    and_it_says("Signed in: Open", sign_in);
    has_saved("sesame");

    subtest(
        "What opens it is gone: somebody signs in, and nothing is made anew over what is there",
    );
    and_it_says("Signed out", signs_out);
    machine().succeed(format!(
        "rm {FOLDER}/slots.json {FOLDER}/slots.last.json && systemctl restart {UNIT}"
    ));
    let entries = format!("cd {FOLDER} && find . -type f -exec sha256sum {{}} + | sort");
    let before = machine().succeed(&entries);
    and_it_says("Signed in: Damaged", sign_in);
    wait_for_window("keys");
    photo("01-damaged");
    assert_eq!(machine().succeed(&entries), before);
}
