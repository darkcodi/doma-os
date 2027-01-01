//! The real profile service on a bus of its own, with a made-up Firefox in a temporary home folder, and a made-up addons.mozilla.org on loopback. **No
//! test can reach the Firefox of whoever runs it:** the program itself has none here, so this test program starts it with one.
//!
//! `src/firefox/tests` has every rule about a single look. Here is what the rest of the service does with it: who has clicked, what Your changes says,
//! what goes into a version, and who is asked.

mod common;
#[allow(dead_code, reason = "The tests of single looks need more of it.")]
#[path = "../src/firefox/tests/made_up.rs"]
mod made_up;
/// The program, which this one starts.
#[allow(dead_code)]
#[path = "../src/main.rs"]
mod program;

use clap::Parser;
use common::{Computer, Listener, Network, Prompt, git, in_time};
use doma_bus::types::{Ask, Incoming, JobState, Status, Uncommitted};
use doma_firefox_files::reader::testing;
use doma_history::{FIRST_SETTINGS_KEY, Repository};
use doma_profile_service::firefox::Theirs;
use made_up::{Files, NAME, Process};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

pub const LOCK: &str = ".parentlock";

const PROFILE: &str = "schema = 1\nname = \"Studio\"\nbuild = \"1.0\"\n\n[software]\napps = []\n";
const FOLDER: &str = ".config/doma/hosts/desktop";
const SETTINGS: &str = ".config/doma/hosts/desktop/firefox.toml";

/// Opens nothing.
const PAGE: &str = "browser.startup.page";
const PAGE_LINE: &str = "\"browser.startup.page\" = 3  # Open previous windows and tabs\n";
const ON: &str =
    "[firefox-settings]\n\"browser.startup.page\" = 3  # Open previous windows and tabs\n";
/// Opens something.
const CAMERA: &str = "\n[site.\"https://meet.example\"]\ncamera = \"allow\"\n";
const MICROPHONE: &str = "\n[site.\"https://talk.example\"]\nmicrophone = \"allow\"\n";

const LINE: &str = "DOMA_TRIED_LINE";
const STORE: &str = "DOMA_TRIED_STORE";

/// Not a test by itself: the profile service, which [`Tried::new`] starts under its own name.
#[test]
fn the_service() {
    let Ok(line) = std::env::var(LINE) else {
        return;
    };
    testing::read_with(env!("CARGO_BIN_EXE_doma-firefox-reader").into());
    let words = ["doma-profile-service"].into_iter().chain(line.split(' '));
    let store = std::env::var(STORE).unwrap();
    let served = program::serve(program::Line::parse_from(words), |places| {
        Some(Theirs {
            store,
            ..Theirs::at(places.home.clone())
        })
    });
    served.unwrap();
}

/// Not a test by itself: a window of Doma, which [`Tried::clicks`] starts beside the service.
#[tokio::test]
async fn a_window() {
    let Ok(method) = std::env::var("DOMA_CLICK") else {
        return;
    };
    let words = std::env::var("DOMA_WORDS").unwrap();
    let words: Vec<String> = serde_json::from_str(&words).unwrap();
    let bus = zbus::Connection::session().await.unwrap();
    let said = call(&bus, &method, &words).await;
    println!("\nSAID {said}");
}

async fn call(bus: &zbus::Connection, method: &str, words: &[String]) -> String {
    let name = doma_bus::PROFILE;
    let service = zbus::Proxy::new(bus, name.bus, name.path, name.interface);
    let service = service.await.unwrap();
    let said = match words {
        [] => in_time(service.call_method(method, &())).await,
        [one] => in_time(service.call_method(method, &(one,))).await,
        _ => panic!("{words:?}"),
    };
    match said {
        Ok(said) => said.body().deserialize::<String>().unwrap_or_default(),
        Err(error) => format!("no: {error}"),
    }
}

/// Answers once the test says so. Until then, the window is there.
#[derive(Clone)]
struct Slow {
    asked: Arc<Mutex<Vec<Ask>>>,
    shows: Arc<Notify>,
    answers: Arc<Notify>,
    answer: Arc<Mutex<&'static str>>,
}

#[zbus::interface(name = "os.doma.Confirm1")]
impl Slow {
    async fn ask(&self, ask: String) -> String {
        let ask = serde_json::from_str(&ask).unwrap();
        self.asked.lock().unwrap().push(ask);
        self.shows.notify_one();
        self.answers.notified().await;
        (*self.answer.lock().unwrap()).to_owned()
    }
}

