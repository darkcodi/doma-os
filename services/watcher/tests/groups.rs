//! The watcher with the real systemd and kernel, and a compositor that stands in. Runs in a small virtual machine, see
//! `crates/small-vm/src/main.rs`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use doma_bus::WatcherProxy;
use doma_bus::types::{Deed, Noticed, Sign, Watched};
use doma_desktop::fake::Fake;
use doma_desktop::{Seen, Sight, ToCompositor, Window};
use doma_watcher::first;
use tokio::sync::mpsc;
use zbus::Connection;

#[path = "common/profile.rs"]
mod profile;

const SOON: Duration = Duration::from_secs(60);
/// A minute and a half until it is sure, and some time to find it on a computer that has much to do.
const SURE: Duration = Duration::from_secs(240);

type Balloon = (String, String);

struct Notifications(mpsc::UnboundedSender<Balloon>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: String,
        _replaces: u32,
        _icon: String,
        title: String,
        text: String,
        _actions: Vec<String>,
        _hints: HashMap<String, zbus::OwnedVariant>,
        _time: i32,
    ) -> u32 {
        self.0.send((title, text)).unwrap();
        7
    }
}

/// An app in a group of its own.
struct App {
    child: Child,
    pid: u32,
    group: PathBuf,
}

impl App {
    async fn start(name: &str, script: &str) -> App {
        let unit = format!("app-doma-{name}-1.scope");
        let child = Command::new("systemd-run")
            .args(["--user", "--scope", "--slice=app.slice", "--unit", &unit])
            .args(["bash", "-c", script])
            .spawn()
            .unwrap();
        let user = "/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice";
        let group = Path::new(user).join(unit);
        until("the app has a group", || {
            fs::read_to_string(group.join("cgroup.procs")).is_ok_and(|pids| !pids.is_empty())
        })
        .await;
        // systemd-run becomes the program.
        let pid = child.id();
        App { child, pid, group }
    }

    fn is_low(&self) -> bool {
        fs::read_to_string(self.group.join("cpu.idle")).is_ok_and(|idle| idle.trim() == "1")
    }

    fn weight(&self) -> String {
        let weight = fs::read_to_string(self.group.join("cpu.weight")).unwrap();
        weight.trim().into()
    }

