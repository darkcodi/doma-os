//! Acceptance test 16 in docs/TESTING.md, "Power cut": the power fails at every step of **Keep after restart**, and of what
//! the folder helper does while the computer starts. After each cut, every file is complete, in the kept folder or in the
//! previous root, and nothing else has changed.
//!
//! `services/folder-helper/tests/crash.rs` ends the helper at each step many times over, within seconds. This one shows what
//! a process can't: a disk that hasn't got everything yet, real mounts, and a root that is really replaced.

use doma_machines::*;
use std::thread::sleep;

/// From here on, a folder is kept whatever happens. Before that, nothing says yet that it should be.
const AFTER_THE_NOTE: [&str; 12] = [
    "noted",
    "copying",
    "checked",
    "copied",
    "placing",
    "placed",
    "switching",
    "mounted",
    "late",
    "compared",
    "listed",
    "finished",
];
const BEFORE_THE_NOTE: [&str; 2] = ["saving", "saved"];
const CLEARING: [&str; 4] = ["clearing", "cleared", "removing", "removed"];
const RETURNING: [&str; 2] = ["returning", "returned"];

fn home(name: &str) -> String {
    format!("/home/amber/{name}")
}

fn new_folder(name: &str) -> Look {
    fill(&home(name), name);
    machine().succeed("sync");
    look_at(&home(name))
}

/// Neither in the home folder nor in persistent storage.
fn is_gone(name: &str, what: &str) {
    assert_eq!(look(&home(name)), None, "{name}, {what}");
    let stored = look(&format!("/persistent{}", home(name)));
    assert_eq!(stored, None, "{name} in persistent storage, {what}");
}

/// One of the previous roots has all of it.
fn in_previous_root(name: &str, before: &Look, what: &str) {
    let folders: Vec<String> = old_roots()
        .keys()
        .map(|root| format!("{OLD_ROOTS}/{root}{}", home(name)))
        .collect();
    assert!(
        look_shortly(&folders).contains(&Some(short(before))),
        "{name} is in no previous root, {what}"
    );
}

/// What the test knows by now.
#[derive(Default)]
struct Known {
    /// Every folder that is kept by now, and how it has to look. All of them are compared after every cut.
    complete: Vec<(String, Look)>,
    results: Vec<String>,
    /// How many folders have had a number for a name.
    numbered: u32,
}

impl Known {
    fn next_folder(&mut self) -> (String, Look) {
        self.numbered += 1;
        let name = format!("Sample {}", self.numbered);
        let look = new_folder(&name);
        (name, look)
    }

    fn result(&mut self, result: String) {
        log(&result);
        self.results.push(result);
    }

    /// What was kept before is as it was, and nothing half-finished is left.
    fn check(&self, what: &str) {
        // The home folder of the root in use, for each kept folder at once.
        let folders: Vec<String> = self.complete.iter().map(|(name, _)| home(name)).collect();
        for ((name, before), now) in self.complete.iter().zip(look_shortly(&folders)) {
            if now != Some(short(before)) {
                let now = look(&home(name));
                same_but_folder_times(before, now.as_ref(), &format!("{name}, {what}"));
                panic!("{name} has changed, {what}");
            }
        }
        let left = machine().succeed("ls -A /persistent/doma/moves /var/lib/doma-folder-helper");
        let expected = [
            "/persistent/doma/moves:",
            "/var/lib/doma-folder-helper:",
            "root.json",
        ];
        assert!(
            left.split_whitespace().all(|word| expected.contains(&word)),
            "left over, {what}: {left}"
        );
    }

    /// Complete in the kept folder, or in the previous root, and never in between.
    fn check_move(&mut self, name: String, before: Look, what: &str, must: bool) {
        let in_list = kept().contains(&format!("~/{name}"));
        assert!(in_list || !must, "{name} should be kept, {what}");
        if in_list {
            let stored = look(&format!("/persistent{}", home(&name)));
            let where_and_when = format!("{name} in persistent storage, {what}");
            same_but_folder_times(&before, stored.as_ref(), &where_and_when);
            self.complete.push((name, before));
        } else {
            is_gone(&name, what);
            in_previous_root(&name, &before, what);
        }
        self.check(what);
        let place = if in_list {
            "kept"
        } else {
            "in the previous root"
        };
        self.result(format!("{what}: {place}"));
    }
}

