//! A drive that doesn't have everything: downloads into its free space (docs/TESTING.md, test 9).

mod common;
#[path = "common/image.rs"]
mod image;

use common::{Computer, stop_when};
use doma_installer::*;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// How a server treats a file.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Good,
    /// Closes the connection after this many bytes of each answer.
    BreaksOff(usize),
    /// Sends the whole file, whatever was asked.
    IgnoresRange,
    /// Sends another part than it was asked for.
    WrongRange,
    /// The right size, and one wrong byte.
    Lies,
    /// More than was promised.
    Endless,
    Missing,
}

struct Server {
    address: String,
    /// What was asked for, with the range.
    asked: Arc<Mutex<Vec<String>>>,
    mood: Arc<Mutex<Mood>>,
}

impl Server {
    fn start(files: HashMap<String, Vec<u8>>, mood: Mood) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (asked, mood) = (
            Arc::<Mutex<Vec<String>>>::default(),
            Arc::new(Mutex::new(mood)),
        );
        let (notes, moods) = (asked.clone(), mood.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mood = *moods.lock().unwrap();
                let _ = answer(stream, &files, mood, &notes);
            }
        });
        Server {
            address,
            asked,
            mood,
        }
    }
}

fn answer(
    mut stream: TcpStream,
    files: &HashMap<String, Vec<u8>>,
    mood: Mood,
    asked: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    let first = lines.next().unwrap_or(Ok(String::new()))?;
    let path = first
        .split(' ')
        .nth(1)
        .unwrap_or_default()
        .trim_start_matches('/')
        .to_owned();
    let mut start = 0;
    for line in lines {
        let line = line?.to_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(range) = line.strip_prefix("range: bytes=") {
            start = range.trim_end_matches('-').parse().unwrap();
        }
    }
    asked.lock().unwrap().push(format!("{path}@{start}"));
    let Some(content) = files.get(&path).filter(|_| mood != Mood::Missing) else {
        return write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    };
    let mut content = content.clone();
    match mood {
        Mood::Lies => content[0] ^= 1,
        Mood::Endless => content.extend(vec![0; 1 << 20]),
        _ => {}
    }
    let size = content.len();
    let ranged = start > 0 && mood != Mood::IgnoresRange;
    let body = if ranged {
        &content[start..]
    } else {
        &content[..]
    };
    let said = if mood == Mood::WrongRange {
        start + 1
    } else {
        start
    };
    let status = if ranged {
        format!(
            "206 Partial Content\r\nContent-Range: bytes {said}-{}/{size}",
            size - 1
        )
    } else {
        "200 OK".into()
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    let end = match mood {
        Mood::BreaksOff(after) => after.min(body.len()),
        _ => body.len(),
    };
    stream.write_all(&body[..end])
}

const LARGE: &str = "nar/large.nar.xz";

struct Try {
    computer: Computer,
    installer: Installer,
    wanted: Wanted,
}

fn files() -> HashMap<String, Vec<u8>> {
    HashMap::from([
        ("a.narinfo".into(), b"StorePath: /nix/store/x\n".to_vec()),
        (
            LARGE.into(),
            (0..900_000u32).map(|n| (n % 253) as u8).collect(),
        ),
    ])
}

impl Try {
    fn new(caches: &[&Server]) -> Try {
        Try::with_drive(caches, 64_000_000_000)
    }

    fn with_drive(caches: &[&Server], bytes: u64) -> Try {
        let computer = Computer::new();
        computer.disk("sda", "Samsung SSD 860", 1_000_204_886_016);
        computer.started_from("sdb", 2 << 30, bytes);
        // What a lightweight image has instead of its apps.
        let set = computer.path("set");
        fs::create_dir_all(set.join("doma")).unwrap();
        fs::write(set.join("doma/apps.json"), r#"{"apps":["hello"]}"#).unwrap();
        let people = computer.places.live.join("etc/profiles/per-user");
        fs::create_dir_all(&people).unwrap();
        std::os::unix::fs::symlink(&set, people.join("amber")).unwrap();
        let from = tempfile::tempdir().unwrap();
        image::shared(from.path());
        image::make(&computer, from.path(), |manifest| {
            manifest.missing = files()
                .iter()
                .map(|(path, content)| image::missing(path, content))
                .collect();
            manifest.missing.sort_by(|a, b| a.path.cmp(&b.path));
            manifest.caches = caches.iter().map(|server| server.address.clone()).collect();
        });
        let installer = Installer::new(computer.places.clone()).unwrap();
        installer.check_hardware(&Job::quiet()).unwrap();
        let which = Which::New {
            name: "laptop".into(),
            without: vec![],
        };
        Try {
            computer,
            installer,
            wanted: Wanted {
                keyboard: None,
                time_zone: "UTC".into(),
                desktop: Desktop::Drive,
                which,
            },
        }
    }

    fn verify(&self, job: &Job) -> Result<()> {
        let result = self.installer.verify(&self.wanted, job);
        // Whatever happens, the disk of this computer is as it was.
        assert!(
            self.computer
                .fingerprint("sda")
                .0
                .iter()
                .all(|byte| *byte == common::PATTERN)
        );
        result
    }

    fn complete(&self) {
        for (path, content) in files() {
            assert!(
                fs::read(self.computer.path("room/cache").join(&path)).unwrap() == content,
                "{path}"
            );
        }
        assert!(
            !self
                .computer
                .path("room/cache")
                .join(format!("{LARGE}.part"))
                .exists()
        );
    }
}

#[test]
fn what_is_missing_goes_to_the_free_space_of_the_drive() {
    let server = Server::start(files(), Mood::Good);
    let it = Try::new(&[&server]);
    assert_eq!(
        it.installer.read_drive(&Job::quiet()).unwrap().missing,
        900_024
    );
    it.verify(&Job::quiet()).unwrap();
    it.complete();
    assert_eq!(
        it.computer.read("room/cache/nix-cache-info"),
        "StoreDir: /nix/store\n"
    );
    let calls = it.computer.calls().join("\n");
    // Behind the image, with room to spare, and never the first or the last megabyte.
    assert!(
        calls.contains("losetup --find --show --offset 2148532224 --sizelimit 61850255360 "),
        "{calls}"
    );
    assert!(
        calls.contains("mkfs.ext4 -q -F -m 0 -L doma-room /dev/loop7"),
        "{calls}"
    );
    assert!(
        calls.contains("--option substituters auto?trusted=1 file://"),
        "{calls}"
    );

    // The live desktop shows the same apps. They stay where they are.
    assert!(
        calls.contains("room/store/nix/store") && calls.contains("unshare --mount sh -c"),
        "{calls}"
    );
    for (link, part) in [
        ("nix/var/nix/profiles/default", "sw"),
        ("etc/profiles/per-user/amber", "doma/apps"),
    ] {
        let leads_to = fs::read_link(it.computer.places.live.join(link)).unwrap();
        let system = Path::new("00000000000000000000000000000000-nixos-system-doma");
        assert!(leads_to.ends_with(system.join(part)), "{leads_to:?}");
    }

    // Nothing is asked for twice, also after a restart of the installer.
    let asked = server.asked.lock().unwrap().len();
    let again = Installer::new(it.computer.places.clone()).unwrap();
    again.verify(&it.wanted, &Job::quiet()).unwrap();
    assert_eq!(server.asked.lock().unwrap().len(), asked);
}

/// With the owner's repository, nobody needs what the desktop on the drive misses.
#[test]
fn the_owners_repository_needs_nothing_of_the_other_desktop() {
    let from = tempfile::tempdir().unwrap();
    let (profile, host) = (from.path().join("profile"), from.path().join("host.git"));
    image::shared(&profile);
    let git = std::process::Command::new("git")
        .args(["init", "--quiet", "--bare", "--initial-branch=main"])
        .arg(&host)
        .status();
    assert!(git.unwrap().success());
    let repository = doma_history::Repository::open(&profile, Default::default()).unwrap();
    repository.commit("Start", &[]).unwrap();
    let address = host.to_str().unwrap();
    repository
        .push(address, &doma_history::Cancel::new())
        .unwrap();

    let server = Server::start(files(), Mood::Good);
    let mut it = Try::new(&[&server]);
    let versions = it.installer.versions(address, &Job::quiet()).unwrap();
    let drives = std::mem::replace(
        &mut it.wanted.desktop,
        Desktop::Repository {
            address: address.into(),
            version: versions[0].id.clone(),
        },
    );
    it.verify(&Job::quiet()).unwrap();
    assert_eq!(*server.asked.lock().unwrap(), Vec::<String>::new());
    let calls = it.computer.calls().join("\n");
    assert!(
        calls.contains("--option extra-substituters auto?trusted=1 "),
        "{calls}"
    );

    // After a look at the other one, its parts are on the drive already.
    let own = std::mem::replace(&mut it.wanted.desktop, drives);
    it.verify(&Job::quiet()).unwrap();
    it.complete();
    it.wanted.desktop = own;
    it.verify(&Job::quiet()).unwrap();
    let calls = it.computer.calls();
    let last = calls
        .iter()
        .rfind(|call| call.starts_with("nix build"))
        .unwrap();
    let cache = it.computer.path("work/room/cache");
    let both = format!(
        "extra-substituters auto?trusted=1 file://{}?trusted=1",
        cache.display()
    );
    assert!(last.contains(&both), "{last}");
}

#[test]
fn an_interrupted_download_goes_on_where_it_stopped() {
    let server = Server::start(files(), Mood::BreaksOff(400_000));
    let it = Try::new(&[&server]);
    // It breaks off by itself, and goes on by itself.
    it.verify(&Job::quiet()).unwrap();
    it.complete();
    let asked = server.asked.lock().unwrap().clone();
    assert_eq!(
        asked,
        [
            "a.narinfo@0",
            "nar/large.nar.xz@0",
            "nar/large.nar.xz@400000",
            "nar/large.nar.xz@800000"
        ]
    );
}

#[test]
fn stopping_and_starting_again() {
    let server = Server::start(files(), Mood::Good);
    let it = Try::new(&[&server]);
    let job = stop_when(
        |report| matches!(report, Report::Progress(p) if p.text.starts_with("Downloading") && p.percent > Some(20)),
    );
    assert!(it.verify(&job).unwrap_err().is_cancelled());
    let part = fs::metadata(it.computer.path("room/cache").join(format!("{LARGE}.part")))
        .unwrap()
        .len();
    assert!(part > 0 && part < 900_000);
    it.verify(&Job::quiet()).unwrap();
    it.complete();
    assert_eq!(
        server.asked.lock().unwrap().last().unwrap(),
        &format!("{LARGE}@{part}")
    );
}

#[test]
fn only_what_the_drive_was_made_for_is_taken() {
    for mood in [Mood::Lies, Mood::Endless] {
        let (bad, good) = (
            Server::start(files(), mood),
            Server::start(files(), Mood::Good),
        );
        let it = Try::new(&[&bad]);
        let error = it.verify(&Job::quiet()).unwrap_err();
        assert_eq!(error.kind, Kind::Network);
        assert!(error.message.contains("something else"), "{error}");
        // The next one on the list has it.
        let it = Try::new(&[&bad, &good]);
        it.verify(&Job::quiet()).unwrap();
        it.complete();
    }
}

#[test]
fn servers_that_dont_understand_ranges() {
    for mood in [Mood::IgnoresRange, Mood::WrongRange] {
        let server = Server::start(files(), Mood::BreaksOff(300_000));
        let it = Try::new(&[&server]);
        let job = stop_when(
            |report| matches!(report, Report::Progress(p) if p.text.starts_with("Downloading") && p.percent > Some(20)),
        );
        assert!(it.verify(&job).unwrap_err().is_cancelled());
        *server.mood.lock().unwrap() = mood;
        it.verify(&Job::quiet()).unwrap();
        it.complete();
    }
}

#[test]
fn a_file_that_the_drive_has_lost_is_downloaded_again() {
    let server = Server::start(files(), Mood::Good);
    let it = Try::new(&[&server]);
    it.verify(&Job::quiet()).unwrap();
    fs::write(it.computer.path("room/cache").join(LARGE), vec![0; 900_000]).unwrap();
    it.verify(&Job::quiet()).unwrap();
    it.complete();
}

#[test]
fn no_network_says_so_and_changes_nothing() {
    let server = Server::start(files(), Mood::Missing);
    let it = Try::new(&[&server]);
    let error = it.verify(&Job::quiet()).unwrap_err();
    assert_eq!(error.kind, Kind::Network);
    assert!(error.message.contains("answered with error 404"), "{error}");
    assert!(error.fix.contains("goes on where it stopped"));
}

#[test]
fn a_drive_without_room_is_refused_before_anything_is_written_to_it() {
    let server = Server::start(files(), Mood::Good);
    let it = Try::with_drive(&[&server], 8_000_000_000);
    let error = it.verify(&Job::quiet()).unwrap_err();
    assert_eq!(
        (error.kind, error.fix.as_str()),
        (Kind::Refused, "Write the image to a larger drive.")
    );
    assert!(
        !it.computer
            .calls()
            .iter()
            .any(|call| call.starts_with("losetup"))
    );
    // Write-protected, or not an image that Doma has made.
    let it = Try::new(&[&server]);
    it.computer.write("sys/block/sdb/ro", "1\n");
    assert!(
        it.verify(&Job::quiet())
            .unwrap_err()
            .message
            .contains("write-protected")
    );
    let it = Try::new(&[&server]);
    fs::OpenOptions::new()
        .write(true)
        .open(it.computer.device("sdb"))
        .unwrap()
        .write_all(&vec![0; 40_000])
        .unwrap();
    assert!(it.verify(&Job::quiet()).is_err());
    assert!(
        !it.computer
            .calls()
            .iter()
            .any(|call| call.starts_with("losetup"))
    );
}
