//! Acceptance test 2 in docs/TESTING.md, "Kept and temporary": one folder is kept, a second one isn't, and the computer
//! restarts. Around it, everything else a kept folder promises: folders inside it, files that are cleared away and come
//! back, a rule that goes away, and starts with a wrong clock or a full disk.

use doma_machines::*;

pub fn test() {
    machine().start();
    started();
    let identity = machine().succeed("cat /etc/machine-id");
    assert!(kept().is_empty(), "kept before anybody asked: {:?}", kept());

    subtest("Nobody but the folder helper sees the previous roots, and nobody can change them");
    machine().fail(format!("runuser -u amber -- ls {OLD_ROOTS}"));
    machine().fail(format!("touch {OLD_ROOTS}/something"));
    let owners = machine().succeed(format!(
        "stat -c %U:%a /nix /persistent {OLD_ROOTS} /persistent/doma /persistent/home"
    ));
    let owners: Vec<&str> = owners.split_whitespace().collect();
    assert_eq!(owners, ["root:755"; 5]);

    subtest("A kept folder is complete at once, in its old place");
    fill("/home/amber/Sample", "Sample");
    fill("/home/amber/Scratch", "Scratch");
    amber("echo loose > loose.txt");
    let sample = look_at("/home/amber/Sample");
    let scratch = look_at("/home/amber/Scratch");
    assert!(sample.len() > 300 && !scratch.is_empty());
    keep("~/Sample");
    assert_eq!(kept(), ["~/Sample"]);
    let now = look("/home/amber/Sample");
    same(&sample, now.as_ref(), "right after Keep");
    let now = look("/persistent/home/amber/Sample");
    same(&sample, now.as_ref(), "in persistent storage");
    machine().succeed("findmnt /home/amber/Sample");
    machine().fail("findmnt /home/amber/Scratch");

    subtest("What isn't a folder of one's own can't be kept");
    let says_no = |path: &str, why: &str| {
        let said = refused("Keep", "s", &[path]);
        assert!(said.contains(why), "{path}: {said}");
    };
    says_no("~/loose.txt", "Only folders can be kept");
    says_no("~/Nowhere", "doesn't exist");
    refused("Keep", "s", &["~/../../etc"]);
    amber("ln -s /etc outside");
    says_no("~/outside", "leads outside your home folder");
    amber("rm outside");
    assert_eq!(kept(), ["~/Sample"]);

    subtest("Work goes on in it");
    amber(
        "echo more >> Sample/notes.txt; mkdir Sample/Projects/new; echo new > Sample/Projects/new/file; rm Sample/many/0/*",
    );
    amber("mv Sample/tagged Sample/Projects/tagged");
    let sample = look_at("/home/amber/Sample");
    assert!(!sample.is_empty());
    let sample_is_the_same = |when: &str| {
        same(&sample, look("/home/amber/Sample").as_ref(), when);
    };

    subtest("After a restart, the first folder is complete and the second is gone");
    let first = restart();
    sample_is_the_same("after a restart");
    assert_eq!(look("/home/amber/Scratch"), None);
    machine().fail("test -e /home/amber/loose.txt");
    assert_eq!(kept(), ["~/Sample"]);
    assert_eq!(
        machine().succeed("cat /etc/machine-id"),
        identity,
        "another machine ID"
    );

    subtest("The second one is under Cleared away, and comes back with everything in it");
    let old = look(&format!("{OLD_ROOTS}/{first}/home/amber/Scratch"));
    same(&scratch, old.as_ref(), "in the previous root");
    let found = cleared();
    assert!(
        !found.contains_key("~/Sample"),
        "a kept folder isn't cleared"
    );
    for path in ["~/Scratch", "~/loose.txt", "~/witness"] {
        assert!(found.contains_key(path), "cleared: {:?}", found.keys());
    }
    let bring_back = |entry: &Value| {
        let path = call("BringBack", "s", &[text(&entry["id"])]);
        text(&path).to_owned()
    };
    assert_eq!(bring_back(&found["~/Scratch"]), "~/Scratch");
    let now = look("/home/amber/Scratch");
    same(&scratch, now.as_ref(), "brought back");
    // A file that is there already stays.
    amber("echo here already > loose.txt");
    let back = bring_back(&found["~/loose.txt"]);
    assert_ne!(back, "~/loose.txt");
    let back = quote(&back.replace("~/", ""));
    assert_eq!(amber(format!("cat {back}")), "loose\n");
    assert_eq!(amber("cat loose.txt"), "here already\n");

    subtest("A folder inside a kept one is kept with it");
    keep("~/Sample/Projects");
    assert_eq!(kept(), ["~/Sample"], "it needs no rule of its own");

    subtest("Without a rule, a folder stays until the restart, and then goes to the previous root");
    keep("~/Scratch");
    amber("echo changed while it was kept >> Scratch/notes.txt");
    let scratch = look_at("/home/amber/Scratch");
    assert!(!scratch.is_empty());
    call("StopKeeping", "s", &["~/Scratch"]);
    assert_eq!(kept(), ["~/Sample"]);
    let now = look("/home/amber/Scratch");
    same(&scratch, now.as_ref(), "right after Stop keeping");
    let second = restart();
    assert_eq!(look("/home/amber/Scratch"), None);
    assert_eq!(look("/persistent/home/amber/Scratch"), None);
    let old = look(&format!("{OLD_ROOTS}/{second}/home/amber/Scratch"));
    same_but_folder_times(&scratch, old.as_ref(), "cleared");
    sample_is_the_same("beside a folder without a rule");
    assert_eq!(bring_back(&cleared()["~/Scratch"]), "~/Scratch");
    let now = look("/home/amber/Scratch");
    same_but_folder_times(&scratch, now.as_ref(), "brought back once more");

    subtest("An included file outside of kept folders comes along");
    amber("mkdir -p Letters; echo included > Letters/one.txt; echo not included > Letters/two.txt");
    call("SetCarried", "as", &["1", "~/Letters/one.txt"]);
    restart();
    assert_eq!(
        amber("ls Letters; cat Letters/one.txt"),
        "one.txt\nincluded\n"
    );
    restart();
    assert_eq!(amber("cat Letters/one.txt"), "included\n");

    subtest("The clock starts at the same time again and again, because its battery is empty");
    // Somebody was here at each of these seconds already. No root may take the place of another one, or end up in it.
    machine().succeed(
        "device=$(findmnt -no SOURCE --nofsroot /persistent); mkdir -p /run/top; mount -t btrfs -o subvolid=5 $device /run/top; \
         for second in $(seq -w 0 59); do for minute in 00 01; do btrfs --quiet subvolume create /run/top/old-roots/2031-01-01T00-$minute-${second}Z; done; done; \
         umount /run/top",
    );
    let mut roots = previous();
    roots.extend(old_roots());
    let taken: Vec<&String> = roots
        .keys()
        .filter(|name| name.starts_with("2031-"))
        .collect();
    assert_eq!(taken.len(), 120, "{taken:?}");
    set_previous(roots);
    // The date is far off, and this is about names. The next part is about days.
    call("Tidy", "u", &["36500"]);
    clock(Some("2031-01-01T00:00:00"));
    let third = restart();
    let second_of_its_name =
        Regex::new(r"^2031-01-01T00-0[01]-\d\dZ-2$").expect("a mistake in the expression");
    assert!(second_of_its_name.is_match(&third), "named {third}");
    sample_is_the_same("with a wrong clock");
    let inside = machine().succeed(format!("find {OLD_ROOTS}/2031-01-01T00-0?-??Z -mindepth 1"));
    assert_eq!(inside, "", "a root ended up in another one");

    subtest("Days count from the boot that replaced a root");
    // Two weeks later. All previous roots are due but the one that this start replaces, however old it is.
    call("Tidy", "u", &["7"]);
    machine().shutdown();
    clock(Some("2031-01-15T00:00:00"));
    machine().start();
    folders_shown();
    let left = old_roots();
    let witness = witness();
    assert!(
        left.values().eq([&format!("{witness}+{witness}")]),
        "left: {left:?}"
    );
    set_previous(BTreeMap::new());
    started();
    sample_is_the_same("after previous roots were erased");
    clock(None);

    subtest(
        "With a full disk, the computer starts with all kept folders, and its owner can make room",
    );
    amber("head -c 20G /dev/urandom > Sample/too-much || true");
    machine().succeed("sync || true");
    // Not a proper shutdown: with a disk like this one, it takes minutes until the last program gives up.
    machine().crash();
    machine().start();
    folders_shown_or_not();
    amber("rm Sample/too-much; sync");
    sample_is_the_same("after a full disk");
    machine().wait_until_succeeds_within(
        "loginctl list-sessions --no-legend | grep greeter",
        PATIENCE,
    );
}