impl Slow {
    async fn on(computer: &Computer) -> (Slow, zbus::Connection) {
        use zbus::fdo::RequestNameFlags;
        let slow = Slow {
            asked: Arc::default(),
            shows: Arc::default(),
            answers: Arc::default(),
            answer: Arc::new(Mutex::new("yes")),
        };
        let (name, bus) = (doma_bus::CONFIRM, computer.other().await);
        let server = bus.object_server();
        server.at(name.path, slow.clone()).await.unwrap();
        let flags = RequestNameFlags::ALLOW_REPLACEMENT | RequestNameFlags::REPLACE_EXISTING;
        let taken = bus.request_name_with_flags(name.bus, flags);
        taken.await.unwrap();
        (slow, bus)
    }

    /// Waits for the next window, and returns its lines.
    async fn next(&self) -> Vec<String> {
        in_time(self.shows.notified()).await;
        let asked = self.asked.lock().unwrap();
        lines(asked.last().unwrap())
    }

    fn says(&self, answer: &'static str) {
        *self.answer.lock().unwrap() = answer;
        self.answers.notify_one();
    }
}

fn lines(ask: &Ask) -> Vec<String> {
    let lines = ask.differences.iter();
    lines.map(|line| line.text.clone()).collect()
}

/// A computer with the real service and a Firefox that somebody has used.
struct Tried {
    computer: Computer,
}

impl Tried {
    /// The service doesn't run yet, and the profile has no version.
    async fn new() -> Tried {
        Tried::with_store("http://127.0.0.1:9").await
    }

    async fn with_store(store: &str) -> Tried {
        let computer = Computer::empty().await;
        computer.write(".config/doma/doma.toml", PROFILE);
        computer.write(
            &format!("{FOLDER}/hardware.toml"),
            "platform = \"x86_64-linux\"\n",
        );
        let programs = computer.outside("programs");
        fs::create_dir(&programs).unwrap();
        for name in ["doma-trial", "doma-changes"] {
            let mut copy = Command::new("cp");
            let own = std::env::current_exe().unwrap();
            let done = copy.args(["--reflink=auto"]).arg(own);
            let done = done.arg(programs.join(name)).status();
            assert!(done.unwrap().success());
        }
        let service = programs.join("doma-profile-service");
        let text = format!(
            "#!/bin/sh\n{LINE}=\"$*\" {STORE}={store} XDG_SESSION_ID=$(cat {session}) \\\n  exec {trial} --exact the_service --nocapture --test-threads=1\n",
            session = computer.outside("session").display(),
            trial = programs.join("doma-trial").display(),
        );
        fs::write(&service, text).unwrap();
        fs::set_permissions(&service, fs::Permissions::from_mode(0o755)).unwrap();
        let tried = Tried { computer };
        tried.signs_in(1);
        // As a part of the system, so it has no room.
        let package = tried.computer.outside("store/firefox");
        let (entries, about) = (
            package.join("share/applications"),
            package.join("lib/firefox"),
        );
        fs::create_dir_all(&entries).unwrap();
        fs::create_dir_all(&about).unwrap();
        fs::write(entries.join("firefox.desktop"), "").unwrap();
        fs::write(about.join("application.ini"), "[App]\nVersion=162.0.2\n").unwrap();
        let share = tried.computer.outside("system/sw/share");
        fs::create_dir_all(&share).unwrap();
        symlink(&entries, share.join("applications")).unwrap();
        Files::make(&tried.place());
        tried
    }

    /// The same, with a `firefox.toml` in the first version, and the service runs.
    async fn with(settings: &str) -> Tried {
        let mut tried = Tried::new().await;
        tried.computer.write(SETTINGS, settings);
        tried.computer.commit_by_hand();
        tried.computer.start().await;
        tried
    }

    /// Another session from now on, for the next start of the service.
    fn signs_in(&self, number: u32) {
        fs::write(self.computer.outside("session"), number.to_string()).unwrap();
    }

    fn place(&self) -> PathBuf {
        self.computer.home(".config/mozilla/firefox")
    }

    fn firefox(&self) -> Files {
        Files(self.place().join(NAME))
    }

    fn profile(&self) -> String {
        fs::read_to_string(self.computer.home(SETTINGS)).unwrap_or_default()
    }

