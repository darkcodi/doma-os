//! The real program on made-up home folders.

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use tempfile::TempDir;

const NEW: &str = ".config/mozilla/firefox";
const OLD: &str = ".mozilla/firefox";
const CHROME: &str = "/etc/firefox/doma/userChrome.css";
const CONTENT: &str = "/etc/firefox/doma/userContent.css";

struct Home(TempDir);

impl Home {
    fn new() -> Home {
        Home(tempfile::tempdir().unwrap())
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }

    fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// The folders of these profiles, and the list of them as Firefox writes it.
    fn profiles(&self, place: &str, names: &[&str]) {
        let mut list = String::from("[General]\nStartWithLastProfile=1\nVersion=2\n");
        for (number, name) in names.iter().enumerate() {
            fs::create_dir_all(self.at(place).join(name)).unwrap();
            let is_relative = u8::from(!name.starts_with('/'));
            list += &format!(
                "\n[Profile{number}]\nName=p{number}\nIsRelative={is_relative}\nPath={name}\n"
            );
        }
        self.write(&format!("{place}/profiles.ini"), list);
    }

    fn program(&self, quiet: &str) -> Child {
        self.patient(quiet, "60000")
    }

    fn patient(&self, quiet: &str, first: &str) -> Child {
        let mut command = Command::new(env!("CARGO_BIN_EXE_doma-firefox-look"));
        command.args([
            "--sheets",
            "/etc/firefox/doma",
            "--quiet",
            quiet,
            "--first",
            first,
        ]);
        command.env("HOME", self.0.path());
        command.env_remove("XDG_CONFIG_HOME").env_remove("RUST_LOG");
        command.stderr(Stdio::piped()).spawn().unwrap()
    }

    /// Runs the program until it ends. Returns its log.
    fn run(&self) -> String {
        let output = self.patient("1", "1").wait_with_output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stderr).unwrap()
    }

    /// Where the two links of a profile lead.
    fn sheets(&self, profile: &str) -> [Option<PathBuf>; 2] {
        doma_firefox_look::SHEETS.map(|sheet| {
            let link = self.at(profile).join("chrome").join(sheet);
            fs::read_link(link).ok()
        })
    }

    #[track_caller]
    fn is_dressed(&self, profile: &str) {
        let both = [CHROME, CONTENT].map(|sheet| Some(sheet.into()));
        assert_eq!(self.sheets(profile), both, "{profile}");
    }

    /// Everything in here, with the time of its last change.
    fn everything(&self) -> Vec<(PathBuf, i64, i64)> {
        let mut found = Vec::new();
        let mut folders = vec![self.0.path().to_owned()];
        while let Some(folder) = folders.pop() {
            let about = fs::symlink_metadata(&folder).unwrap();
            if about.is_dir() {
                let inside = fs::read_dir(&folder).unwrap();
                folders.extend(inside.map(|entry| entry.unwrap().path()));
            }
            found.push((folder, about.ctime(), about.ctime_nsec()));
        }
        found.sort();
        found
    }
}

#[test]
fn every_profile_in_both_places_gets_the_look_once() {
    let home = Home::new();
    assert_eq!(home.run(), "");
    assert_eq!(fs::read_dir(home.0.path()).unwrap().count(), 0);

    home.profiles(NEW, &["abcdefgh.default", "abcdefgh.default-release"]);
    home.run();
    home.is_dressed(&format!("{NEW}/abcdefgh.default"));
    home.is_dressed(&format!("{NEW}/abcdefgh.default-release"));

    let outside = home.at("outside").display().to_string();
    home.profiles(OLD, &["mine", &outside]);
    let log = home.run();
    assert_eq!(log.lines().count(), 4, "{log}");
    home.is_dressed(&format!("{OLD}/mine"));
    home.is_dressed("outside");

    let before = home.everything();
    assert_eq!(home.run(), "");
    assert_eq!(home.everything(), before);
}

#[test]
fn only_the_old_place_is_there() {
    let home = Home::new();
    home.profiles(OLD, &["mine"]);
    home.run();
    home.is_dressed(&format!("{OLD}/mine"));
    assert!(!home.at(".config").exists());
}

#[test]
fn a_profile_from_the_menu_of_firefox_is_in_no_list() {
    let home = Home::new();
    home.profiles(NEW, &["abcdefgh.default"]);
    for folder in ["x1Yz34ab.Work", "Crash Reports", "Profile Groups"] {
        fs::create_dir(home.at(NEW).join(folder)).unwrap();
    }
    home.run();
    home.is_dressed(&format!("{NEW}/x1Yz34ab.Work"));
    assert!(!home.at(NEW).join("Crash Reports/chrome").exists());
    assert!(!home.at(NEW).join("Profile Groups/chrome").exists());
}

