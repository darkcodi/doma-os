//! Apps that ask (docs/APP_ISOLATION.md), on a real system: with its bus, its services, its compositor and its kernel.
//!
//! The computer has an older Doma at first, and one app. After the update that app goes on as it was, and one that comes after it
//! gets a room. In there it has to wait for the owner's answer, a no still counts after a restart, and an app that was allowed
//! everything works as on any other computer.
//!
//! Both apps are terminals that do what is written into a file of theirs (`nix/tests/lib/asking-apps.nix`).

use doma_machines::*;

const SESSION: &str = "os.doma.Session /os/doma/Session os.doma.Session1";
const ANSWERS: &str = "/home/amber/.local/state/doma/permissions";

/// One of the two apps, and where it has its files as the owner sees them.
struct App {
    id: &'static str,
    home: &'static str,
}

const PROBE: App = App {
    id: "probe",
    home: "/home/amber/.local/share/doma/rooms/probe/home",
};
/// The same one without a room.
const FREE_PROBE: App = App {
    id: "probe",
    home: "/home/amber",
};
const VETERAN: App = App {
    id: "veteran",
    home: "/home/amber",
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

/// What the owner has. A restart clears it away.
fn owners_files() {
    amber(
        "mkdir -p Pictures Letters; for name in sea shore dune; do echo the $name > Pictures/$name.png; done; \
         echo dear Ben > Letters/ben.txt; echo secret > .token; mkdir -p .ssh; echo key > .ssh/id",
    );
}

/// What the profile service does at the end of an installation.
fn install(set: &str) {
    amber(format!(
        "ln -sfn {set} /nix/var/nix/profiles/per-user/amber/profile"
    ));
}

fn opens_in_a_room(name: &str, window: &str) {
    in_session(format!(
        "busctl --user call {SESSION} Open sass {name} 0 \"\""
    ));
    click("ask", id("ask.start"));
    wait_for_window(window);
    machine().succeed(format!("pgrep -f '[r]un --app {name} '"));
    screen_settles();
    photo(&format!("01-{name}"));
    bring(&[window]);
    press("meta_l-q");
}

pub fn test() {
    let web = machine_named("web");
    let next = fact("now");
    start_all();
    web.wait_for_unit("dnsmasq.service");
    started();
    let system = running();

    subtest("Before the update, an app runs as every app did");
    start_fresh();
    owners_files();
    VETERAN.open();
    VETERAN.is_open();
    let (_, seen) = VETERAN.says("echo bookmark > ~/.config/veteran/data; cat ~/.token");
    assert_eq!(seen, "secret");
    machine().fail(format!("test -e {ANSWERS}"));
    machine().wait_until_succeeds_within(
        "! systemctl is-active user@$(id -u greeter).service",
        PATIENCE,
    );

    subtest("The update comes while it is open, and it goes on without a room and with its data");
    machine().succeed(format!(
        "{system}/specialisation/next/bin/switch-to-configuration test >&2"
    ));
    in_session(format!(
        "busctl --user --timeout=90 call {SESSION} Replace s {next}"
    ));
    desktop_is_up("amber");
    let begun =
        machine().wait_until_succeeds_within(format!("cat {ANSWERS}/.begun.json"), PATIENCE);
    assert_eq!(texts(&json(&begun)["apps-from-before"]), ["veteran"]);
    let home = "cat ~/.config/veteran/data ~/.token";
    assert_eq!(VETERAN.says(home).1, "bookmark\nsecret");
    VETERAN.close();
    VETERAN.open();
    VETERAN.is_open();
    assert_eq!(VETERAN.says(home).1, "bookmark\nsecret");
    machine().fail("pgrep -f '[r]un --app veteran '");

    install(&fact("set"));

    subtest(
        "Ordinary apps that come after it open in a room, one for Wayland and one that only knows X",
    );
    for (name, window) in [("galculator", "galculator"), ("xterm", "XTerm")] {
        opens_in_a_room(name, window);
    }

    subtest("An app asks at its first start, and nothing of it runs before");
    PROBE.open();
    let start = shows("ask", id("ask.start").is("disabled", false));
    log(&start.to_string());
    has(&everything_in("ask"), "Probe starts for the first time.");
    machine().fail("pgrep -f -- [-]-app-id=probe");
    photo("02-first-start");
    // The other rows stay as they are. This one says No by itself.
    click("ask", id("ask.home.ask"));
    answer("ask.start");
    PROBE.is_open();
    photo("03-in-its-room");

    subtest("In its room there is nothing of the owner's that shows in no folder, and nobody else");
    let (_, dots) =
        PROBE.says("ls -A ~ | grep '^\\.' | sort | tr '\\n' ' '; cat ~/.token ~/.ssh/id");
    assert!(
        !dots.contains(".ssh") && !dots.contains(".token "),
        "{dots}"
    );
    assert!(!dots.contains("secret") && !dots.contains("key"), "{dots}");
    let (_, others) = PROBE.says("cat /proc/[0-9]*/comm");
    for name in ["foot", "bash"] {
        assert!(others.contains(name), "{others}");
    }
    for name in ["systemd", "doma-compositor", "doma-taskbar", "dbus-broker"] {
        assert!(!others.contains(name), "{others}");
    }
    let (_, others) = PROBE.says("ls -A /run /run/user/1000 /run/user/1000/doma; ls /nix/store");
    for name in ["desktop.sock", "current-system", "-veteran", "wrappers"] {
        assert!(!others.contains(name), "{name}: {others}");
    }
    let (_, names) = PROBE.says(
        "dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames",
    );
    assert!(!names.contains("os.doma"), "{names}");
    for service in [
        "os.doma.Permissions",
        "os.doma.Session",
        "org.freedesktop.systemd1",
    ] {
        let (code, answer) = PROBE.says(&format!(
            "dbus-send --session --print-reply --dest={service} / org.freedesktop.DBus.Peer.Ping"
        ));
        assert_ne!(code, 0, "{service} answers: {answer}");
    }
    let (_, network) = PROBE.says("cat /proc/net/dev; id -u; cat /etc/shadow");
    assert!(
        !network.contains("eth") && !network.contains("ens"),
        "{network}"
    );
    assert!(!network.contains("root:"), "{network}");

    subtest("It opens a picture by itself, and has to wait for a yes, which counts for that one");
    let question = PROBE.has_to_wait("cat ~/Pictures/sea.png");
    has(&question, "Probe wants to open sea.png in Pictures.");
    photo("04-file");
    answer("ask.this");
    assert_eq!(PROBE.said(), (0, "the sea".into()));
    assert_eq!(PROBE.says("cat ~/Pictures/sea.png"), (0, "the sea".into()));
    let question = PROBE.has_to_wait("echo x > ~/Pictures/sea.png");
    has(&question, "Probe wants to change sea.png in Pictures.");
    answer("ask.deny");
    assert_ne!(PROBE.said().0, 0);
    assert_eq!(amber("cat Pictures/sea.png"), "the sea\n");

    subtest("After a no, it gets an error, and nobody asks again");
    let question = PROBE.has_to_wait("cat ~/Letters/ben.txt");
    has(&question, "ben.txt");
    answer("ask.deny");
    let (code, said) = PROBE.said();
    assert!(code != 0 && said.contains("Permission denied"), "{said}");
    let refused = PROBE.says("cat ~/Letters/ben.txt");
    assert!(refused.0 != 0 && !refused.1.contains("dear"), "{refused:?}");

    subtest("Each address is a question, and after a no it is as if there were no connection");
    let page = |address: &str| format!("curl -sS -m 100 http://{address}/ 2>&1");
    let question = PROBE.has_to_wait(&page("pictures.example"));
    has(&question, "Probe wants to use the internet.");
    has(&question, "pictures.example");
    photo("05-internet");
    answer("ask.allow");
    assert_eq!(PROBE.said(), (0, "the page of pictures.example".into()));
    assert_eq!(PROBE.says(&page("pictures.example")).0, 0);
    has(
        &PROBE.has_to_wait(&page("tracker.example")),
        "tracker.example",
    );
    answer("ask.deny");
    let (code, said) = PROBE.said();
    // Its name isn't found, or the network is unreachable. Nothing says that somebody has refused.
    assert!(matches!(code, 6 | 7), "{code}: {said}");
    assert!(
        !said.to_lowercase().contains("denied") && !said.contains("refused"),
        "{said}"
    );
    let question = PROBE.has_to_wait(&page(&fact("router")));
    has(&question, "Probe wants to use a device at home.");
    has(&question, &fact("router"));
    answer("ask.allow");
    assert_eq!(PROBE.said().0, 0);

    subtest("A program that didn't come with it is a question, and then runs in the same room");
    let question = PROBE.has_to_wait("hello; echo ended");
    has(&question, "Probe wants to start hello.");
    answer("ask.allow");
    assert_eq!(PROBE.said().1, "Hello, world!\nended");

    subtest("So is a link for another app");
    machine().succeed("rm -f /home/amber/.config/veteran/opened");
    let question = PROBE.has_to_wait("xdg-open https://pictures.example/sea");
    has(&question, "Veteran");
    has(&question, "https://pictures.example/sea");
    photo("06-link");
    answer("ask.allow");
    machine().wait_until_succeeds_within(
        "grep -Fx https://pictures.example/sea /home/amber/.config/veteran/opened",
        PATIENCE,
    );

    subtest("After a restart, a no is still a no and a yes a yes, and nobody asks");
    // The disk has the first version, because QEMU starts it by itself. On a real computer, the boot menu leads to the last one.
    kernel_parameters(&format!("init={system}/specialisation/next/init"));
    restart();
    sign_in();
    owners_files();
    PROBE.open();
    PROBE.is_open();
    let refused = PROBE.says("cat ~/Letters/ben.txt");
    assert!(refused.0 != 0 && !refused.1.contains("dear"), "{refused:?}");
    assert_eq!(PROBE.says("cat ~/Pictures/sea.png"), (0, "the sea".into()));
    assert_ne!(PROBE.says("echo x > ~/Pictures/sea.png").0, 0);
    machine().wait_until_succeeds_within("getent ahostsv4 pictures.example", PATIENCE);
    assert_eq!(PROBE.says(&page("pictures.example")).0, 0);
    assert_ne!(PROBE.says(&page("tracker.example")).0, 0);
    PROBE.close();
    VETERAN.open();
    VETERAN.is_open();
    assert_eq!(VETERAN.says("cat ~/.token").1, "secret");
    machine().fail("pgrep -f '[r]un --app veteran '");

    subtest("An app that may do everything has no room, and works as on any other computer");
    machine().succeed(format!("rm {ANSWERS}/probe.json"));
    in_session("systemctl --user restart doma-permission-service.service");
    PROBE.open();
    allow_everything();
    FREE_PROBE.is_open();
    machine().fail("pgrep -f '[r]un --app probe '");
    assert_eq!(
        FREE_PROBE.says("cat ~/.token ~/Letters/ben.txt").1,
        "secret\ndear Ben"
    );
    assert_eq!(FREE_PROBE.says(&page("tracker.example")).0, 0);
    let (_, others) = FREE_PROBE.says("cat /proc/[0-9]*/comm");
    assert!(others.contains("doma-taskbar"), "{others}");
}