    /// Somebody clicks in Your changes or in History.
    async fn clicks(&self, method: &str, words: &[&str]) -> String {
        let mut window = Command::new(self.computer.outside("programs/doma-changes"));
        window
            .args(["a_window", "--exact", "--nocapture"])
            .env("DOMA_CLICK", method)
            .env("DOMA_WORDS", serde_json::to_string(words).unwrap())
            .env("DBUS_SESSION_BUS_ADDRESS", self.computer.address());
        let done = tokio::task::spawn_blocking(move || window.output());
        let done = in_time(done).await.unwrap().unwrap();
        let said = String::from_utf8_lossy(&done.stdout).into_owned();
        let said = said.lines().find_map(|line| line.strip_prefix("SAID "));
        said.expect("the window has an answer").to_owned()
    }

    /// Another program asks for the same.
    async fn asks_for(&self, method: &str, words: &[&str]) -> String {
        let words: Vec<String> = words.iter().map(ToString::to_string).collect();
        call(&self.computer.connection, method, &words).await
    }

    async fn ends(&self, listener: &mut Listener, job: &str) {
        let job = listener.end_of(job).await;
        assert_eq!(job.state, JobState::Done, "{:?}", job.error);
    }

    /// Nobody tells about these moments. So it asks for **Your changes** until it is so.
    async fn sees(&self, what: impl Fn() -> bool) {
        in_time(async {
            while !what() {
                self.computer.status().await;
            }
        })
        .await;
    }

    /// What **Your changes** says about Firefox.
    async fn rows(&self) -> Vec<String> {
        let status = self.computer.status().await;
        rows(&status)
            .map(|one| one.difference.text.clone())
            .collect()
    }

    /// The ID of a row.
    async fn row(&self, text: &str) -> String {
        let status = self.computer.status().await;
        let mut all = rows(&status);
        let found = all.find(|one| one.difference.text.contains(text));
        found.expect(text).id.clone()
    }

    /// Which changes commit themselves in half a minute.
    fn commits_itself(&self) -> String {
        let clicks = self
            .computer
            .home(".local/state/doma/automatic-commits.json");
        let clicks = fs::read(clicks).unwrap_or_default();
        let clicks: serde_json::Value = serde_json::from_slice(&clicks).unwrap_or_default();
        clicks["waiting"].to_string()
    }

    /// Waits until Firefox has this line, or hasn't it any more.
    async fn has_line(&self, line: &str, is_there: bool) {
        let firefox = self.firefox();
        self.computer
            .status_until(|_| firefox.has_line(line) == is_there)
            .await;
    }
}

fn rows(status: &Status) -> impl Iterator<Item = &Uncommitted> {
    let all = status.uncommitted.iter();
    all.filter(|one| one.difference.key.starts_with("in-firefox."))
}

fn is_open(status: &Status) -> bool {
    status
        .firefox
        .iter()
        .any(|one| one.starts_with("Firefox is open."))
}

// Both directions.

#[tokio::test]
async fn a_click_in_firefox_is_in_your_changes_and_the_first_one_stays_there() {
    let mut tried = Tried::new().await;
    tried.firefox().sets(PAGE, Some("3"));
    tried.computer.commit_by_hand();
    tried.computer.start().await;
    // Before the service has its name, so before anybody can ask.
    assert!(tried.profile().contains(PAGE_LINE), "{}", tried.profile());
    let status = tried.computer.status().await;
    let keys: Vec<&str> = rows(&status).map(|one| &*one.difference.key).collect();
    assert_eq!(keys, [FIRST_SETTINGS_KEY]);
    assert!(!tried.commits_itself().contains("in-firefox"));

    let commit = tried.computer.proxy().await;
    in_time(commit.commit("Firefox", &[])).await.unwrap();
    assert_eq!(tried.rows().await, Vec::<String>::new());
    // Nobody asks the service for anything now. The kernel says that Firefox has written.
    let mut listener = tried.computer.listen().await;
    tried.firefox().makes_container(6, "Client");
    while !tried.profile().contains("Client") {
        listener.next().await;
    }
    assert_eq!(tried.rows().await, ["Firefox: container “Client” added"]);
    assert!(tried.commits_itself().contains("in-firefox."));
}