#[test]
fn what_the_person_has_put_there_stays() {
    let home = Home::new();
    home.profiles(NEW, &["file", "empty", "link", "broken", "folder", "both"]);
    let at = |name: &str| format!("{NEW}/{name}/chrome");
    home.write(
        &format!("{}/userChrome.css", at("file")),
        "* { color: red }",
    );
    home.write(&format!("{}/userChrome.css", at("empty")), "");
    home.write("dots/a.css", "a");
    home.write("dots/chrome/other.css", "b");
    for name in ["link", "broken", "both"] {
        fs::create_dir(home.at(&at(name))).unwrap();
    }
    let link = |to: &str, name: &str| symlink(home.at(to), home.at(name)).unwrap();
    link("dots/a.css", &format!("{}/userContent.css", at("link")));
    link("gone", &format!("{}/userChrome.css", at("broken")));
    link("dots/chrome", &at("folder"));
    link("gone", &format!("{}/userChrome.css", at("both")));
    link("gone", &format!("{}/userContent.css", at("both")));

    let log = home.run();
    let read = |path: &str| fs::read_to_string(home.at(path)).unwrap();
    assert_eq!(
        read(&format!("{}/userChrome.css", at("file"))),
        "* { color: red }"
    );
    assert_eq!(read(&format!("{}/userChrome.css", at("empty"))), "");
    // The other one is Doma's then.
    let (chrome, content) = (Some(CHROME.into()), Some(CONTENT.into()));
    let own = |to: &str| Some(home.at(to));
    let sheets = |name: &str| home.sheets(&format!("{NEW}/{name}"));
    assert_eq!(sheets("file"), [None, content.clone()]);
    assert_eq!(sheets("empty"), [None, content.clone()]);
    assert_eq!(sheets("link"), [chrome, own("dots/a.css")]);
    assert_eq!(sheets("broken"), [own("gone"), content]);
    assert_eq!(sheets("both"), [own("gone"), own("gone")]);
    // Their folder is somewhere else, and nothing is put there.
    assert_eq!(
        fs::read_link(home.at(&at("folder"))).unwrap(),
        home.at("dots/chrome")
    );
    assert_eq!(fs::read_dir(home.at("dots/chrome")).unwrap().count(), 1);
    assert!(
        log.contains("folder/chrome is no folder, so it stays"),
        "{log}"
    );
    assert_eq!(
        log.matches("is the owner's own, so it stays").count(),
        6,
        "{log}"
    );
}

#[test]
fn one_bad_profile_doesnt_stop_the_others() {
    let home = Home::new();
    // `/proc` is root's, and `gone` is nowhere.
    home.write(
        &format!("{NEW}/profiles.ini"),
        b"\xff\xfe[[\n=\n[Profile0]\nPath=../../../elsewhere\n[Profile1]\nIsRelative=0\nPath=/proc\n[Profile2]\nPath=gone\n\
          [Profile3]\nPath=\n[Profile4]\nPath=text\n[Profile5]\nPath=fixed\n[Profile6]\nPath=good\n[Prof",
    );
    home.write(&format!("{NEW}/text"), "");
    for folder in ["elsewhere", &format!("{NEW}/fixed"), &format!("{NEW}/good")] {
        fs::create_dir_all(home.at(folder)).unwrap();
    }
    home.write(&format!("{NEW}/fixed/chrome"), "a file");
    // In the other place, the list itself is nothing that can be read.
    fs::create_dir_all(home.at(OLD).join("profiles.ini")).unwrap();
    fs::create_dir_all(home.at(OLD).join("abcdefgh.default")).unwrap();

    let log = home.run();
    home.is_dressed(&format!("{NEW}/good"));
    home.is_dressed(&format!("{OLD}/abcdefgh.default"));
    assert_eq!(fs::read_dir(home.at("elsewhere")).unwrap().count(), 0);
    assert!(!home.at(NEW).join("gone").exists());
    for problem in [
        "names \"../../../elsewhere\", which is no place for a profile",
        "/proc belongs to somebody else",
        "names \"\", which is no place for a profile",
        "text is no folder",
        "fixed/chrome is no folder, so it stays",
        ".mozilla/firefox/profiles.ini can't be read",
    ] {
        assert!(log.contains(problem), "{problem:?} isn't in the log: {log}");
    }
}

