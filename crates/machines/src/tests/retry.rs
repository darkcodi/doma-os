//! What the activation helper does with versions that the boot menu knows: one that used up its tries is chosen again, a good
//! one is switched to at once and back, and old ones are tidied away. The boot menu has to follow each time.

use doma_machines::updates::*;
use doma_machines::*;

pub fn test() {
    first_version_proves_itself();
    install(&fact("bad"));
    gives_way(2, &[(1, "")]);

    subtest("A version that used up its tries gets new ones when it is chosen again");
    go_to(2, "next-boot");
    // Under a new number, because the boot menu goes on skipping the old entry.
    let expected = BTreeMap::from([(4, (false, false)), (2, (false, false)), (1, (true, true))]);
    assert_eq!(generations(), expected);
    tries_are(&[(1, ""), (2, "+0-3"), (4, "+3")]);
    gives_way(4, &[(1, ""), (2, "+0-3")]);

    subtest("A good version is switched to at once, without a restart");
    let newer = fact("newer");
    machine().succeed(format!("nix-env -p {PROFILE} --set {newer}"));
    machine().succeed(format!("nix-env -p {PROFILE} --switch-generation 1"));
    go_to(5, "now");
    assert_eq!(running(), newer);
    assert_eq!(machine().succeed("cat /etc/newer"), "yes");
    assert_eq!(
        machine().succeed(format!("readlink -f {PROFILE}")).trim(),
        newer
    );
    tries_are(&[(1, ""), (2, "+0-3"), (4, "+0-3"), (5, "+3")]);

    subtest("Tidying removes old versions, and their entries in the boot menu");
    assert_eq!(activation("Tidy", "u", &["0"]), 1);
    // Number 5 was made without the helper, so nobody knows what ran before it, and the next lower number stays.
    let expected = BTreeMap::from([(5, (true, false)), (4, (false, false)), (1, (false, true))]);
    assert_eq!(generations(), expected);
    tries_are(&[(1, ""), (4, "+0-3"), (5, "+3")]);

    subtest("And back, at once");
    go_to(1, "now");
    assert_eq!(running(), fact("good"));
    machine().fail("test -e /etc/newer");
}