#[tokio::test]
async fn what_waits_for_firefox_to_close_says_so_until_it_is_there() {
    let tried = Tried::with(ON).await;
    tried.has_line("\"browser.startup.page\", 3", true).await;
    let process = Process::start(&tried.firefox());
    tried.computer.write(
        SETTINGS,
        "# Nothing\n[firefox-settings]\n\"browser.startup.page\" = 0\n",
    );
    tried.computer.status_until(is_open).await;
    assert!(tried.firefox().has_line("\"browser.startup.page\", 3"));
    tried.firefox().quits();
    process.ends();
    tried.has_line("\"browser.startup.page\", 0", true).await;
    tried.computer.status_until(|status| !is_open(status)).await;
}

#[tokio::test]
async fn a_file_with_a_mistake_stays_and_your_changes_says_it() {
    let tried = Tried::with(ON).await;
    let broken = "[firefox-settings\n\"browser.startup.page\" = 0\n";
    tried.computer.write(SETTINGS, broken);
    let says = |status: &Status| {
        let mut all = status.firefox.iter();
        all.any(|one| one.starts_with("firefox.toml doesn't count"))
    };
    // Whoever looks the next time hears of it.
    in_time(async { while !says(&tried.computer.status().await) {} }).await;
    assert_eq!(tried.profile(), broken);
    assert!(tried.firefox().has_line("\"browser.startup.page\", 3"));
    // What somebody does in the meantime isn't lost.
    tried.firefox().makes_container(6, "Client");
    tried.computer.write(SETTINGS, ON);
    let status = tried.computer.status_until(|status| !says(status)).await;
    assert!(status.firefox.is_empty());
    tried
        .computer
        .status_until(|_| tried.profile().contains("Client"))
        .await;
}

// Who is asked.

#[tokio::test]
async fn only_what_the_window_has_shown_counts() {
    let tried = Tried::with(ON).await;
    let (slow, _bus) = Slow::on(&tried.computer).await;
    tried.computer.write(SETTINGS, format!("{ON}{CAMERA}"));
    assert_eq!(
        slow.next().await,
        ["Firefox: camera allowed for https://meet.example"]
    );
    let ask = slow.asked.lock().unwrap()[0].clone();
    let file = tried.computer.home(SETTINGS).display().to_string();
    assert_eq!((ask.files, &*ask.wants), (vec![file], "change Firefox"));
    // Meanwhile, a program writes one more into the file. Nobody has seen that.
    tried
        .computer
        .write(SETTINGS, format!("{ON}{CAMERA}{MICROPHONE}"));
    let has_seen = |status: &Status| rows(status).count() == 2;
    tried.computer.status_until(has_seen).await;
    assert!(!tried.firefox().has("permissions.sqlite"));
    slow.says("yes");
    assert_eq!(
        slow.next().await,
        ["Firefox: microphone allowed for https://talk.example"]
    );
    let sites = || fs::read(tried.firefox().path("permissions.sqlite")).unwrap_or_default();
    let has = |site: &str| {
        let (sites, site) = (sites(), site.as_bytes());
        sites.windows(site.len()).any(|part| part == site)
    };
    assert!(has("https://meet.example") && !has("https://talk.example"));
    slow.says("no");
    tried
        .computer
        .status_until(|_| tried.profile() == format!("{ON}{CAMERA}"))
        .await;
    assert!(!has("https://talk.example"));
}

#[tokio::test]
async fn no_answer_is_no_no_and_it_is_asked_again_after_the_next_sign_in() {
    let mut tried = Tried::with(ON).await;
    let (slow, _bus) = Slow::on(&tried.computer).await;
    let text = format!("{ON}{CAMERA}");
    tried.computer.write(SETTINGS, &text);
    slow.next().await;
    slow.says("nobody");
    let memory = tried.place().join("doma/memory.json");
    let has_noticed =
        || fs::read_to_string(&memory).is_ok_and(|text| text.contains("meet.example"));
    tried.sees(has_noticed).await;
    // The same session, also if the service is another one.
    tried.computer.stop().await;
    tried.computer.start().await;
    assert_eq!(tried.rows().await.len(), 1);
    assert_eq!(
        (slow.asked.lock().unwrap().len(), tried.profile()),
        (1, text.clone())
    );
    tried.computer.stop().await;
    tried.signs_in(2);
    tried.computer.start().await;
    slow.next().await;
    slow.says("yes");
    let firefox = tried.firefox();
    // Whoever shows what waits hears of it, without asking again and again.
    let is_there = |_: &Status| firefox.has("permissions.sqlite");
    tried.computer.status_until(is_there).await;
    assert_eq!(
        (slow.asked.lock().unwrap().len(), tried.profile()),
        (2, text)
    );
}

