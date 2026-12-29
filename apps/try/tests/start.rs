//! What runs as root, with a power that only writes down what it was asked for, and with callers that lie.

use doma_try::computer::Places;
use doma_try::fake::{INITRD, Written};
use doma_try::image::Image;
use doma_try::power::Consent;
use doma_try::remote::follow;
use doma_try::start::*;
use doma_try::stop::Stop;
use doma_try::work::{Ended, Stage};
use std::fs;
use std::io::{Write, pipe};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;

const SIGNED_OUT: When = When::SignedOut { leader: 1234 };

struct Set {
    folder: TempDir,
    places: Places,
    image: Image,
    file: PathBuf,
}

/// A laptop that has nothing in the way, and an image of 100,001 bytes.
fn set() -> Set {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("root");
    let write = |path: &str, content: &str| {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    };
    write(
        "proc/meminfo",
        "MemTotal: 16000000 kB\nMemAvailable: 9000000 kB\n",
    );
    write("sys/firmware/efi/there", "");
    write("sys/kernel/kexec_loaded", "0");
    write("usr/bin/pkexec", "");
    write("usr/bin/kexec", "");
    write("run/there", "");
    let content = vec![7; 100_001];
    let (size, sha256) = doma_download::hash(&content[..], |_| true)
        .unwrap()
        .unwrap();
    let file = folder.path().join("doma.iso");
    fs::write(&file, content).unwrap();
    let work = folder.path().join("work");
    fs::create_dir(&work).unwrap();
    Set {
        places: Places {
            root,
            downloads: folder.path().join("downloads"),
            work,
        },
        image: Image {
            version: "0.2.3".into(),
            address: String::new(),
            size,
            sha256,
        },
        file,
        folder,
    }
}

impl Set {
    /// What it answers to these lines. The pipe closes after them.
    fn say(&self, lines: &[ToStart], power: &Arc<Written>) -> (bool, Vec<FromStart>) {
        power.session.now();
        self.say_in_session(lines, power)
    }

    /// The same, while nobody has signed out yet.
    fn say_in_session(&self, lines: &[ToStart], power: &Arc<Written>) -> (bool, Vec<FromStart>) {
        let (from, mut to) = pipe().unwrap();
        for line in lines {
            writeln!(to, "{}", serde_json::to_string(line).unwrap()).unwrap();
        }
        drop(to);
        self.serve(from, power)
    }

    fn serve(&self, from: std::io::PipeReader, power: &Arc<Written>) -> (bool, Vec<FromStart>) {
        let mut said = Vec::new();
        let done = self.start(power).serve(from, &mut said);
        let said = String::from_utf8(said).unwrap();
        let said = said.lines().map(|line| serde_json::from_str(line).unwrap());
        // Nothing stays in the way of the next attempt.
        assert_eq!(fs::read_dir(&self.places.work).unwrap().count(), 0);
        (done, said.collect())
    }

    fn start(&self, power: &Arc<Written>) -> Start {
        Start {
            power: power.clone(),
            places: self.places.clone(),
            image: self.image.clone(),
            stop: power.while_loading.clone().unwrap_or_default(),
            // Even an already ended session is reported by a new thread after the pipe closes.
            patience: Duration::from_secs(10),
        }
    }

    fn order(&self) -> ToStart {
        ToStart::Start {
            has_saved: true,
            clicked_start: true,
            image: self.file.clone(),
        }
    }

    fn note(&self) -> Option<String> {
        fs::read_to_string(self.places.root.join(NOTE)).ok()
    }
}

/// Neither loaded nor handed over.
fn did_nothing(power: &Written) -> bool {
    let done = power.done();
    !done
        .iter()
        .any(|one| one.starts_with("load") || one == "hand-over")
}

#[test]
fn doma_starts_once_the_person_is_signed_out() {
    let set = set();
    let power = Arc::new(Written::default());
    let (done, said) = set.say(&[set.order(), ToStart::Go(SIGNED_OUT)], &power);
    assert!(done, "{said:?}");
    assert_eq!(
        power.done(),
        [
            "mount 4096 100001",
            "unmount",
            "signed-out 1234",
            "load init=/doma quiet",
            "hand-over"
        ]
    );
    let end = [FromStart::Ready, FromStart::Loading, FromStart::Starting];
    assert!(said.ends_with(&end), "{said:?}");
    assert_eq!(set.note(), None);
}

