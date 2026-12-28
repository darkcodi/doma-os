//! "Who goes first" in docs/ARCHITECTURE.md, on a whole system: greetd, PAM, logind, polkit and systemd have to let the desktop
//! have what it asks for, and nobody else. Everything is read from the kernel.

use doma_machines::*;

/// The first process of amber with this name that is an app, or in a tab of Terminal. The desktop itself is in another group.
fn app(name: &str) -> String {
    let find = format!(
        "for pid in $(pgrep -u amber -x {name}); do grep -q /app.slice/ /proc/$pid/cgroup && echo $pid && exit; done; exit 1"
    );
    machine()
        .wait_until_succeeds(format!("({find})"))
        .trim()
        .into()
}

fn read(file: &str) -> String {
    machine().succeed(format!("cat {file}")).trim().into()
}

/// The folder of the group that a process is in.
fn group(pid: &str) -> String {
    let group = read(&format!("/proc/{pid}/cgroup"));
    format!("/sys/fs/cgroup{}", group.trim_start_matches("0::"))
}

/// Weights change a moment after the windows.
fn weighs(what: &str, pid: &str, expected: &str) {
    let file = format!("{}/cpu.weight", group(pid));
    let mut last = String::new();
    let begin = Instant::now();
    while begin.elapsed() < SOON {
        last = read(&file);
        if last == expected {
            return log(&format!("{what}: {file} is {last}"));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("{what}: {file} is {last} and not {expected}");
}

fn ends_at(what: &str, pid: &str, expected: &str) {
    let mark = read(&format!("/proc/{pid}/oom_score_adj"));
    log(&format!("{what}: oom_score_adj is {mark}"));
    assert_eq!(mark, expected, "{what}");
}

/// Tries to take the compositor's priority from the shell in the window in front, and leaves a program running there.
fn a_shell_tries(said: &str, seconds: u32) {
    machine().send_chars(format!(
        "chrt -r 1 true; echo $? > /tmp/{said}; sleep {seconds}\n"
    ));
    machine().wait_until_succeeds(format!("test -s /tmp/{said}"));
    assert_eq!(read(&format!("/tmp/{said}")), "1", "{said} got it");
}

pub fn test() {
    machine().start();
    started();
    start_fresh();

    subtest("The compositor's thread goes before every ordinary program");
    let compositor = machine().succeed("pgrep -u amber -x doma-compositor");
    let compositor = compositor.trim();
    // Its real-time priority and the kind of its turns, SCHED_RR.
    machine().wait_until_succeeds(format!(
        "[ \"$(cut -d ' ' -f 40,41 /proc/{compositor}/stat)\" = '1 2' ]"
    ));

    subtest("The group of the desktop has its weight and its memory");
    let desktop = group(compositor);
    assert!(desktop.ends_with(".scope"), "{desktop}");
    weighs("the desktop", compositor, "1000");
    let all = machine().succeed("awk '/^MemTotal/ { print $2 }' /proc/meminfo");
    let all = all.trim().parse::<u64>().unwrap() << 10;
    // As in services/session-manager/src/groups.rs. The kernel counts in pages.
    let kept = if all > 4 << 30 { 300 << 20 } else { all / 25 };
    let kept = (kept / 4096 * 4096).to_string();
    let person = desktop.rsplit_once('/').unwrap().0;
    for place in [&desktop, person, person.rsplit_once('/').unwrap().0] {
        let memory = read(&format!("{place}/memory.min"));
        log(&format!("{place}/memory.min is {memory}, of {all}"));
        assert_eq!(memory, kept, "{place}");
    }
    let sound = format!("{person}/user@1000.service/session.slice/cpu.weight");
    assert_eq!(read(&sound), "1000");
    machine().fail("journalctl -b | grep -F 'the desktop has to share'");

    subtest("The app in front goes before the one behind it, and that one before a hidden one");
    let explorer = app("doma-explorer");
    open_app("foot");
    wait_for_window("foot");
    let foot = app("foot");
    weighs("foot, in front", &foot, "1001");
    weighs("Explorer, behind it", &explorer, "801");
    a_shell_tries("foot", 4321);
    open_app("terminal");
    shows("terminal", id("terminal.screen").is("focused", true));
    click("terminal", id("window.terminal.maximize"));
    a_shell_tries("terminal", 4322);
    let build = machine().succeed("pgrep -xf 'sleep 4322'");
    let (terminal, build) = (app("doma-terminal"), build.trim());
    weighs("Terminal, in front", &terminal, "1001");
    weighs("a build in Terminal", build, "301");
    weighs("foot, hidden", &foot, "100");
    weighs("Explorer, hidden", &explorer, "100");

    subtest("When memory runs out, a build ends first, then apps, and the desktop last");
    ends_at("the compositor", compositor, "0");
    ends_at("Explorer", &explorer, "200");
    ends_at("foot", &foot, "300");
    ends_at("a build in Terminal", build, "400");

    subtest("Nobody else may take the compositor's priority, also not what it starts itself");
    in_session(
        "sh -c 'busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass xterm 0 \"\"'",
    );
    wait_for_window("XTerm");
    machine().succeed("pgrep -u amber -x Xwayland");
    let may = machine().succeed(
        "for pid in $(pgrep -u amber); do grep -qE '^Max realtime priority +0 +0 ' /proc/$pid/limits || cat /proc/$pid/comm; done | sort -u",
    );
    log(&format!("may take it: {may:?}"));
    // The session manager needs it to hand it on. Names end after 15 letters.
    let may: Vec<&str> = may.lines().collect();
    assert_eq!(may, ["doma-compositor", "doma-session-ma"]);
}