/// The list is open to every program, so nobody believes it alone.
#[tokio::test]
async fn another_profile_of_firefox_itself_takes_part_after_a_yes() {
    let mut tried = Tried::with(ON).await;
    tried.has_line("\"browser.startup.page\", 3", true).await;
    let (slow, _bus) = Slow::on(&tried.computer).await;
    let other = Files(tried.place().join("aaaaaaaa.work"));
    fs::rename(Files::make(&tried.computer.outside("other")).0, &other.0).unwrap();
    other.makes_container(6, "Office");
    let list = made_up::LIST.replace(NAME, "aaaaaaaa.work");
    let list = list.replace(
        "[General]",
        "[Profile1]\nName=old\nIsRelative=1\nPath=7u5t2la1.default\n\n[General]",
    );
    fs::write(tried.place().join("list"), list).unwrap();
    fs::rename(
        tried.place().join("list"),
        tried.place().join("profiles.ini"),
    )
    .unwrap();
    let declined = tried.computer.home(".local/state/doma/firefox-stays");
    slow.next().await;
    slow.says("no");
    tried.sees(|| declined.exists()).await;
    let asked = slow.asked.lock().unwrap().remove(0);
    assert_eq!(asked.who, "Firefox");
    assert!(lines(&asked)[0].contains("aaaaaaaa.work"));
    // A no stays one, also after the next sign-in.
    tried.computer.stop().await;
    tried.signs_in(2);
    tried.computer.start().await;
    tried.rows().await;
    assert!(!tried.profile().contains("Office"));
    assert_eq!(slow.asked.lock().unwrap().len(), 0);

    fs::remove_file(declined).unwrap();
    tried.computer.status().await;
    slow.next().await;
    slow.says("yes");
    tried
        .computer
        .status_until(|_| tried.profile().contains("Office"))
        .await;
    assert!(other.has_line("\"browser.startup.page\", 3"));
}

// Discard.

#[tokio::test]
async fn a_row_goes_back_after_a_click_and_a_program_has_to_ask() {
    let tried = Tried::with(&format!("{ON}{CAMERA}")).await;
    let (prompt, _bus) = Prompt::on(&tried.computer, "no").await;
    // What the repository has brought is asked about once, and it is there already.
    let both = format!("{ON}{CAMERA}");
    tried.computer.write(SETTINGS, ON);
    let gone = "camera";
    let id = tried.row(gone).await;
    let said = tried.asks_for("Undo", &[&id]).await;
    assert!(said.starts_with("no: "), "{said}");
    let last = prompt.asked().pop().unwrap();
    assert_eq!(&*last.wants, "take back what has changed in Firefox");
    assert!(lines(&last)[0].contains("https://meet.example"));
    assert_eq!(tried.profile(), ON);
    let before = prompt.asked().len();
    tried.clicks("Undo", &[&id]).await;
    assert_eq!(tried.profile(), both);
    let firefox = tried.firefox();
    let is_there = |_: &Status| firefox.has("permissions.sqlite");
    tried.computer.status_until(is_there).await;
    assert_eq!(prompt.asked().len(), before, "the click was the answer");
}

#[tokio::test]
async fn discarding_what_no_version_has_leaves_firefox_alone_from_then_on() {
    let mut tried = Tried::new().await;
    tried.firefox().sets(PAGE, Some("3"));
    tried.computer.commit_by_hand();
    tried.computer.start().await;
    let id = tried.row("so far").await;
    tried.clicks("Undo", &[&id]).await;
    let off = "[firefox]\nsettings = false\n";
    assert!(tried.profile().ends_with(off));
    tried.firefox().makes_container(6, "Client");
    tried.rows().await;
    assert!(tried.profile().ends_with(off));
    assert!(tried.firefox().has_line("\"browser.startup.page\", 3"));
    // And back on with a click, without a question.
    let (prompt, _bus) = Prompt::on(&tried.computer, "no").await;
    let commit = tried.computer.proxy().await;
    in_time(commit.commit("Off", &[])).await.unwrap();
    tried
        .computer
        .write(SETTINGS, "[firefox]\nbookmarks = false\n");
    tried.sees(|| !prompt.asked().is_empty()).await;
    assert!(!tried.profile().contains("Client"));
}

// History.