/// As the kernel reads it: zeros don't count between two archives, and each begins at four bytes.
#[test]
fn the_kernel_finds_the_image_and_then_its_own_archive() {
    let set = set();
    let power = Arc::new(Written::default());
    let (done, said) = set.say(&[set.order(), ToStart::Go(SIGNED_OUT)], &power);
    assert!(done, "{said:?}");
    let all = power.archive.lock().unwrap().clone();
    let mut at = 0;
    let mut found = Vec::new();
    while at < all.len() {
        if all[at] == 0 {
            at += 4;
            continue;
        }
        if all[at..].starts_with(INITRD) {
            assert_eq!(at % 4096, 0);
            assert_eq!(&all[at..], INITRD);
            break;
        }
        assert_eq!(&all[at..at + 6], b"070701");
        let number = |which: usize| {
            let from = at + 6 + which * 8;
            let digits = std::str::from_utf8(&all[from..from + 8]).unwrap();
            usize::from_str_radix(digits, 16).unwrap()
        };
        let (size, named) = (number(6), number(11));
        let name = String::from_utf8(all[at + 110..at + 110 + named - 1].to_vec()).unwrap();
        let from = (at + 110 + named).next_multiple_of(4);
        if name == "doma.iso" {
            assert_eq!(from as u64, IMAGE_AT);
            assert_eq!(all[from..from + size], fs::read(&set.file).unwrap());
        }
        found.push(name);
        at = (from + size).next_multiple_of(4);
    }
    assert_eq!(found, ["doma.iso", "TRAILER!!!"]);
    assert!(all.ends_with(INITRD));
}

#[test]
fn nothing_starts_without_the_tick_and_the_click() {
    let set = set();
    for (has_saved, clicked_start) in [(false, false), (true, false), (false, true)] {
        assert_eq!(Consent::given(has_saved, clicked_start), None);
        let power = Arc::new(Written::default());
        let order = ToStart::Start {
            has_saved,
            clicked_start,
            image: set.file.clone(),
        };
        let (done, said) = set.say(&[order, ToStart::Go(SIGNED_OUT)], &power);
        assert!(!done && power.done().is_empty());
        assert!(matches!(said[..], [FromStart::Failed(_)]), "{said:?}");
    }
    // Somebody who only says go.
    let power = Arc::new(Written::default());
    assert!(!set.say(&[ToStart::Go(SIGNED_OUT)], &power).0);
    assert!(power.done().is_empty());
}

#[test]
fn a_caller_that_lies_about_the_image_gets_nothing() {
    let set = set();
    let other = set.folder.path().join("other.iso");
    let mut content = fs::read(&set.file).unwrap();
    content[50_000] ^= 1;
    fs::write(&other, &content).unwrap();
    let short = set.folder.path().join("short.iso");
    fs::write(&short, &content[..9]).unwrap();
    let pipe = set.folder.path().join("pipe");
    let mode = rustix::fs::Mode::from_raw_mode(0o600);
    rustix::fs::mknodat(rustix::fs::CWD, &pipe, rustix::fs::FileType::Fifo, mode, 0).unwrap();
    let folder = set.folder.path().to_owned();
    for image in [
        other,
        short,
        pipe,
        folder,
        "/dev/zero".into(),
        "/nowhere".into(),
    ] {
        let power = Arc::new(Written::default());
        let order = ToStart::Start {
            has_saved: true,
            clicked_start: true,
            image: image.clone(),
        };
        let (done, said) = set.say(&[order, ToStart::Go(SIGNED_OUT)], &power);
        assert!(!done && power.done().is_empty(), "{image:?}");
        assert!(
            matches!(said.last(), Some(FromStart::Failed(_))),
            "{image:?}"
        );
        assert!(set.note().is_some_and(|note| note.contains("image")));
    }
}

#[test]
fn it_looks_at_the_computer_itself() {
    let set = set();
    fs::write(set.places.root.join("proc/meminfo"), "MemTotal: 2000 kB\n").unwrap();
    let power = Arc::new(Written::default());
    let (done, said) = set.say(&[set.order(), ToStart::Go(SIGNED_OUT)], &power);
    assert!(!done && power.done().is_empty());
    let [FromStart::Failed(why)] = &said[..] else {
        panic!("{said:?}");
    };
    assert!(why.starts_with("Memory: "), "{why}");
}

#[test]
fn a_window_that_goes_away_or_stops_loads_nothing() {
    let set = set();
    for lines in [
        vec![set.order()],
        vec![set.order(), ToStart::Stop],
        vec![set.order(), ToStart::Go(SIGNED_OUT), ToStart::Stop],
        vec![],
    ] {
        let power = Arc::new(Written::default());
        let (done, said) = set.say_in_session(&lines, &power);
        assert!(!done && did_nothing(&power), "{lines:?}");
        assert_eq!(said.last(), Some(&FromStart::Stopped));
    }
    // Something else than a line of ours.
    let (from, mut to) = pipe().unwrap();
    writeln!(to, "{}", serde_json::to_string(&set.order()).unwrap()).unwrap();
    writeln!(to, "go on, please").unwrap();
    drop(to);
    let power = Arc::new(Written::default());
    assert!(!set.serve(from, &power).0 && did_nothing(&power));
}