pub fn test() {
    let mut known = Known::default();
    machine().start();
    started();
    let names = machine().succeed(helper_command(HELPER) + " --list-steps");
    let on_boot = helper_command(ON_BOOT);

    let moving = [&BEFORE_THE_NOTE[..], &AFTER_THE_NOTE].concat();
    let mut steps = [&moving[..], &CLEARING, &RETURNING].concat();
    steps.sort_unstable();
    let mut names: Vec<&str> = names.split_whitespace().collect();
    names.sort_unstable();
    assert_eq!(names, steps, "the helper has other steps");

    subtest("The power fails at every step of Keep");
    // `late` needs a program that saves all the time, so it has a part of its own. In the middle of changing many files,
    // the disk may have some of them already, or none.
    let in_memory = moving.iter().filter(|step| **step != "late");
    let cuts = in_memory.map(|step| (*step, false)).chain(
        ["copying", "placing", "placed", "mounted"]
            .into_iter()
            .map(|step| (step, true)),
    );
    for (step, written) in cuts {
        let (name, before) = known.next_folder();
        ask_and_wait(step, "Keep", "s", &[&format!("~/{name}")]);
        if written {
            machine().succeed("sync");
        }
        cut_the_power();
        let all = if written { ", all written" } else { "" };
        let must = AFTER_THE_NOTE.contains(&step);
        known.check_move(name, before, &format!("cut at {step}{all}"), must);
    }

    subtest("The power fails at any moment");
    for tenths in 0..6 {
        let (name, before) = known.next_folder();
        let ask = ask("Folders", "Keep", "s", &[&format!("~/{name}")]);
        machine().succeed(format!("systemd-run --quiet --collect --unit=ask {ask}"));
        // No event to wait for: the moment itself is what is tried.
        sleep(Duration::from_millis(tenths * 100));
        cut_the_power();
        known.check_move(
            name,
            before,
            &format!("cut after about 0.{tenths} s"),
            false,
        );
    }

    subtest("The power fails while a program saves all the time");
    let before = new_folder("Busy");
    machine().succeed(
        "systemd-run --quiet --collect --unit=writer --uid=amber --setenv=PATH=$PATH bash -c \
         'n=0; while :; do n=$((n+1)); echo $n > /home/amber/Busy/log.new; mv /home/amber/Busy/log.new /home/amber/Busy/log; done'",
    );
    machine().wait_until_succeeds("test $(cat /home/amber/Busy/log) -gt 100");
    machine().succeed("sync");
    let number = |text: String| -> u64 {
        let number = text.trim().parse();
        number.unwrap_or_else(|_| panic!("the log has {text:?}"))
    };
    let saved = number(machine().succeed("cat /home/amber/Busy/log"));
    ask_and_wait("late", "Keep", "s", &["~/Busy"]);
    cut_the_power();
    assert!(kept().contains(&"~/Busy".into()));
    let now = look_at("/home/amber/Busy");
    assert!(now.contains_key("log"), "the log is gone");
    assert!(
        number(amber("cat Busy/log")) >= saved,
        "an old log came back"
    );
    // What the program was just writing may be there or not.
    let mut rest = now.clone();
    rest.retain(|name, _| name != "log" && name != "log.new");
    same_but_folder_times(&before, Some(&rest), "beside the log");
    known.complete.push(("Busy".into(), now));
    known.check("cut while a program saves");
    known.result("cut at late: kept".into());

    subtest("The power fails again while the next start finishes the move");
    let pairs = [
        ("noted", "copying"),
        ("noted", "copied"),
        ("copied", "placing"),
        ("copied", "switching"),
        ("switching", "compared"),
        ("mounted", "compared"),
        ("compared", "listed"),
    ];
    for (first, second) in pairs {
        let (name, before) = known.next_folder();
        ask_and_wait(first, "Keep", "s", &[&format!("~/{name}")]);
        machine().crash();
        pause_boot_at(second, &on_boot);
        cut_the_power_after(1);
        let what = format!("cut at {first}, and at {second} of the next start");
        known.check_move(name, before, &what, true);
    }

    subtest("The power fails while a folder without a rule is cleared away");
    for step in CLEARING {
        let (name, before) = known.complete.remove(0);
        call("StopKeeping", "s", &[&format!("~/{name}")]);
        machine().shutdown();
        pause_boot_at(step, &on_boot);
        cut_the_power_after(1);
        let what = format!("cut at {step}");
        assert!(!kept().contains(&format!("~/{name}")), "{name}, {what}");
        is_gone(&name, &what);
        in_previous_root(&name, &before, &what);
        known.check(&what);
        known.result(format!("{what}: in the previous root"));
    }

    subtest("The power fails while an included file comes over");
    amber("mkdir Letters; echo included > Letters/one.txt");
    call("SetCarried", "as", &["1", "~/Letters/one.txt"]);
    machine().shutdown();
    pause_boot_at("returning", &on_boot);
    cut_the_power_after(1);
    assert_eq!(amber("cat Letters/one.txt"), "included\n");
    known.check("cut while a file comes over");
    known.result("cut at returning, at a start: it came over".into());

    subtest("The power fails while something that was cleared away is brought back");
    for step in RETURNING {
        let name = format!("Back {step}");
        let before = new_folder(&name);
        restart();
        let entry = cleared()[&format!("~/{name}")].clone();
        ask_and_wait(step, "BringBack", "s", &[text(&entry["id"])]);
        cut_the_power();
        let what = format!("cut at {step}");
        in_previous_root(&name, &before, &what);
        known.check(&what);
        known.result(format!("{what}: in the previous root"));
    }

    log(&format!("all of it:\n{}", known.results.join("\n")));
}