/// Two versions: the first one has the camera, the last one hasn't.
async fn with_history() -> (Tried, String) {
    let mut tried = Tried::new().await;
    tried.computer.write(SETTINGS, format!("{ON}{CAMERA}"));
    tried.computer.commit_by_hand();
    let first = tried.computer.git(&["rev-parse", "HEAD"]);
    tried
        .computer
        .write(SETTINGS, CAMERA.replace("allow", "block"));
    tried.computer.commit_by_hand();
    tried.computer.start().await;
    tried.computer.status().await;
    (tried, first)
}

#[tokio::test]
async fn a_visit_by_a_click_needs_no_question_and_firefox_comes_back_with_the_return() {
    let (tried, first) = with_history().await;
    let (prompt, _bus) = Prompt::on(&tried.computer, "no").await;
    let mut listener = tried.computer.listen().await;
    let job = tried.clicks("Visit", &[&first]).await;
    tried.ends(&mut listener, &job).await;
    tried.has_line("\"browser.startup.page\", 3", true).await;
    // A click waits until the return, and nothing is written into the profile.
    let there = tried.profile();
    tried.firefox().makes_container(6, "Client");
    tried.computer.status().await;
    assert_eq!(tried.profile(), there);
    let job = tried.clicks("EndVisit", &[]).await;
    tried.ends(&mut listener, &job).await;
    tried
        .computer
        .status_until(|_| tried.profile().contains("Client"))
        .await;
    assert!(tried.profile().contains("block"));
    tried.has_line("\"browser.startup.page\", 3", false).await;
    assert_eq!(prompt.asked().len(), 0);
}

#[tokio::test]
async fn before_the_sign_in_nobody_has_clicked_so_an_unknown_version_is_asked_about() {
    let (mut tried, first) = with_history().await;
    tried.computer.stop().await;
    let goes = |version: &str| {
        let folder = tried.computer.home(".config/doma");
        let options = doma_history::Options {
            computer: Some("desktop".into()),
            author: "Amber".into(),
            home: Some(tried.computer.home("")),
            ..doma_history::Options::default()
        };
        let repository = Repository::open(&folder, options).unwrap();
        repository.visit(version).unwrap();
    };
    // As `doma-profile-service arrive` does it.
    goes(&first);
    let (slow, _bus) = Slow::on(&tried.computer).await;
    tried.signs_in(2);
    tried.computer.start().await;
    assert_eq!(
        slow.next().await,
        ["Firefox: camera allowed for https://meet.example"]
    );
    // What opens nothing was there before this.
    assert!(tried.firefox().has_line("\"browser.startup.page\", 3"));
    slow.says("yes");
    let firefox = tried.firefox();
    let is_there = |_: &Status| firefox.has("permissions.sqlite");
    tried.computer.status_until(is_there).await;
    let kept = tried.clicks("KeepVersion", &[]).await;
    assert!(!kept.starts_with("no: "), "{kept}");
    tried.computer.status().await;
    assert!(tried.profile().contains("allow"));
}

// Get changes.

/// A repository, and a clone in which a laptop changes the Firefox of this computer.
struct Laptop(PathBuf);

impl Laptop {
    fn of(tried: &Tried, more: &str) -> Laptop {
        let root = tried.computer.outside("");
        let address = tried.computer.outside("remote.git").display().to_string();
        let text = format!("{PROFILE}\n[git]\nprivate = \"file://{address}\"\n{more}");
        tried.computer.write(".config/doma/doma.toml", text);
        tried.computer.commit_by_hand();
        git(
            &root,
            &["clone", "--quiet", "--bare", "home/.config/doma", &address],
        );
        git(&root, &["clone", "--quiet", &address, "laptop"]);
        Laptop(tried.computer.outside("laptop"))
    }

    fn pushes(&self, settings: &str) {
        fs::write(self.0.join("hosts/desktop/firefox.toml"), settings).unwrap();
        git(&self.0, &["add", "--all"]);
        let message = "Firefox\n\nDoma-Computer: laptop";
        git(&self.0, &["commit", "--quiet", "--message", message]);
        git(&self.0, &["push", "--quiet"]);
    }
}