#[test]
fn whatever_stops_after_loading_takes_doma_out_of_memory_again() {
    let set = set();
    let go = [set.order(), ToStart::Go(SIGNED_OUT)];
    for power in [
        Written {
            fails: Some("load"),
            ..Written::default()
        },
        Written {
            fails: Some("hand-over"),
            ..Written::default()
        },
        // Somebody ends it with a signal at that moment.
        Written {
            while_loading: Some(Stop::default()),
            ..Written::default()
        },
    ] {
        let power = Arc::new(power);
        let (done, said) = set.say(&go, &power);
        assert!(!done, "{said:?}");
        assert_eq!(power.done().last().unwrap(), "unload");
    }
    // If even that fails, somebody has to know it.
    let power = Arc::new(Written {
        fails: Some("unload"),
        while_loading: Some(Stop::default()),
        ..Written::default()
    });
    let (_, said) = set.say(&go, &power);
    assert!(
        matches!(said.last(), Some(FromStart::Failed(why)) if why.contains("still in memory")),
        "{said:?}"
    );
    // The window is gone by then, so the next one says why.
    let power = Arc::new(Written {
        fails: Some("load"),
        ..Written::default()
    });
    let (_, said) = set.say(&go, &power);
    assert!(
        set.note()
            .is_some_and(|note| note.contains("couldn't load Doma")),
        "{said:?}"
    );
}

/// Both sides, over real pipes.
fn both(
    set: &Set,
    power: Written,
    stop_at: Option<Stage>,
) -> (Option<Ended>, Vec<Stage>, Vec<String>) {
    let power = Arc::new(power);
    let (from_window, to_root) = pipe().unwrap();
    let (from_root, to_window) = pipe().unwrap();
    let start = set.start(&power);
    let root = std::thread::spawn(move || start.serve(from_window, to_window));
    let yes = Consent::given(true, true).unwrap();
    let (stop, mut stages) = (Stop::default(), Vec::new());
    let own = stop.clone();
    let mut say = |stage| {
        stages.push(stage);
        if Some(stage) == stop_at {
            own.now();
        }
    };
    let window: &Written = &power;
    let ended = follow(window, yes, &set.file, from_root, to_root, &stop, &mut say);
    // Whoever is signed out loses the window, and the pipe with it.
    drop(stop);
    root.join().unwrap();
    (ended, stages, power.done())
}

#[test]
fn a_desktop_that_cannot_sign_out_goes_on_at_once() {
    let set = set();
    let (ended, stages, done) = both(&set, Written::default(), None);
    assert_eq!(ended, Some(Ended::Started));
    assert!(
        stages.ends_with(&[Stage::Loading, Stage::Starting]),
        "{stages:?}"
    );
    assert_eq!(done.last().unwrap(), "hand-over");
}

#[test]
fn cancel_while_signing_out_loads_nothing() {
    let set = set();
    let power = || Written {
        can_sign_out: true,
        ..Written::default()
    };
    let (ended, _, done) = both(&set, power(), Some(Stage::SigningOut));
    assert_eq!(ended, Some(Ended::Stopped));
    assert_eq!(done, ["mount 4096 100001", "unmount"]);
    let broken = Written {
        fails: Some("sign-out"),
        ..power()
    };
    let (ended, _, done) = both(&set, broken, None);
    assert!(matches!(ended, Some(Ended::Failed(why)) if why.contains("sign you out")));
    assert_eq!(done.last().unwrap(), "sign-out");
}

/// KDE asks one window after the other to close, and this one may be the first.
#[test]
fn a_window_that_closes_first_ends_no_program_that_still_asks() {
    let set = set();
    let go = [set.order(), ToStart::Go(SIGNED_OUT)];
    let lines = go.map(|line| serde_json::to_string(&line).unwrap() + "\n");
    let begin = |power: &Arc<Written>, patience| {
        let (from, mut to) = pipe().unwrap();
        to.write_all(lines.concat().as_bytes()).unwrap();
        let start = Start {
            patience,
            ..set.start(power)
        };
        std::thread::spawn(move || start.serve(from, std::io::sink()))
    };
    // The session goes on, because its person thought better of it. Then nothing starts, now or later.
    let power = Arc::new(Written::default());
    assert!(!begin(&power, Duration::from_millis(1)).join().unwrap());
    assert!(did_nothing(&power));
    // It ends when everything is saved.
    let power = Arc::new(Written::default());
    let root = begin(&power, Duration::from_secs(600));
    assert!(did_nothing(&power));
    power.session.now();
    assert!(root.join().unwrap());
    assert_eq!(power.done().last().unwrap(), "hand-over");
}