/// systemd doesn't look while the program runs, so it does that itself.
#[test]
fn a_profile_that_comes_meanwhile_gets_the_look() {
    let home = Home::new();
    home.profiles(NEW, &["first"]);
    let mut program = home.program("2000");
    let mut log = BufReader::new(program.stderr.take().unwrap());
    let mut line = String::new();
    // Both sheets of the first one. From here on, the program waits.
    for _ in 0..2 {
        log.read_line(&mut line).unwrap();
    }
    home.profiles(NEW, &["first", "second"]);
    for _ in 0..2 {
        log.read_line(&mut line).unwrap();
    }
    home.is_dressed(&format!("{NEW}/second"));
    // Also in the place that wasn't there at first.
    home.profiles(OLD, &["third"]);
    log.read_to_string(&mut line).unwrap();
    assert!(program.wait().unwrap().success());
    home.is_dressed(&format!("{OLD}/third"));
    assert_eq!(line.lines().count(), 6, "{line}");
}

/// Its log ends with it. That doesn't happen in ten times as long as it waits for anything else.
fn goes_on(program: &mut Child) {
    let log = program.stderr.take().unwrap();
    let half_a_second = Timespec {
        tv_sec: 0,
        tv_nsec: 500_000_000,
    };
    let mut its_end = [PollFd::new(&log, PollFlags::IN)];
    assert_eq!(poll(&mut its_end, Some(&half_a_second)), Ok(0));
}

#[test]
fn the_first_profile_may_take_its_time() {
    let home = Home::new();
    std::fs::create_dir_all(home.at(NEW)).unwrap();
    let mut program = home.program("50");
    goes_on(&mut program);
    home.profiles(NEW, &["first"]);
    assert!(program.wait().unwrap().success());
    home.is_dressed(&format!("{NEW}/first"));
}

/// systemd starts the program when the folder around the place comes. Whatever follows a moment later isn't seen by anybody else.
#[test]
fn the_place_itself_may_come_later() {
    let home = Home::new();
    fs::create_dir_all(home.at(".config/mozilla")).unwrap();
    let mut program = home.program("50");
    goes_on(&mut program);
    home.profiles(NEW, &["first"]);
    assert!(program.wait().unwrap().success());
    home.is_dressed(&format!("{NEW}/first"));
}

/// Firefox writes the list first, and on a busy computer the folder comes seconds later.
#[test]
fn the_folder_of_a_profile_may_come_after_the_list() {
    let home = Home::new();
    let list = "[Profile0]\nName=p0\nIsRelative=1\nPath=first\n";
    home.write(&format!("{NEW}/profiles.ini"), list);
    let mut program = home.program("50");
    goes_on(&mut program);
    fs::create_dir(home.at(NEW).join("first")).unwrap();
    assert!(program.wait().unwrap().success());
    home.is_dressed(&format!("{NEW}/first"));
}

/// Firefox looks for the messenger of Doma Keys in its home folder. In a room, that is one for each app.
#[test]
fn every_home_with_a_profile_leads_to_doma_keys() {
    const FILE: &str = "/etc/firefox/doma/keys.json";
    let home = Home::new();
    let room = |app: &str| format!(".local/share/doma/rooms/{app}/home");
    let link = |home_of: &str| {
        let place = ".mozilla/native-messaging-hosts/os.doma.keys.json";
        fs::read_link(home.at(home_of).join(place)).ok()
    };
    let homes = [
        String::new(),
        room("firefox"),
        room("firefox-esr"),
        room("firefox-devedition"),
    ];
    for own in &homes {
        let place = PathBuf::from(own).join(NEW);
        home.profiles(place.to_str().unwrap(), &["abcdefgh.default-release"]);
    }
    // No Firefox has ever been here.
    fs::create_dir_all(home.at(&room("chromium"))).unwrap();
    home.run();
    assert_eq!(link(""), None, "Doma Keys is turned off");
    let mut command = Command::new(env!("CARGO_BIN_EXE_doma-firefox-look"));
    command.args(["--sheets", "/etc/firefox/doma", "--keys", FILE]);
    command.args(["--quiet", "1", "--first", "1"]);
    command.env("HOME", home.0.path());
    command.env_remove("XDG_CONFIG_HOME").env_remove("RUST_LOG");
    assert!(command.stderr(Stdio::null()).status().unwrap().success());
    for own in &homes {
        assert_eq!(link(own), Some(FILE.into()), "{own}");
        let profile = PathBuf::from(own)
            .join(NEW)
            .join("abcdefgh.default-release");
        home.is_dressed(profile.to_str().unwrap());
    }
    assert_eq!(fs::read_dir(home.at(&room("chromium"))).unwrap().count(), 0);
}