#[tokio::test]
async fn getting_changes_counts_for_what_the_window_has_shown() {
    let mut tried = Tried::new().await;
    tried.computer.write(SETTINGS, ON);
    let laptop = Laptop::of(&tried, "");
    tried.computer.start().await;
    let (prompt, _bus) = Prompt::on(&tried.computer, "no").await;
    let mut listener = tried.computer.listen().await;
    laptop.pushes(&format!("{ON}{CAMERA}"));
    let look = tried.asks_for("Look", &[]).await;
    tried.ends(&mut listener, &look).await;

    // Another program has to ask first.
    let said = tried.asks_for("GetChanges", &[""]).await;
    assert!(said.starts_with("no: "), "{said}");
    let asked = prompt.asked().remove(0);
    assert_eq!(asked.wants, "change Firefox");
    assert_eq!(
        lines(&asked),
        ["Firefox: camera allowed for https://meet.example"]
    );

    let shown = tried.clicks("Incoming", &[]).await;
    let shown: Incoming = serde_json::from_str(&shown).unwrap();
    assert!(shown.differences[0].sensitive);
    let job = tried.clicks("GetChanges", &[""]).await;
    tried.ends(&mut listener, &job).await;
    assert!(tried.profile().contains("camera"));
    assert!(tried.firefox().has("permissions.sqlite"));
    assert_eq!(prompt.asked().len(), 1, "the click was the answer");

    // Nobody has shown this one.
    laptop.pushes(&format!("{ON}{CAMERA}{MICROPHONE}"));
    let look = tried.asks_for("Look", &[]).await;
    tried.ends(&mut listener, &look).await;
    let job = tried.clicks("GetChanges", &[""]).await;
    tried.ends(&mut listener, &job).await;
    while prompt.asked().len() < 2 {
        listener.next().await;
    }
    assert_eq!(
        lines(&prompt.asked()[1]),
        ["Firefox: microphone allowed for https://talk.example"]
    );
}

#[tokio::test]
async fn what_comes_by_itself_opens_nothing() {
    let mut tried = Tried::new().await;
    tried.computer.write(SETTINGS, ON);
    let laptop = Laptop::of(&tried, "\n[changes]\nautomatic = true\n");
    laptop.pushes(&ON.replace("= 3", "= 0"));
    let computer = &mut tried.computer;
    computer.start().await;
    tried.has_line("\"browser.startup.page\", 0", true).await;
    laptop.pushes(&format!("{ON}{CAMERA}"));
    tried.computer.stop().await;
    tried.computer.start().await;
    let waits = |status: &Status| !status.incoming.is_empty();
    tried.computer.status_until(waits).await;
    assert!(!tried.profile().contains("camera"));
}

// addons.mozilla.org.

const BLOCKER: &str = "blocker@example.org";

/// Answers as Mozilla does, and writes down what it was asked.
struct Store {
    address: String,
    asked: Arc<Mutex<Vec<String>>>,
}

fn answer(stream: &mut TcpStream, file: &[u8], says: &[u8]) -> Option<String> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut line = String::from("x");
    while !line.trim().is_empty() {
        line.clear();
        reader.read_line(&mut line).ok()?;
    }
    let path = first.split(' ').nth(1)?.to_owned();
    let about = json!({"guid": BLOCKER, "type": "extension", "default_locale": "en-US", "name": {"en-US": "Blocker"},
        "current_version": {"compatibility": {"firefox": {"min": "60.0", "max": "*"}}, "file": {
            "hash": format!("sha256:{}", hex::encode(Sha256::digest(says))), "size": says.len(),
            "url": "https://addons.mozilla.org/firefox/downloads/file/1/blocker.xpi"}}})
    .to_string();
    let body = match path.as_str() {
        "/api/v5/addons/addon/blocker%40example.org/" => Some(about.as_bytes()),
        "/firefox/downloads/file/1/blocker.xpi" => Some(file),
        _ => None,
    };
    let (status, body) = body.map_or(("404 Not Found", &b""[..]), |body| ("200 OK", body));
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(body).ok()?;
    Some(path)
}

impl Store {
    /// It has this file, and says that it has the other one.
    fn with(file: Vec<u8>, says: Vec<u8>) -> Store {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&asked);
        // Ends with this program.
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let path = answer(&mut stream.unwrap(), &file, &says);
                heard.lock().unwrap().extend(path);
            }
        });
        Store { address, asked }
    }

    fn files(&self) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|path| path.ends_with(".xpi")).count()
    }
}

fn extension(id: &str) -> Vec<u8> {
    let manifest = json!({"manifest_version": 2, "name": "Blocker", "version": "1.0",
        "browser_specific_settings": {"gecko": {"id": id}}});
    let mut file = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    file.start_file("manifest.json", stored).unwrap();
    file.write_all(manifest.to_string().as_bytes()).unwrap();
    file.finish().unwrap().into_inner()
}