    fn window(&self, id: u64, title: &str) -> Window {
        let window = serde_json::json!({
            "id": id, "app": "firefox", "title": title, "pid": self.pid,
            "bounds": {"x": 0.0, "y": 0.0, "width": 400.0, "height": 300.0},
            "active": false, "visible": true, "has-tree": false,
        });
        serde_json::from_value(window).unwrap()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // With everything that it has started.
        let _ = fs::write(self.group.join("cgroup.kill"), "1");
        let _ = self.child.wait();
    }
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + SOON;
    while !done() {
        assert!(Instant::now() < limit, "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn watcher(budget: &str) -> Child {
    let programs = std::env::var("DOMA_TEST_PROGRAMS").unwrap();
    Command::new(Path::new(&programs).join("doma-watcher"))
        .args([budget, "1"])
        .env("DOMA_LOG", "debug")
        .env("XDG_DATA_DIRS", "/tmp/amber/data")
        .spawn()
        .unwrap()
}

async fn state(proxy: &WatcherProxy<'_>) -> Watched {
    let limit = Instant::now() + SOON;
    loop {
        match proxy.state().await {
            Ok(state) => return serde_json::from_str(&state).unwrap(),
            Err(e) if Instant::now() > limit => panic!("it doesn't answer: {e}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

fn deeds(noticed: &Noticed) -> Vec<Deed> {
    noticed.did.iter().map(|did| did.what).collect()
}

/// systemd's manager for the person.
fn manager() -> rustix::process::Pid {
    let look = doma_processes::Reader::default().look();
    let is_it = |process: &&doma_processes::Process| {
        &*process.name == "systemd" && process.user == rustix::process::getuid().as_raw()
    };
    let found = look.processes.iter().find(is_it).expect("a user manager");
    rustix::process::Pid::from_raw(found.pid).unwrap()
}

fn signal(pid: rustix::process::Pid, signal: rustix::process::Signal) {
    rustix::process::kill_process(pid, signal).unwrap();
}

fn terminate(child: &mut Child) {
    let pid = rustix::process::Pid::from_child(child);
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    assert!(child.wait().unwrap().success());
}

async fn stage() -> (Connection, mpsc::UnboundedReceiver<Balloon>, Fake) {
    assert_eq!(std::env::var("DOMA_TEST_VM").as_deref(), Ok("yes"));
    let _ = fs::remove_dir_all("/tmp/amber/.local/state/doma");
    fs::create_dir_all("/tmp/amber/data/applications").unwrap();
    let file = "[Desktop Entry]\nName=Firefox\n";
    fs::write("/tmp/amber/data/applications/firefox.desktop", file).unwrap();
    let (tell, balloons) = mpsc::unbounded_channel();
    let bus = zbus::connection::Builder::session()
        .serve_at(doma_bus::PROFILE.path, profile::Profile::default())
        .name(doma_bus::PROFILE.bus)
        .serve_at("/org/freedesktop/Notifications", Notifications(tell))
        .name("org.freedesktop.Notifications")
        .build()
        .await
        .unwrap();
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap();
    let _ = fs::remove_dir_all(Path::new(&runtime).join("doma"));
    (bus, balloons, Fake::start(runtime.as_ref()).unwrap())
}

const CIRCLES: &str = "while :; do :; done";

#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn a_stuck_app_is_lowered_until_it_answers() {
    let (bus, mut balloons, desktop) = stage().await;
    let stuck = App::start("firefox", CIRCLES).await;
    // This one works: it moves data, and nobody sees a window of it.
    let works = App::start("packer", "cat /dev/zero > /dev/null").await;
    let fine = App::start("calm", "sleep 1000").await;
    assert_eq!(stuck.weight(), "100");
    desktop.set_window(stuck.window(1, "Tram timetable"));
    let mut watcher = watcher("3");
    let proxy = WatcherProxy::new(&bus).await.unwrap();
    assert_eq!(state(&proxy).await, Watched::default());

    // It asks the window, and there is no answer.
    let limit = Instant::now() + SURE;
    let has_asked = |line: &ToCompositor| matches!(line, ToCompositor::AskForAnswer { id: 1 });
    loop {
        let found = desktop.has_heard("watcher", has_asked);
        if found {
            break;
        }
        assert!(Instant::now() < limit, "nobody asked the window");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let silent = |silent| Window {
        silent,
        active: true,
        ..stuck.window(1, "Tram timetable")
    };
    desktop.set_window(silent(true));
    let balloon = tokio::time::timeout(SURE, balloons.recv()).await;
    let (title, text) = balloon.expect("a balloon").unwrap();
    assert_eq!(title, "Firefox isn't responding");
    assert!(
        text.contains("Doma lets everything else go first"),
        "{text}"
    );
    until("its priority is low", || stuck.is_low()).await;
    assert!(!works.is_low() && !fine.is_low());
    let mut now = state(&proxy).await;
    while now.noticed[0].did.len() < 3 {
        // It writes down that it has told somebody once it has.
        tokio::time::sleep(Duration::from_millis(20)).await;
        now = state(&proxy).await;
    }
    let [noticed] = &now.noticed[..] else {
        panic!("{now:?}")
    };
    assert_eq!(
        (&*noticed.name, &*noticed.part),
        ("Firefox", "Tram timetable")
    );
    assert!(noticed.lowered && !noticed.over);
    assert_eq!(deeds(noticed), [Deed::Noticed, Deed::Lowered, Deed::Told]);
    assert_eq!(noticed.signs[0], Sign::Silent);
    assert_eq!(noticed.signs[2], Sign::Pauses { a_minute: 0 });

    // It answers after all.
    desktop.set_window(silent(false));
    until("its priority is as before", || !stuck.is_low()).await;
    assert_eq!(stuck.weight(), "100");
    let now = state(&proxy).await;
    assert!(now.noticed[0].over);
    assert_eq!(deeds(&now.noticed[0]).last(), Some(&Deed::BackByItself));
    assert!(balloons.try_recv().is_err(), "one balloon is enough");
    terminate(&mut watcher);
}

#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn every_way_back_works() {
    let (bus, mut balloons, desktop) = stage().await;
    let stuck = App::start("firefox", CIRCLES).await;
    let silent = Window {
        silent: true,
        ..stuck.window(1, "Tram timetable")
    };
    desktop.set_window(silent);
    let mut first = watcher("3");
    let balloon = tokio::time::timeout(SURE, balloons.recv()).await;
    balloon.expect("a balloon").unwrap();
    until("its priority is low", || stuck.is_low()).await;

    // Cut off. The next one puts back what it finds.
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(stuck.is_low());
    let mut second = watcher("3");
    until("its priority is as before", || !stuck.is_low()).await;
    let proxy = WatcherProxy::new(&bus).await.unwrap();
    let old = state(&proxy).await;
    assert_eq!(deeds(&old.noticed[0]).last(), Some(&Deed::BackAtEnd));

    // It is still stuck. Then the session ends, or Doma is replaced.
    tokio::time::timeout(SURE, balloons.recv())
        .await
        .expect("a balloon");
    until("its priority is low", || stuck.is_low()).await;
    terminate(&mut second);
    assert!(!stuck.is_low());

    // Somebody says that it is fine, and then that it always is.
    let mut third = watcher("3");
    tokio::time::timeout(SURE, balloons.recv())
        .await
        .expect("a balloon");
    until("its priority is low", || stuck.is_low()).await;
    let id = state(&proxy).await.noticed[0].id;
    // systemd has no time right now, and the watcher doesn't wait for it forever.
    let systemd = manager();
    signal(systemd, rustix::process::Signal::STOP);
    proxy.put_back(id).await.unwrap();
    let asked = Instant::now();
    let now = state(&proxy).await;
    assert!(asked.elapsed() < Duration::from_secs(20));
    assert!(now.noticed[0].over && stuck.is_low());
    signal(systemd, rustix::process::Signal::CONT);
    until("its priority is as before", || !stuck.is_low()).await;
    proxy.leave_alone("firefox", "Firefox", true).await.unwrap();
    let now = state(&proxy).await;
    assert_eq!(deeds(&now.noticed[0]).last(), Some(&Deed::BackAsked));
    assert_eq!(now.left_alone["firefox"], "Firefox");
    let quiet = tokio::time::timeout(Duration::from_secs(120), balloons.recv()).await;
    assert!(quiet.is_err(), "it is left alone: {quiet:?}");
    terminate(&mut third);

    // A watcher was cut off, and nothing of what it had written down is left.
    fs::write(stuck.group.join("cpu.idle"), "1").unwrap();
    fs::remove_dir_all("/tmp/amber/.local/state/doma").unwrap();
    assert!(stuck.is_low());
    let mut fourth = watcher("60");
    until("its priority is as before", || !stuck.is_low()).await;
    assert_eq!(stuck.weight(), "100");
    terminate(&mut fourth);
}

/// How often it wakes up, and what that costs, for docs/PERFORMANCE.md.
#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn at_rest_it_sleeps() {
    let (bus, _balloons, _desktop) = stage().await;
    let mut apps = Vec::new();
    for number in 0..50 {
        apps.push(App::start(&format!("calm{number}"), "sleep 1000 & sleep 1000 & wait").await);
    }
    // A player: a little all the time.
    apps.push(
        App::start(
            "player",
            "exec 3<> <(:); while :; do for i in {1..2000}; do :; done; read -t 0.1 -u 3; done",
        )
        .await,
    );
    let mut watcher = watcher("60");
    let proxy = WatcherProxy::new(&bus).await.unwrap();
    state(&proxy).await;
    // The timers for all that started just now.
    tokio::time::sleep(Duration::from_secs(5)).await;
    let look = || {
        let read = |name| fs::read_to_string(format!("/proc/{}/{name}", watcher.id())).unwrap();
        let status = read("status");
        let number = |what: &str| {
            let mut lines = status.lines();
            let line = lines.find_map(|line| line.strip_prefix(what)).unwrap();
            line.trim_matches(|c: char| !c.is_ascii_digit())
                .parse::<u64>()
                .unwrap()
        };
        let used: u64 = read("schedstat")
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        (
            number("voluntary_ctxt_switches:"),
            used,
            number("VmRSS:"),
            number("RssAnon:"),
        )
    };
    let before = look();
    tokio::time::sleep(Duration::from_secs(60)).await;
    let after = look();
    let wakeups = after.0 - before.0;
    println!(
        "in 60 s beside 51 apps: {wakeups} wakeups, {:.3} ms of a processor; {} KB of memory, {} KB of them its own",
        (after.1 - before.1) as f64 / 1e6,
        after.2,
        after.3
    );
    assert_eq!(wakeups, 0);
    terminate(&mut watcher);
}

#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn when_memory_runs_short_it_says_who_holds_the_most() {
    let (bus, mut balloons, _desktop) = stage().await;
    let memory = || doma_processes::Reader::default().look().computer;
    let (all, free) = (memory().memory, memory().free);
    // It keeps all that it reads, until the end that never comes. Nothing of that can be compressed.
    let holds =
        |bytes: u64| format!("(head -c {bytes} /dev/urandom; sleep 1000) | tail -c {bytes}");
    let bytes = free - all / 16;
    let most = App::start("firefox", &holds(bytes)).await;
    let number = |name: &str| {
        let text = fs::read_to_string(most.group.join(name)).unwrap();
        text.trim().parse::<u64>().unwrap()
    };
    until("it holds that much", || number("memory.current") > bytes).await;
    // A part of it is moved into compressed memory, as happens over time. It still holds that.
    let _ = fs::write(most.group.join("memory.reclaim"), "300M");
    let swapped = number("memory.swap.current");
    assert!(swapped > 200 << 20, "{swapped}");
    let mut watcher = watcher("60");
    let proxy = WatcherProxy::new(&bus).await.unwrap();
    state(&proxy).await;
    until("the memory is nearly full", || memory().free < all / 10).await;
    // And somebody has to wait for more, because nothing of theirs can go away.
    let waits = App::start("waits", &format!("sleep 1; {}", holds(64 << 20))).await;
    fs::write(waits.group.join("memory.swap.max"), "0").unwrap();
    fs::write(waits.group.join("memory.high"), "8M").unwrap();

    let balloon = tokio::time::timeout(SURE, balloons.recv()).await;
    let (title, text) = balloon.expect("a balloon").unwrap();
    assert_eq!(title, "The memory is nearly full");
    assert!(text.starts_with("Firefox holds "), "{text}");
    println!("{text}");
    assert!(!most.is_low(), "it may well be what somebody works with");
    let now = state(&proxy).await;
    let [Sign::Holds { bytes: held, .. }] = now.noticed[0].signs[..] else {
        panic!("{now:?}")
    };
    assert!(held >= bytes, "{held} of {bytes}");
    // The next one could come in ten minutes.
    let again = tokio::time::timeout(Duration::from_secs(10), balloons.recv());
    assert!(again.await.is_err());
    terminate(&mut watcher);
}

fn seen(app: &App, sight: Sight) -> Seen {
    Seen {
        app: "somebody".into(),
        pid: Some(app.pid),
        sight,
        runs: None,
    }
}

/// How often this program has slept and gone on.
fn wakeups(child: &Child) -> u64 {
    let status = fs::read_to_string(format!("/proc/{}/status", child.id())).unwrap();
    let mut lines = status.lines();
    let line = lines.find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"));
    line.unwrap().trim().parse().unwrap()
}

#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn whoever_is_seen_goes_first() {
    let (bus, mut balloons, desktop) = stage().await;
    let editor = App::start("editor", "sleep 1000").await;
    let video = App::start("video", "sleep 1000").await;
    // An older app, whose window belongs to the program that shows all of them.
    let steam = App::start("steam", "sleep 1000").await;
    // A call. Its sound has to be on time.
    let call = App::start("call", "chrt -r 1 sleep 1000").await;
    let own = App::start("own", "sleep 1000").await;
    let set = Command::new("systemctl")
        .args([
            "--user",
            "set-property",
            "--runtime",
            "app-doma-own-1.scope",
        ])
        .arg("CPUWeight=400")
        .status();
    assert!(set.unwrap().success());
    // Terminal, and a tab of it with a build.
    let terminal = App::start("terminal", "sleep 1000").await;
    let tab = Command::new("systemd-run")
        .args([
            "--user",
            "--scope",
            "--slice=app.slice",
            "--unit=doma-tab-77",
        ])
        .args(["sleep", "1000"])
        .spawn();
    let tab = App {
        group: editor.group.with_file_name("doma-tab-77.scope"),
        pid: tab.as_ref().unwrap().id(),
        child: tab.unwrap(),
    };
    until("the tab has a group", || tab.group.exists()).await;

    let older = |sight| Seen {
        app: "steam_app_570".into(),
        pid: Some(std::process::id()),
        ..seen(&steam, sight)
    };
    let window = |sight| Seen {
        runs: Some(tab.pid),
        ..seen(&terminal, sight)
    };
    use Sight::{Front, Hidden, Part};
    let show = |sights: [Sight; 6]| {
        desktop.set_seen(vec![
            seen(&editor, sights[0]),
            seen(&video, sights[1]),
            older(sights[2]),
            seen(&call, sights[3]),
            seen(&own, sights[4]),
            window(sights[5]),
        ]);
    };
    let all = [&editor, &video, &steam, &call, &own, &terminal, &tab];
    let weights = || all.map(|app| app.weight().parse::<u64>().unwrap());
    let (front, part, in_tab) = (first::FRONT, first::PART, first::TAB);

    show([Front, Part, Hidden, Part, Hidden, Hidden]);
    let mut watcher = watcher("60");
    let proxy = WatcherProxy::new(&bus).await.unwrap();
    state(&proxy).await;
    let what = "who is seen goes first";
    until(what, || {
        weights() == [front, part, 100, part, 400, 100, 100]
    })
    .await;
    // The call stays above the last step because of its sound, and nobody touches what somebody has set.
    show([Hidden, Hidden, Front, Hidden, Front, Part]);
    until(what, || {
        weights() == [100, 100, front, part, 400, part, in_tab]
    })
    .await;

    // Somebody goes through all windows with Alt+Tab.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = wakeups(&watcher);
    for at in (0..40).map(|at| at % 6) {
        let mut sights = [Part; 6];
        sights[at] = Front;
        show(sights);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    show([Front, Hidden, Hidden, Hidden, Hidden, Hidden]);
    let last = [front, 100, 100, part, 400, 100, 100];
    until(what, || weights() == last).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = wakeups(&watcher);
    println!("41 changes within 0.2 s: {} wakeups", after - before);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(wakeups(&watcher), after, "at rest it sleeps");

    // It is cut off, and meanwhile somebody works with something else. The next one finds what is wrong.
    watcher.kill().unwrap();
    watcher.wait().unwrap();
    assert_eq!(weights(), last);
    show([Hidden, Front, Hidden, Hidden, Hidden, Hidden]);
    let mut next = self::watcher("3");
    state(&proxy).await;
    until(what, || weights() == [100, front, 100, part, 400, 100, 100]).await;

    // An app that is stuck goes last, also in front, and has its place again once it answers.
    let stuck = App::start("firefox", CIRCLES).await;
    let silent = |silent| Window {
        silent,
        ..stuck.window(1, "Tram timetable")
    };
    desktop.set_window(silent(true));
    desktop.set_seen(vec![seen(&stuck, Front), seen(&video, Part)]);
    until("it is in front", || stuck.weight() == front.to_string()).await;
    tokio::time::timeout(SURE, balloons.recv())
        .await
        .expect("a balloon");
    until("its priority is low", || stuck.is_low()).await;
    desktop.set_seen(vec![seen(&stuck, Part), seen(&video, Front)]);
    until("the video is in front", || {
        video.weight() == front.to_string()
    })
    .await;
    assert!(stuck.is_low());
    desktop.set_window(silent(false));
    until("it has its place again", || {
        !stuck.is_low() && stuck.weight() == part.to_string()
    })
    .await;

    // The desktop ends, or is replaced.
    terminate(&mut next);
    assert_eq!(weights(), [100, 100, 100, 100, 400, 100, 100]);
    assert_eq!(stuck.weight(), "100");
}
