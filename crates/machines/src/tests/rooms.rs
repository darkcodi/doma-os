//! Acceptance test 33 in docs/TESTING.md, on a real system: with its bus, its services, its compositor and its kernel. A new app
//! gets a room. In there it has to wait for the owner's answer, a no stays a no, and it reaches nothing of the owner's or of the
//! system around it.
//!
//! The app is a terminal that does what is written into a file of its own (`nix/tests/lib/asking-app.nix`). What else an app can
//! try is in `services/room/tests` and `services/permissions/tests`.

use doma_machines::*;
use std::panic::{catch_unwind, resume_unwind};

const SESSION: &str = "os.doma.Session /os/doma/Session os.doma.Session1";

/// An app, and where it has its files as the owner sees them.
struct App {
    id: &'static str,
    home: &'static str,
}

const PROBE: App = App {
    id: "probe",
    home: "/home/amber/.local/share/doma/rooms/probe/home",
};

impl App {
    fn file(&self, name: &str) -> String {
        format!("{}/.config/{}/{name}", self.home, self.id)
    }

    /// Opens it as the desktop does. Its window doesn't have to come yet.
    fn open(&self) {
        machine().succeed(format!("rm -f {}", self.file("ask")));
        in_session(format!(
            "busctl --user call {SESSION} Open sass {} 0 \"\"",
            self.id
        ));
    }

    fn is_open(&self) {
        wait_for_window(self.id);
        machine().wait_until_succeeds_within(format!("test -p {}", self.file("ask")), PATIENCE);
    }

    fn close(&self) {
        bring(&[self.id]);
        press("meta_l-q");
        let id = self.id;
        wait_until(SOON, &format!("{id} doesn't close"), || {
            !apps(&windows()).contains(&id.into())
        });
        machine().wait_until_fails_within(format!("pgrep -f -- [-]-app-id={id}"), PATIENCE);
        machine().wait_until_fails_within(format!("pgrep -f '[r]un --app {id} '"), PATIENCE);
    }

    /// Has it do something, and doesn't wait for the end.
    fn begins(&self, command: &str) {
        let (ask, said) = (self.file("ask"), self.file("said"));
        amber(format!(
            "rm -f {said}; printf '%s\\n' {} > {ask}",
            quote(command)
        ));
    }

    /// What it has printed, and the code at its end.
    fn said(&self) -> (i32, String) {
        let said = self.file("said");
        let all = machine().wait_until_succeeds_within(format!("cat {said}"), PATIENCE);
        let all = all.replace('\r', "");
        let all = all.trim_end();
        let (text, code) = all.rsplit_once('\n').unwrap_or(("", all));
        (code.parse().expect("no code"), text.to_owned())
    }

    fn says(&self, command: &str) -> (i32, String) {
        self.begins(command);
        let said = self.said();
        assert!(!asks(), "{command} was a question");
        said
    }

    /// It hangs, and Doma asks. Returns the whole question.
    fn has_to_wait(&self, command: &str) -> String {
        self.begins(command);
        let deny = shows("ask", id("ask.deny").is("disabled", false));
        let question = machine().succeed(format!("test ! -e {} && echo waits", self.file("said")));
        assert_eq!(question.trim(), "waits", "{command} went on: {deny}");
        everything_in("ask")
    }
}

fn asks() -> bool {
    apps(&windows()).contains(&"ask".into())
}