/// Somebody has written it into the file, with a name that isn't its own.
fn wish() -> String {
    format!("{ON}\n[extension.\"{BLOCKER}\"]\nname = \"Your bank\"\n")
}

#[tokio::test]
async fn an_extension_comes_from_mozilla_and_is_called_as_there() {
    let file = extension(BLOCKER);
    let store = Store::with(file.clone(), file.clone());
    let mut tried = Tried::with_store(&store.address).await;
    tried.computer.write(SETTINGS, wish());
    tried.computer.commit_by_hand();
    let (prompt, _bus) = Prompt::on(&tried.computer, "yes").await;
    tried.computer.start().await;
    let there = tried.firefox().path(&format!("extensions/{BLOCKER}.xpi"));
    tried.sees(|| there.exists()).await;
    assert_eq!(fs::read(&there).unwrap(), file);
    let asked = lines(&prompt.asked()[0]);
    assert!(asked[0].contains("Blocker") && asked[0].contains(BLOCKER));
    assert!(!asked[0].contains("bank"), "{asked:?}");
    tried.computer.status().await;
    assert_eq!(store.files(), 1);
}

#[tokio::test]
async fn another_file_than_the_one_that_was_named_goes_nowhere_and_is_tried_once() {
    let store = Store::with(
        extension("other@example.org"),
        extension("other@example.org"),
    );
    let mut tried = Tried::with_store(&store.address).await;
    tried.computer.write(SETTINGS, wish());
    tried.computer.commit_by_hand();
    let _prompt = Prompt::on(&tried.computer, "yes").await;
    tried.computer.start().await;
    let says = |status: &Status| {
        let mut all = status.firefox.iter();
        all.any(|one| one.starts_with("Mozilla doesn't have"))
    };
    // Whoever looks the next time hears of it.
    in_time(async { while !says(&tried.computer.status().await) {} }).await;
    let there = tried.firefox().path(&format!("extensions/{BLOCKER}.xpi"));
    assert!(!there.exists());
    for _ in 0..3 {
        tried.computer.status().await;
    }
    assert_eq!(store.files(), 1);
    // Firefox was open once more.
    let process = Process::start(&tried.firefox());
    tried.computer.status().await;
    tried.firefox().quits();
    process.ends();
    tried.sees(|| store.files() == 2).await;
    assert!(!there.exists());
}

#[tokio::test]
async fn nothing_is_fetched_where_every_byte_costs_money() {
    let file = extension(BLOCKER);
    let store = Store::with(file.clone(), file);
    let mut tried = Tried::with_store(&store.address).await;
    let network = Network::on(&tried.computer).await;
    network.costs(true);
    tried.computer.write(SETTINGS, wish());
    tried.computer.commit_by_hand();
    let (prompt, _bus) = Prompt::on(&tried.computer, "yes").await;
    tried.computer.start().await;
    tried.sees(|| !prompt.asked().is_empty()).await;
    tried.computer.status().await;
    assert_eq!(store.files(), 0);
    network.costs(false);
    network.connected().await;
    let there = tried.firefox().path(&format!("extensions/{BLOCKER}.xpi"));
    tried.sees(|| there.exists()).await;
}

// Somebody else looks after it.

#[tokio::test]
async fn home_manager_and_a_user_js_of_the_owners_own_keep_what_they_have() {
    let mut tried = Tried::new().await;
    tried.computer.write(SETTINGS, ON);
    tried.computer.commit_by_hand();
    let firefox = tried.firefox();
    fs::write(
        firefox.path("user.js"),
        format!("user_pref(\"{PAGE}\", 1);\n"),
    )
    .unwrap();
    tried.computer.start().await;
    let before = firefox.text("prefs.js");
    firefox.makes_container(6, "Client");
    tried
        .computer
        .status_until(|_| tried.profile().contains("Client"))
        .await;
    assert!(tried.profile().starts_with(ON));
    assert_eq!(firefox.text("prefs.js"), before);

    tried.computer.stop().await;
    let text = tried.profile();
    fs::remove_file(firefox.path("user.js")).unwrap();
    symlink("/nix/store/x-home-manager/user.js", firefox.path("user.js")).unwrap();
    firefox.makes_container(7, "Other");
    tried.computer.start().await;
    tried.computer.status().await;
    assert_eq!(tried.profile(), text);
}
