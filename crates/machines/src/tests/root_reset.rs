//! The clean root, with the power cut inside `doma-root-reset` in the initrd: before every command that follows a change of
//! the disk, once with that change on the disk and once with it still in memory, and then again while the next start repairs
//! what the first cut has left. After each one, every previous root is there with its files, and so is everything that is
//! kept.
//!
//! `nix/tests/lib/cut-reset.sh` stops the reset at a command, and writes down what it did.

use doma_machines::*;

/// Mounts the whole disk at `/run/top`.
const ON_DISK: &str = "device=$(findmnt -no SOURCE --nofsroot /persistent) && mkdir -p /run/top && mount -t btrfs -o subvolid=5 $device /run/top";

/// What the reset of this start did, in order.
fn commands() -> Vec<String> {
    let lines = machine().succeed("cat /run/doma-root-reset.commands");
    let read = |(at, line): (usize, &str)| {
        let (number, command) = line.split_once(' ').unwrap_or((line, ""));
        assert_eq!(number, (at + 1).to_string(), "{lines}");
        command.to_owned()
    };
    let done: Vec<String> = lines.lines().enumerate().map(read).collect();
    log(&format!("the reset did:\n{}", done.join("\n")));
    done
}

/// The numbers of the commands that come right after a change of the disk, counted from 1, and that of the last.
fn after_changes(done: &[String]) -> Vec<usize> {
    let changing = ["btrfs ", "fallocate ", "mkdir ", "mv "];
    let changes = |at: &usize| {
        let command = &done[*at];
        // Bash gives the commands of `trap … EXIT` the name of the one before.
        let before = at.checked_sub(1).and_then(|before| done.get(before));
        changing.iter().any(|start| command.starts_with(start))
            && (command.contains("$top/") || command.contains("$reserve"))
            && before != Some(command)
    };
    let mut numbers: BTreeSet<usize> = (0..done.len()).filter(changes).map(|at| at + 2).collect();
    numbers.insert(done.len());
    numbers.into_iter().collect()
}

/// The next reset sets room aside again, so that it goes through all of its steps.
fn forget_the_reserve() {
    machine().succeed("rm /persistent/doma/reserve && sync");
}

/// The power cuts so far.
struct Cuts(u32);

impl Cuts {
    /// Cuts the power now, and once more at this command of the next start.
    fn cut_reset(&mut self, number: usize, late: bool) {
        self.cut_reset_with("", number, late);
    }

    /// The same with more parameters for the kernel. They stay for the starts after that.
    fn cut_reset_with(&mut self, parameters: &str, number: usize, late: bool) {
        self.0 += 1;
        let cut = self.0;
        if machine().is_on() {
            forget_the_reserve();
        }
        machine().crash();
        let late = if late { ",late" } else { "" };
        kernel_parameters(&format!("{parameters} doma.cut={number},{cut}{late}"));
        machine().start();
        machine().wait_for_console_text(&format!("waits for power cut {cut} before"), PATIENCE);
        machine().crash();
        kernel_parameters(parameters);
    }
}

pub fn test() {
    let mut cuts = Cuts(0);
    machine().start();
    started();
    fill("/home/amber/Sample", "Sample");
    keep("~/Sample");
    amber("mkdir Letters; echo included > Letters/one.txt; echo not included > Letters/two.txt");
    call("SetCarried", "as", &["1", "~/Letters/one.txt"]);
    let sample = look_at("/home/amber/Sample");
    assert!(!sample.is_empty());
    let everything_is_there = |what: &str| {
        let now = look("/home/amber/Sample");
        same(&sample, now.as_ref(), &format!("kept, {what}"));
        let letters = amber("ls Letters; cat Letters/one.txt");
        assert_eq!(letters, "one.txt\nincluded\n", "included, {what}");
        log(&format!("complete: {what}"));
    };

    forget_the_reserve();
    restart();
    everything_is_there("after a restart");
    let done = commands();
    assert!(done.iter().any(|command| command.starts_with("mv ")));
    let points = after_changes(&done);

    subtest(format!(
        "The power fails at {} places in the reset",
        points.len()
    ));
    for number in &points {
        for late in [true, false] {
            let written = if late { "written" } else { "in memory" };
            let (before, command) = (number - 1, &done[number - 2]);
            cuts.cut_reset(*number, late);
            machine().start();
            started_after(1);
            everything_is_there(&format!(
                "cut after command {before}, {command:?}, {written}"
            ));
        }
    }

    subtest("It fails again while the next start repairs that");
    // The worst moment: the old root has gone to the others already, and the new one hasn't got its place yet.
    let worst = done
        .iter()
        .position(|command| command.starts_with("mv ") && command.contains("root.new"))
        .expect("no new root gets its place")
        + 1;
    cuts.cut_reset(worst, true);
    machine().start();
    started();
    everything_is_there("after the worst moment");
    let repair = commands();
    assert!(
        repair
            .iter()
            .any(|command| command.contains("subvolume delete"))
    );
    for number in after_changes(&repair) {
        cuts.cut_reset(worst, true);
        cuts.cut_reset(number, true);
        machine().start();
        started_after(2);
        let (first, second) = (&done[worst - 2], &repair[number - 2]);
        everything_is_there(&format!("cut after {first:?} and then after {second:?}"));
    }

    subtest("It fails again and again");
    let mut row = after_changes(&repair);
    row.pop();
    for number in &row {
        cuts.cut_reset(*number, true);
    }
    machine().start();
    started_after(row.len());
    everything_is_there(&format!("after {} cuts in a row", row.len()));

    subtest("When no new root can be made, the computer starts with the one from before");
    // Something is in the way that isn't a leftover of the reset, so it stays.
    machine().succeed(format!(
        "{ON_DISK} && mkdir /run/top/root.new && touch /run/top/root.new/file && umount /run/top"
    ));
    machine().shutdown();
    machine().start();
    folders_shown();
    let witness = witness();
    assert_eq!(
        machine().succeed("cat /witness /home/amber/witness"),
        format!("{witness}\n{witness}\n"),
        "this is another root"
    );
    assert_eq!(old_roots(), previous());
    everything_is_there("with the root from before");
    machine().succeed(format!(
        "{ON_DISK} && rm -r /run/top/root.new && umount /run/top"
    ));
    restart();
    everything_is_there("after a start with the root from before");

    subtest(
        "Days count from now for roots that nobody has seen going, whatever the clock said then",
    );
    // The battery of the clock is empty, and the power fails before the folder helper has seen the previous roots.
    clock(Some("2020-01-01T00:00:00"));
    cuts.cut_reset_with(OWN_CLOCK, *points.last().expect("no places"), true);
    machine().start();
    let replaced = started_after(1);
    find_the_time();
    call("Tidy", "u", &["7"]);
    assert!(
        old_roots().contains_key(&replaced),
        "{replaced} was in use a minute ago and is erased already"
    );
    clock(None);
}
