//! Acceptance tests 14 and 15 in docs/TESTING.md: "Bad update" and "Back past a kept folder". A version whose greeter never
//! shows itself gives way to the one before, without anybody at the computer. And whichever version is started, a folder that
//! was kept in another one is there.

use doma_machines::updates::*;
use doma_machines::*;

pub fn test() {
    let (good, bad, newer) = (fact("good"), fact("bad"), fact("newer"));

    subtest("A version is good once its greeter has shown itself");
    first_version_proves_itself();

    subtest("systemd finds a version in each entry, also in one from before 0.2.3");
    // Who asks logind for them makes it read all of them.
    let complaints = || -> u32 {
        machine().succeed("busctl get-property org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager BootLoaderEntries");
        let count = "journalctl --sync; journalctl -b -o cat -u systemd-logind | grep -cF 'is not a valid version' || true";
        machine().succeed(count).trim().parse().unwrap()
    };
    let sentences = "grep -c '^version Generation ' /boot/loader/entries/*.conf";
    machine().fail(sentences);
    assert_eq!(complaints(), 0);
    // A Doma from before 0.2.3 has only the builder of NixOS. That knows nothing of these, and writes all of them anew.
    machine().succeed(
        "builder=$(grep -hoE '/nix/store/[^ ]+/bin/systemd-boot' $(nix-store -qR /run/current-system | grep install-systemd-boot.sh)); \
         $builder $(readlink -f /run/current-system)",
    );
    machine().succeed(sentences);
    tries_are(&[(1, "+3")]);
    restart_and_connect();
    started();
    all_marked_good();
    tries_are(&[(1, "")]);
    let before = complaints();
    assert!(before > 0, "logind doesn't read the entries");

    subtest("Nobody sees the code name of NixOS");
    machine().succeed(
        "found=$({ cat /etc/os-release /etc/lsb-release /etc/issue /boot/loader/entries/*; nixos-version; hostnamectl; journalctl -b; } | grep -i 'zoko[r]' || true); \
         echo \"$found\"; [ -z \"$found\" ]",
    );

    fill("/home/amber/Sample", "Sample");
    keep("~/Sample");
    let sample = look_at("/home/amber/Sample");
    assert!(!sample.is_empty());
    let sample_is_the_same = |when: &str| {
        same(&sample, look("/home/amber/Sample").as_ref(), when);
    };

    subtest("Test 14: an update whose greeter doesn't start gives way after three tries");
    install(&bad);
    tries_are(&[(1, ""), (2, "+3")]);
    machine().fail(sentences);
    assert_eq!(complaints(), before);
    gives_way(2, &[(1, "")]);

    subtest("The newer version is still there to look at, and isn't tried again");
    let chosen = machine().succeed(format!("readlink -f {PROFILE}"));
    assert_eq!(chosen.trim(), bad);
    let expected = BTreeMap::from([(2, (false, false)), (1, (true, true))]);
    assert_eq!(generations(), expected);
    tries_are(&[(1, ""), (2, "+0-3")]);
    sample_is_the_same("after going back");
    restart_and_connect();
    started();
    assert_eq!(running(), good);
    // A version that was good before is never checked again, so it can't restart the computer forever.
    machine().succeed("systemctl is-system-running --wait || true");
    let state = machine().succeed("systemctl show -P ActiveState doma-boot-failed.service");
    assert_eq!(state.trim(), "inactive");

    subtest("Test 15: a folder that was kept in a newer version is there in an older one");
    install(&newer);
    restart_and_connect();
    started();
    assert_eq!(running(), newer);
    machine()
        .wait_until_succeeds_within("systemctl is-active systemd-bless-boot.service", PATIENCE);
    tries_are(&[(1, ""), (2, "+0-3"), (3, "")]);
    fill("/home/amber/Later", "Later");
    keep("~/Later");
    let later = look_at("/home/amber/Later");
    assert!(!later.is_empty());
    // What choosing it in the boot menu does.
    machine().succeed(format!("bootctl set-oneshot {}.conf", boot_menu()[&1].0));
    restart_and_connect();
    started();
    assert_eq!(running(), good);
    let expected = BTreeMap::from([(3, (false, false)), (2, (false, false)), (1, (true, true))]);
    assert_eq!(generations(), expected);
    assert_eq!(kept(), ["~/Sample", "~/Later"]);
    let now = look("/home/amber/Later");
    same(&later, now.as_ref(), "in the version from before");
    sample_is_the_same("in the version from before");
    amber("echo written in the older version > Later/older.txt");

    subtest("And back in the newer one");
    restart_and_connect();
    started();
    assert_eq!(running(), newer);
    let written = amber("cat Later/older.txt");
    assert_eq!(written, "written in the older version\n");
    amber("rm Later/older.txt");
    let now = look("/home/amber/Later");
    same_but_folder_times(&later, now.as_ref(), "back in the newer version");

    subtest("With no version left to go to, the computer doesn't restart forever");
    for (name, counter) in boot_menu().values() {
        if counter.is_empty() {
            machine().succeed(format!(
                "cd /boot/loader/entries && mv {name}.conf {name}+0-3.conf"
            ));
        }
    }
    let entry = &boot_menu()[&2].0;
    machine().succeed(format!("bootctl set-oneshot {entry}.conf && sync"));
    restart_and_connect();
    assert_eq!(running(), bad);
    machine().wait_for_console_text("this version stays, because its state is dirty", PATIENCE);
    sample_is_the_same("in a version without a greeter");
}