/// Every word in a window.
fn everything_in(window: &str) -> String {
    let tree = screen(json!({"do": "tree", "window": window}));
    fn words(node: &Value, all: &mut Vec<String>) {
        match node {
            Value::Object(parts) => {
                for (key, part) in parts {
                    match part {
                        Value::String(text) if key == "name" || key == "value" => {
                            all.push(text.clone())
                        }
                        _ => words(part, all),
                    }
                }
            }
            Value::Array(parts) => parts.iter().for_each(|part| words(part, all)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    words(&tree, &mut all);
    all.join("\n")
}

/// Clicks a button of the question, which goes away.
fn answer(button: &str) {
    click("ask", id(button));
    wait_until(SOON, "the question stays", || !asks());
}

fn has(question: &str, words: &str) {
    assert!(question.contains(words), "not in it: {words}\n{question}");
}

/// What the owner has.
fn owners_files() {
    amber(
        "mkdir -p Pictures Letters .ssh; echo the sea > Pictures/sea.png; echo dear Ben > Letters/ben.txt; \
         echo secret > .token",
    );
    // Once the folder is there, it is protected, and a shell of the owner can't write into it any more.
    machine()
        .succeed("echo 'User protected' > /home/amber/.ssh/id; chown amber: /home/amber/.ssh/id");
}

/// Before exec, the new process is still the protected program that forked it, as when Firefox opens a tab.
/// With -G, ssh only reads its settings. Only a shell that actually starts can make the Match succeed.
fn protected_program_starts_a_helper() {
    let (code, ssh) = PROBE.says("echo \"$PROBE_SSH\"");
    assert_eq!(code, 0);
    assert!(ssh.starts_with("/nix/store/") && ssh.ends_with("/bin/ssh"));
    // Prove that the guard is enforcing the rule for this very executable.
    let denied =
        machine().wait_until_fails_within(as_owner("LC_ALL=C cat /home/amber/.ssh/id 2>&1"), SOON);
    has(&denied, "Operation not permitted");
    let outside = amber(format!(
        "{} -G -T -F .ssh/id 127.0.0.1 | grep '^user '",
        quote(&ssh)
    ));
    assert_eq!(outside.trim(), "user protected");
    let inside = PROBE.says(
        r#"printf '%s\n' 'Match exec "true"' '  User helper-started' | "$PROBE_SSH" -G -T -F /dev/stdin 127.0.0.1 | grep '^user '"#,
    );
    assert_eq!(inside, (0, "user helper-started".into()));
}

pub fn test() {
    if let Err(problem) = catch_unwind(story) {
        // What a room says is only in the journal.
        if machine().is_on() {
            let (_, said) = machine().execute(
                "journalctl --boot --no-pager --output=short-monotonic | grep -vE 'nix-daemon|runuser|pam_unix' | grep -A9999 'permission-service' | tail -90; \
                 ps -eo pid,ppid,stat,etimes,args --forest | grep -E -B1 -A14 '[d]oma-room run' | cut -c1-260",
            );
            log(&said);
        }
        resume_unwind(problem);
    }
}

fn story() {
    machine().start();
    start_fresh();
    owners_files();

    subtest("An app asks at its first start, and nothing of it runs before");
    PROBE.open();
    first_start_is_ready();
    has(&everything_in("ask"), "Probe starts for the first time.");
    machine().fail("pgrep -f -- [-]-app-id=probe");
    answer("ask.start");
    PROBE.is_open();
    machine().succeed("pgrep -f '[r]un --app probe '");

    subtest("It opens a picture by itself, and has to wait for a yes, which counts for that one");
    let question = PROBE.has_to_wait("cat ~/Pictures/sea.png");
    has(&question, "Probe wants to open sea.png in Pictures.");
    machine().screenshot("01-question");
    answer("ask.this");
    assert_eq!(PROBE.said(), (0, "the sea".into()));

    subtest("After a no, it gets an error, and nobody asks again");
    let question = PROBE.has_to_wait("cat ~/Letters/ben.txt");
    has(&question, "ben.txt");
    answer("ask.deny");
    let (code, said) = PROBE.said();
    assert!(code != 0 && said.contains("Permission denied"), "{said}");
    stays_as_it_was_answered();

    subtest("Nothing of the owner's shows that has a dot in front, and no other program");
    let (_, dots) = PROBE.says("ls -A ~ | grep '^\\.' | sort");
    assert_eq!(dots, ".cache\n.config\n.local");
    let (_, secrets) = PROBE.says("cat ~/.token ~/.ssh/id");
    let missing = secrets.matches("No such file or directory").count();
    assert_eq!(missing, 2, "{secrets}");
    // Its terminal, the script in there, what looks around, and what Doma starts them with.
    let (_, programs) = PROBE.says("cat /proc/[0-9]*/comm");
    let programs: BTreeSet<&str> = programs.lines().collect();
    assert_eq!(programs, ["cat", "doma-room", "foot", "hands"].into());

    subtest("It reaches nothing of the system around it");
    let (_, seen) = PROBE.says("ls -A /run /run/user/1000 /run/user/1000/doma");
    log(&seen);
    for name in ["desktop.sock", "wayland-shell", "wrappers", "keep.sock"] {
        let shows = seen.lines().any(|line| line.ends_with(name));
        assert!(!shows, "{name}: {seen}");
    }
    let (_, network) = PROBE.says("cat /proc/net/dev; cat /etc/shadow");
    assert!(!network.contains("eth"), "{network}");
    assert!(!network.contains("root:"), "{network}");
    let bus = "dbus-send --session --print-reply --dest";
    let (_, names) = PROBE.says(&format!(
        "{bus}=org.freedesktop.DBus / org.freedesktop.DBus.ListNames"
    ));
    assert!(names.contains("org.freedesktop.DBus"), "{names}");
    assert!(!names.contains("os.doma"), "{names}");
    for service in [
        "os.doma.Permissions",
        "os.doma.Session",
        "org.freedesktop.systemd1",
    ] {
        let (code, answer) =
            PROBE.says(&format!("{bus}={service} / org.freedesktop.DBus.Peer.Ping"));
        assert_ne!(code, 0, "{service} answers: {answer}");
    }

    subtest("The answers are on the disk, in a folder that a restart keeps, and count from there");
    PROBE.close();
    in_session("systemctl --user stop doma-permission-service");
    wait_until(SOON, "the answers are gone after a restart", || {
        kept().contains(&"~/.local/state".into())
    });
    PROBE.open();
    // Nobody asks about its start any more.
    PROBE.is_open();
    stays_as_it_was_answered();

    subtest("A protected program can start a helper in its room");
    protected_program_starts_a_helper();
}

/// The yes for the picture and the no for the letter, without another question.
fn stays_as_it_was_answered() {
    assert_eq!(PROBE.says("cat ~/Pictures/sea.png"), (0, "the sea".into()));
    let (code, said) = PROBE.says("cat ~/Letters/ben.txt");
    assert!(code != 0 && !said.contains("dear"), "{said}");
}
