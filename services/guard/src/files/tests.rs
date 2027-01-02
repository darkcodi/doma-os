//! All of it with made-up programs in a made-up store, a home folder of its own, and a kernel that only remembers.

use super::kernel::{Pretended, Seen};
use super::run::begin;
use super::store::tests::{Computer, From};
use super::*;
use crate::guard;
use crate::window::{Desktop, Window};
use doma_guard::Answer;
use doma_guard::files::{InProfile, MINUTES, Rules, Why};
use doma_guard::{By, Question};
use doma_protected::{Doubt, Hook, Process, Refusal};
use doma_who::Reader;
use doma_who::fake::{self, Made};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::MutexGuard;

/// Prints what the file beside it says, after it has written down what it was asked.
const WINDOW: &str = "#!/bin/sh\nhere=${0%/*}\n{ echo \"$1\"; cat; } >> \"$here/asked\"\necho >> \"$here/asked\"\n[ -e \"$here/answer\" ] && cat \"$here/answer\"\n";

struct Tried {
    computer: Computer,
    kernel: Pretended,
    files: Arc<Files>,
}

/// A program that runs until the test is over.
struct Runs(Child);

impl Runs {
    fn new() -> Runs {
        Runs(
            Command::new("sleep")
                .arg("600")
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    fn key(&self) -> Key {
        let pid = self.0.id() as i32;
        Reader::default().of_pid(pid).unwrap().first().key()
    }
}

impl Drop for Runs {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Tried {
    /// With the usual programs, and these folders in the home folder.
    async fn new(folders: &[&str]) -> Tried {
        let computer = Computer::new();
        computer.has(
            "openssh-10.6p2",
            From::Cache,
            &["bin/ssh", "bin/ssh-add", "bin/ssh-keygen", "bin/scp"],
            &[],
        );
        computer.has("firefox-162.0", From::Cache, &["lib/firefox/firefox"], &[]);
        computer.has("restic-0.18", From::Cache, &["bin/restic"], &[]);
        computer.has(
            "doma-explorer-0.3.0",
            From::Cache,
            &["bin/doma-explorer"],
            &[],
        );
        for folder in folders {
            fs::create_dir_all(computer.folder.path().join("sam").join(folder)).unwrap();
        }
        fs::write(computer.folder.path().join("window"), WINDOW).unwrap();
        fs::set_permissions(
            computer.folder.path().join("window"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        Tried::start(computer, Reader::default()).await
    }

    async fn start(computer: Computer, reader: Reader) -> Tried {
        let root = computer.folder.path().to_owned();
        let kernel = Pretended::default();
        let files = Arc::new(Files::new(Setup {
            guard: Arc::new(Guard::new(guard::Setup {
                reader,
                folder: root.join("log"),
                home: root.join("sam"),
                window: Window {
                    program: root.join("window"),
                    desktop: Desktop::Own,
                },
                patience: Duration::from_secs(20),
                shells: None,
            })),
            owner: "sam".into(),
            home: Home {
                kept: root.join("persistent/sam"),
                ..Home::new(&root.join("sam"), rustix::process::getuid().as_raw())
            },
            store: computer.store(),
            kept: root.join("files.json"),
            running: root.join("run.json"),
        }));
        fs::create_dir_all(root.join("log")).unwrap();
        let end = tokio::time::Instant::now() + Duration::from_secs(30);
        begin(&files, Ok(Box::new(kernel.clone())), Before::default(), end).await;
        Tried {
            computer,
            kernel,
            files,
        }
    }

    /// The next service, with what this one has left on the disk.
    async fn again(self) -> Tried {
        let Tried { computer, .. } = self;
        Tried::start(computer, Reader::default()).await
    }

    /// Waits for the look after the start, and for its search for second names.
    async fn rests(&self) {
        // It hasn't begun before somebody else gets a turn.
        tokio::task::yield_now().await;
        until("nobody looks any more", || {
            self.files.turn.try_lock().is_ok() && locked(&self.files.side).searching == 0
        })
        .await;
    }

    fn home(&self, name: &str) -> PathBuf {
        self.files.home.path.join(name)
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.kernel.seen()
    }

    /// The number of the thing that this belongs to for the kernel, with the folders around it.
    fn number(&self, name: &str) -> Option<u32> {
        let seen = self.seen();
        self.home(name).ancestors().find_map(|place| {
            let about = fs::metadata(place).ok()?;
            seen.protected.get(&(about.dev(), about.ino())).copied()
        })
    }

    /// The thing that this belongs to.
    fn thing(&self, name: &str) -> Option<String> {
        let number = self.number(name)?;
        locked(&self.files.side)
            .told
            .name_of(number)
            .map(String::from)
    }

    /// Who may open this, by the ends of their names.
    fn programs(&self, name: &str) -> Vec<String> {
        let number = self.number(name);
        let seen = self.seen();
        let of = seen
            .allowed
            .iter()
            .filter(|(_, thing)| Some(*thing) == number);
        of.map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    fn processes(&self, name: &str) -> Vec<(Key, u8)> {
        let number = self.number(name);
        let seen = self.seen();
        let of = seen
            .processes
            .iter()
            .filter(|((_, thing), _)| Some(*thing) == number);
        of.map(|((who, _), (_, reach))| (*who, *reach)).collect()
    }

    fn will_answer(&self, answer: &str) {
        fs::write(
            self.computer.folder.path().join("answer"),
            format!("{answer}\n"),
        )
        .unwrap();
    }

    /// The questions so far.
    fn questions(&self) -> Vec<Question> {
        let text =
            fs::read_to_string(self.computer.folder.path().join("asked")).unwrap_or_default();
        let lines = text.lines().filter(|line| line.starts_with('{'));
        lines
            .map(|line| {
                serde_json::from_str::<doma_guard::Shown>(line)
                    .unwrap()
                    .question
            })
            .collect()
    }
}

mod accesses;
/// What somebody could try to get around it.
mod around;

/// Waits for something that happens by itself.
async fn until(what: &str, is: impl Fn() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !is() {
        assert!(std::time::Instant::now() < end, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn step(kind: &str, thing: &str) -> Step {
    let thing = thing.to_owned();
    match kind {
        "add" => Step::Add {
            folder: thing,
            programs: BTreeSet::new(),
        },
        "open" => Step::Open { thing },
        _ => Step::Close { thing },
    }
}

fn allow(thing: &str, program: &str) -> Step {
    Step::Allow {
        thing: thing.into(),
        program: program.into(),
    }
}

#[tokio::test]
async fn the_usual_things_are_protected() {
    let tried = Tried::new(&[".ssh/work", ".config/gh", ".config/other", "Documents"]).await;
    assert_eq!(tried.thing(".ssh/work").as_deref(), Some("ssh-keys"));
    assert_eq!(tried.thing(".config/gh").as_deref(), Some("github-token"));
    assert_eq!(tried.thing(".config/other"), None);
    assert_eq!(tried.programs(".ssh"), ["ssh", "ssh-add", "ssh-keygen"]);
    let number = tried.number(".ssh").unwrap();
    assert!(tried.seen().open.contains(&(number, "*.pub".into())));
    // `~/.config` keeps its name, and nobody but root can change that.
    assert!(tried.seen().above.values().any(|(_, only_root)| *only_root));
    assert_eq!(tried.seen().guarded.len(), 1);
    let state = tried.files.state();
    assert_eq!(state.began_with, ["github-token", "ssh-keys"]);
    let there: Vec<bool> = state.rows.iter().map(|row| row.is_there).collect();
    assert_eq!(there, [true, true, false, false, false, false]);

    // Telegram is installed now.
    fs::create_dir_all(tried.home(".local/share/TelegramDesktop/tdata")).unwrap();
    until("the folder of Telegram", || {
        tried.number(".local/share/TelegramDesktop/tdata").is_some()
    })
    .await;
    assert_eq!(tried.files.state().began_with.len(), 2);

    // For `doma hit`: since when nobody else could open it.
    let since = || tried.files.state().rows[0].since;
    let first = since();
    assert!(first.is_some_and(|at| at <= jiff::Timestamp::now()));
    assert!(tried.files.apply(&[step("open", "telegram")]).await);
    assert_eq!(tried.files.state().rows[4].since, None);
    assert!(tried.files.apply(&[step("close", "telegram")]).await);
    assert_eq!(since(), first);

    // The one switch, and back.
    assert!(tried.files.apply(&[Step::TurnOff]).await);
    assert!(
        tried.seen().protected.is_empty()
            && tried.seen().allowed.is_empty()
            && tried.seen().above.is_empty()
    );
    assert_eq!(since(), None);
    assert!(tried.files.apply(&[Step::TurnOn]).await);
    assert_eq!(tried.programs(".ssh"), ["ssh", "ssh-add", "ssh-keygen"]);
    let again = since();
    assert!(again > first);
    // The next service knows it, too.
    let tried = tried.again().await;
    assert_eq!(tried.files.state().rows[0].since, again);
}

#[tokio::test]
async fn a_folder_of_the_owner() {
    let tried = Tried::new(&["Documents/Taxes", "Documents/letters", ".ssh"]).await;
    let outside = tried.home("copy");
    fs::write(&outside, "").unwrap();
    fs::hard_link(&outside, tried.home("Documents/letters/a")).unwrap();
    fs::hard_link(&outside, tried.home(".ssh/config")).unwrap();
    assert!(
        tried
            .files
            .apply(&[
                step("add", "~/Documents"),
                allow("~/Documents", "restic:bin/restic")
            ])
            .await
    );
    assert_eq!(tried.programs("Documents/letters"), ["restic"]);
    until("the other name", || {
        tried.thing("copy").as_deref() == Some("~/Documents")
    })
    .await;
    // The inner one has a list of its own.
    assert!(tried.files.apply(&[step("add", "~/Documents/Taxes")]).await);
    assert_eq!(
        tried.thing("Documents/Taxes").as_deref(),
        Some("~/Documents/Taxes")
    );
    assert!(tried.programs("Documents/Taxes").is_empty());
    // It moves with Explorer.
    fs::rename(tried.home("Documents"), tried.home("Papers")).unwrap();
    let moved = Step::Move {
        from: "~/Documents".into(),
        to: "~/Papers".into(),
    };
    assert!(tried.files.apply(&[moved]).await);
    assert_eq!(tried.thing("Papers/letters").as_deref(), Some("~/Papers"));
    assert_eq!(
        tried.thing("Papers/Taxes").as_deref(),
        Some("~/Papers/Taxes")
    );
    assert!(tried.files.apply(&[step("open", "~/Papers")]).await);
    assert_eq!(tried.thing("Papers/letters"), None);
    assert_eq!(tried.thing("copy"), None);
    assert_eq!(
        tried.thing("Papers/Taxes").as_deref(),
        Some("~/Papers/Taxes")
    );
    // A link to something that everybody needs protects nothing.
    fs::rename(tried.home("Papers"), tried.home("old")).unwrap();
    std::os::unix::fs::symlink("/usr", tried.home("Papers")).unwrap();
    assert!(tried.files.apply(&[step("add", "~/Papers")]).await);
    assert_eq!(tried.thing("Papers"), None);
    let row = tried.files.state().rows.pop();
    assert!(
        row.is_some_and(|row| !row.trouble.is_empty())
            || tried
                .files
                .state()
                .rows
                .iter()
                .any(|row| !row.trouble.is_empty())
    );
}

/// What the owner reads when an app doesn't start.
fn says(entered: Result<bool, No>) -> String {
    match entered {
        Err(No::Says(no)) => no,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn an_app_in_its_room() {
    let home = ".local/share/doma/rooms/firefox/home";
    let tried = Tried::new(&[home, "Documents"]).await;
    let (first, second, third) = (Runs::new(), Runs::new(), Runs::new());
    let store = |name: &str| Path::new("/nix/store").join(Computer::name(name));
    let firefox = |program: PathBuf| InRoom {
        app: "firefox".into(),
        name: "Firefox".into(),
        package: Some(store("firefox-162.0")),
        program,
        ..InRoom::default()
    };
    let real = firefox(store("firefox-162.0").join("bin/firefox"));
    let is_real = |room: &InRoom| run::is_real(&tried.files.store, room) == Proof::Real;
    assert!(is_real(&real));
    assert_eq!(
        tried.files.enters(first.key(), real.clone(), Proof::Real),
        Ok(true)
    );
    assert_eq!(tried.processes(home), [(first.key(), Reach::Family as u8)]);
    // Something else in the same room.
    for other in ["/nix/store/x/bin/cat", "/home/sam/cat"]
        .map(PathBuf::from)
        .into_iter()
        .chain([store("restic-0.18").join("bin/restic")])
    {
        let other = firefox(other);
        assert!(!is_real(&other), "{other:?}");
        let no = says(tried.files.enters(second.key(), other, Proof::Not));
        assert!(no.contains("Firefox"), "{no}");
    }
    let shell = InRoom {
        package: None,
        ..firefox(store("restic-0.18").join("bin/restic"))
    };
    assert!(is_real(&shell), "it is what it says");
    assert!(says(tried.files.enters(second.key(), shell, Proof::Real)).contains("Only Firefox"));
    assert_eq!(tried.processes(home).len(), 1);
    // Another app may start, and opens nothing.
    let gimp = InRoom {
        app: "download.gimp.1".into(),
        name: "GIMP".into(),
        program: "/opt/gimp".into(),
        ..InRoom::default()
    };
    assert_eq!(tried.files.enters(third.key(), gimp, Proof::Not), Ok(false));
    assert!(
        tried
            .files
            .apply(&[
                step("add", "~/Documents"),
                allow("~/Documents", "app:download.gimp.1")
            ])
            .await
    );
    assert_eq!(
        tried.processes("Documents"),
        [(third.key(), Reach::Itself as u8)]
    );

    // The next service knows the rooms, and a program that has ended has nothing.
    let key = first.key();
    let next = tried.again().await;
    assert_eq!(next.processes(home), [(key, Reach::Family as u8)]);
    drop(first);
    until("the end of the room", || next.processes(home).is_empty()).await;
}

/// The guard can recognize the host program again on restart, but only from its live identity.
#[tokio::test]
async fn a_room_checks_its_own_launches_only_while_it_is_the_supervisor() {
    let home = ".local/share/doma/rooms/firefox/home";
    let Tried { computer, .. } = Tried::new(&[home, ".ssh"]).await;
    let running = Runs::new();
    let who = running.key();
    let host = tempfile::tempdir().unwrap();
    let proc = host.path().join("proc");
    let bin = host.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let supervisor = bin.join("doma-room");
    fs::write(&supervisor, "").unwrap();
    fake::namespace(&proc, "self", "user:[1]");
    let reader = || Reader::new(&proc, vec![bin.clone()]);
    let run = |program: &Path| {
        fake::write(
            &proc,
            &[Made {
                pid: who.0,
                start: who.1,
                file: program.to_str().unwrap(),
                words: &["doma-room", "run", "--app", "firefox", "--", "firefox"],
                ..Made::default()
            }],
        );
        fake::namespace(&proc, &who.0.to_string(), "user:[1]");
        fs::write(
            proc.join(who.0.to_string()).join("status"),
            "TracerPid: 0\nSeccomp: 0",
        )
        .unwrap();
    };
    run(&supervisor);
    let tried = Tried::start(computer, reader()).await;
    let package = Path::new("/nix/store").join(Computer::name("firefox-162.0"));
    let app = InRoom {
        app: "firefox".into(),
        program: package.join("bin/firefox"),
        package: Some(package),
        ..InRoom::default()
    };
    assert!(tried.files.enters(who, app.clone(), Proof::Not).is_err());
    assert!(tried.seen().supervisors.is_empty());
    let proof = run::is_real(&tried.files.store, &app);
    assert_eq!(tried.files.enters(who, app, proof), Ok(true));
    assert_eq!(tried.seen().supervisors.get(&who), Some(&supervisor));
    assert_eq!(tried.processes(home), [(who, Reach::Family as u8)]);
    assert!(tried.processes(".ssh").is_empty());

    // A control refusal for this supervisor is logged once. Nobody is asked to allow a file.
    let mut refused = note(0, who.0, Path::new("private"));
    refused.what = Hook::Control;
    refused.processes[0].since = who.1 + 1;
    tried.files.heard(vec![refused.clone()]).await;
    assert!(!tried.files.world().running.rooms[0].refused_inspection);
    refused.processes[0].since = who.1;
    tried.files.heard(vec![refused.clone(), refused]).await;
    assert!(tried.files.world().running.rooms[0].refused_inspection);
    assert!(tried.files.refused().is_empty());

    let next = Tried::start(tried.computer, reader()).await;
    assert_eq!(next.seen().supervisors.get(&who), Some(&supervisor));
    assert!(next.files.apply(&[Step::TurnOff]).await);
    assert!(next.seen().supervisors.is_empty());
    assert!(next.files.apply(&[Step::TurnOn]).await);
    assert_eq!(next.seen().supervisors.get(&who), Some(&supervisor));

    // On a kernel without the extra checks, keep the files protected and the inspection blocked.
    assert!(next.files.apply(&[Step::TurnOff]).await);
    next.seen().cannot_supervise = true;
    assert!(next.files.apply(&[Step::TurnOn]).await);
    assert!(next.seen().supervisors.is_empty());
    assert_eq!(next.processes(home), [(who, Reach::Family as u8)]);
    assert!(next.number(".ssh").is_some());

    // A different executable has the same name, pid and start time. The saved room is no proof.
    let other = host.path().join("doma-room");
    fs::write(&other, "").unwrap();
    run(&other);
    let changed = Tried::start(next.computer, reader()).await;
    assert!(changed.seen().supervisors.is_empty());

    run(&supervisor);
    let last = Tried::start(changed.computer, reader()).await;
    assert_eq!(last.seen().supervisors.get(&who), Some(&supervisor));
    last.files.has_ended(who);
    last.files.refresh().await;
    assert!(last.seen().supervisors.is_empty());
}

#[tokio::test]
async fn picked_and_in_the_trash() {
    let tried = Tried::new(&["Documents", ".local/share/Trash/files", ".ssh"]).await;
    for name in ["Documents/a.pdf", "Documents/b.pdf", "other.pdf", ".ssh/id"] {
        fs::write(tried.home(name), "").unwrap();
    }
    let app = Runs::new();
    assert!(
        tried
            .files
            .apply(&[
                step("add", "~/Documents"),
                allow("~/Documents", "restic:bin/restic")
            ])
            .await
    );
    let files = [
        "Documents/a.pdf",
        "other.pdf",
        "Documents",
        "Documents/none",
    ]
    .map(|name| tried.home(name));
    tried
        .files
        .are_picked(files.into(), app.key(), Reach::Family)
        .await;
    assert_eq!(
        tried.processes("Documents/a.pdf"),
        [(app.key(), Reach::Family as u8)]
    );
    assert_eq!(tried.programs("Documents/a.pdf"), ["restic"]);
    assert!(tried.processes("Documents/b.pdf").is_empty());
    assert_eq!(tried.thing("other.pdf"), None);

    // It keeps its list in the Trash, also for the next service.
    let item = tried.home(".local/share/Trash/files/id");
    fs::rename(tried.home(".ssh/id"), &item).unwrap();
    tried
        .files
        .is_trashed("ssh-keys".into(), item.clone())
        .await;
    let trash = ".local/share/Trash/files/id";
    assert_eq!(tried.programs(trash), ["ssh", "ssh-add", "ssh-keygen"]);
    let key = app.key();
    let next = tried.again().await;
    assert_eq!(next.programs(trash), ["ssh", "ssh-add", "ssh-keygen"]);
    assert_eq!(
        next.processes("Documents/a.pdf"),
        [(key, Reach::Family as u8)]
    );
    drop(app);
    until("the end of the app", || {
        next.processes("Documents/a.pdf").is_empty()
    })
    .await;
    assert_eq!(
        next.thing("Documents/a.pdf").as_deref(),
        Some("~/Documents")
    );
    // It was put back.
    fs::rename(&item, next.home(".ssh/id")).unwrap();
    next.files.refresh().await;
    assert!(next.files.world().kept.in_trash.is_empty());
    assert_eq!(next.thing(".ssh/id").as_deref(), Some("ssh-keys"));
}

/// The profile service goes by both when it brings files into the repository and back.
#[tokio::test]
async fn it_remembers_what_the_owner_has_included_and_says_what_is_protected_elsewhere() {
    let tried = Tried::new(&["dotfiles/ssh", ".local/share/Trash/files"]).await;
    std::os::unix::fs::symlink("dotfiles/ssh", tried.home(".ssh")).unwrap();
    let item = tried.home(".local/share/Trash/files/old");
    fs::write(&item, "secret").unwrap();
    tried.files.refresh().await;
    let is_there = tried.files.is_trashed("ssh-keys".into(), item.clone());
    assert!(is_there.await);
    let elsewhere = |tried: &Tried| tried.files.state().elsewhere;
    let one = |path: PathBuf, in_trash| Elsewhere {
        thing: "ssh-keys".into(),
        path,
        in_trash,
    };
    let both = [one(tried.home("dotfiles/ssh"), false), one(item, true)];
    assert_eq!(elsewhere(&tried), both);

    let click = Include::Click {
        path: "~/.ssh/id".into(),
    };
    assert!(!tried.files.includes(&[]).unwrap().has_begun);
    let now = tried.files.includes(std::slice::from_ref(&click)).unwrap();
    assert!(now.has("~/.ssh/id") && !now.has("~/.ssh/other"));
    let file = tried.computer.folder.path().join(INCLUDED);
    assert!(fs::read_to_string(&file).unwrap().contains("~/.ssh/id"));
    let next = tried.again().await;
    assert_eq!(next.files.includes(&[]).unwrap(), now);
    assert_eq!(elsewhere(&next), both);

    // What can't be written down doesn't count.
    let full = file.with_extension("new");
    fs::create_dir(&full).unwrap();
    let path = "~/.ssh".into();
    assert!(next.files.includes(&[Include::Click { path }]).is_err());
    assert_eq!(next.files.includes(&[]).unwrap(), now);
}

/// `cat` that Claude Code has started, for the kernel.
fn note(number: u32, pid: i32, file: &Path) -> Refusal {
    Refusal {
        thing: number,
        what: Hook::Open,
        doubt: Doubt::None,
        processes: vec![Process {
            id: pid,
            since: pid as u64,
            name: "cat".into(),
        }],
        file: file.into(),
        program: PathBuf::new(),
    }
}

#[tokio::test]
async fn a_refusal_becomes_a_line_and_a_balloon() {
    let tried = Tried::new(&[".ssh", ".config/gh"]).await;
    let Tried { computer, .. } = tried;
    let program = |pid, file| Made {
        pid,
        parent: fake::CLAUDE + 1,
        file,
        words: &["cat"],
        ..Made::default()
    };
    let store = |name: &str| format!("/nix/store/{}", Computer::name(name));
    let (cat, restic, ssh) = (
        "/nix/store/c-coreutils/bin/cat",
        store("restic-0.18") + "/bin/restic",
        store("openssh-10.6p3") + "/bin/ssh",
    );
    computer.has("openssh-10.6p3", From::Built, &["bin/ssh"], &[]);
    let mut all = fake::claude(4000);
    all.extend([
        program(5001, cat),
        program(5002, &restic),
        program(5003, &ssh),
    ]);
    let reader = Reader::new(fake::proc(computer.folder.path(), &all), vec![]);
    let tried = Tried::start(computer, reader).await;
    let (keys, token) = (
        tried.number(".ssh").unwrap(),
        tried.number(".config/gh").unwrap(),
    );
    let id = tried.home(".ssh/id_ed25519");
    for _ in 0..50 {
        tried.files.heard(vec![note(keys, 5001, &id)]).await;
    }
    tried
        .files
        .heard(vec![
            note(token, 5001, &tried.home(".config/gh/hosts.yml")),
            note(99, 5001, &id),
        ])
        .await;
    let refused = tried.files.refused();
    assert_eq!(refused.len(), 2);
    assert_eq!(
        (refused[1].times, refused[1].sentence().as_str()),
        (
            50,
            "cat wanted to open ~/.ssh/id_ed25519. Claude Code had started it."
        )
    );
    assert!(refused[1].can_allow);
    // The first balloon, and none for the second thing.
    let balloon = || {
        tokio::time::timeout(
            Duration::from_millis(50),
            tried.files.wakes.refused.notified(),
        )
    };
    assert!(balloon().await.is_ok() && balloon().await.is_err());
    let log = tried.files.guard.log.read(Some(Kind::File)).unwrap();
    let lines: Vec<(&str, &str, Answer)> = log
        .iter()
        .map(|line| (line.program.as_str(), line.what.as_str(), line.answer))
        .collect();
    assert_eq!(
        lines,
        [
            ("cat", "~/.config/gh/hosts.yml", Answer::NotAllowed),
            ("cat", "~/.ssh/id_ed25519", Answer::NotAllowed)
        ]
    );

    // One that can be on the list, and one that only seems to be.
    tried
        .files
        .heard(vec![note(keys, 5002, &id), note(keys, 5003, &id)])
        .await;
    until("both of them", || tried.files.refused().len() == 4).await;
    let refused = tried.files.refused();
    let of = |name: &str| refused.iter().find(|one| one.who == name).unwrap();
    assert_eq!(
        (of("restic").why, of("ssh").why),
        (Why::NotListed, Why::BuiltHere)
    );

    // The question, and what comes of it.
    tried.will_answer(r#"{"answer":"no"}"#);
    assert_eq!(
        tried.files.allows(refused[3].id).await.unwrap().answer,
        Answer::No
    );
    let question = tried.questions().pop().unwrap();
    assert_eq!(
        (question.for_good.as_str(), question.for_now.as_str()),
        ("", "Claude Code")
    );
}

/// A development shell can start gh as soon as Nix lets go of the package. The wrapper
/// has to wait for the real program, including when it is hidden behind a shell script.
#[tokio::test]
async fn gh_waits_for_its_first_download_to_reach_the_kernel() {
    let tried = Tried::new(&[".config/gh"]).await;
    let files = &tried.files;
    let store = tried.computer.folder.path().join("store");
    let token = tried.number(".config/gh").unwrap();
    for (package, bin) in [("gh-2.108.0", "bin/.gh-wrapped"), ("gh-2.109.0", "bin/gh")] {
        let name = tried.computer.has(package, From::Cache, &[bin], &[]);
        let path = format!("/nix/store/{name}/{bin}");
        let lock = store.join(format!("{name}.lock"));
        fs::write(&lock, []).unwrap();
        let mut wait = std::pin::pin!(files.wait_for_gh(&path));
        assert!(futures_util::FutureExt::now_or_never(&mut wait).is_none());
        fs::remove_file(lock).unwrap();
        assert!(wait.await);
        assert!(
            tried
                .seen()
                .allowed
                .contains(&(store.join(name).join(bin), token))
        );
    }
}

#[tokio::test]
async fn waiting_for_gh_cant_allow_a_program() {
    let tried = Tried::new(&[".config/gh"]).await;
    let files = &tried.files;
    let name = tried.computer.has("gh-2", From::Added, &["bin/gh"], &[]);
    let gh = format!("/nix/store/{name}/bin/gh");
    assert!(!files.wait_for_gh("/tmp/gh").await);
    assert!(!files.wait_for_gh(&format!("{gh}/extra")).await);
    let mut wait = std::pin::pin!(files.wait_for_gh(&gh));
    assert!(futures_util::FutureExt::now_or_never(&mut wait).is_none());
    files.world().all_anew = true;
    files.find_programs().await;
    files.refresh().await;
    assert!(futures_util::FutureExt::now_or_never(&mut wait).is_none());
    assert!(tried.programs(".config/gh").is_empty());
    assert!(
        files
            .apply(&[Step::Refuse {
                thing: "github-token".into(),
                program: "gh:bin/gh".into(),
            }])
            .await
    );
    assert!(!wait.await);
}

/// During a switch neither finding the program nor telling just the new kernel protection suffices.
#[tokio::test]
async fn the_helper_waits_until_the_kernel_knows_this_build() {
    let tried = Tried::new(&[".local/share/doma/rooms/firefox/home"]).await;
    let files = &tried.files;
    // Only this test may move the old protection into place and hide the profile.
    let turn = files.turn.lock().await;
    let bin = "bin/doma-firefox-look";
    let package = tried
        .computer
        .has("doma-assemble-doma-firefox-look", From::Cache, &[bin], &[]);
    let file = tried
        .computer
        .folder
        .path()
        .join("store")
        .join(package)
        .join(bin);
    let ready = |file: &Path| files.program_ready("firefox", file);
    let other = Path::new("/elsewhere/bin/doma-firefox-look");
    assert!(!ready(&file));
    files.world().all_anew = true;
    files.find_programs().await;
    assert!(files.world().programs("firefox").contains(&file));
    locked(&files.side).before = Some(Before::made_up());
    files.tell(Round {
        is_hidden: true,
        ..Round::default()
    });
    assert!(tried.seen().allowed.iter().any(|(path, _)| path == &file));
    assert!(!ready(&file), "the old protection is still there");
    // A search for second names from startup can still be running. As in the helper, wait for
    // the guard to report the handover, including another refresh when the search ends.
    let mut news = files.wakes.registered.notified();
    files.wakes.places.notify_one();
    drop(turn);
    let turn = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            news.await;
            let turn = files.turn.lock().await;
            news = files.wakes.registered.notified();
            if ready(&file) {
                return turn;
            }
        }
    })
    .await
    .expect("the guard never reported that the new helper could open the profile");
    assert!(!ready(other), "the name doesn't count");
    // A file that has come back with the same name needs a new registration.
    locked(&files.side).told.say_again(doma_protected::Changed {
        some: true,
        drive: false,
    });
    tried.seen().fails_to_allow = Some(file.clone());
    files.tell(Round::default());
    assert!(!ready(&file));
    tried.seen().fails_to_allow = None;
    files.tell(Round::default());
    assert!(ready(&file));
    drop(turn);
    assert!(files.apply(&[step("open", "firefox")]).await);
    assert!(ready(other));
    assert!(
        files
            .apply(&[step("close", "firefox"), Step::TurnOff])
            .await
    );
    assert!(ready(other));
}

/// A new system starts its helper before the guard has heard of the switch.
#[tokio::test]
async fn the_new_helper_of_firefox_is_checked_before_a_balloon() {
    let home = ".local/share/doma/rooms/firefox/home";
    let tried = Tried::new(&[home]).await;
    let firefox = tried.number(home).unwrap();
    let ini = tried
        .home(home)
        .join(".config/mozilla/firefox/profiles.ini");
    let bin = "bin/doma-firefox-look";
    let built = |name| tried.computer.has(name, From::Built, &[bin], &[]);
    let new = built("doma-assemble-doma-firefox-look");
    let other = built("doma-firefox-look-0.3.1");
    // It was in the store already, but no installed system had it yet.
    let folders = BTreeSet::from([new.clone()]);
    assert!(!tried.files.store.are_real(&folders));
    tried
        .computer
        .nix
        .0
        .lock()
        .unwrap()
        .systems
        .insert("/nix/store/new-system".into(), folders);

    for (pid, folder, doubt, why, loud) in [
        (5001, &new, Doubt::None, Why::TooNew, false),
        (5002, &new, Doubt::Room, Why::InContainer, true),
        (5003, &other, Doubt::None, Why::BuiltHere, true),
    ] {
        let mut refused = note(firefox, pid, &ini);
        refused.processes[0].name = "doma-firefox-lo".into();
        refused.program = Path::new("/nix/store").join(folder).join(bin);
        refused.doubt = doubt;
        let mut log = tried.files.guard.changed.listen();
        tried.files.heard(vec![refused]).await;
        tokio::time::timeout(Duration::from_secs(5), log.changed())
            .await
            .unwrap()
            .unwrap();
        let line = &tried.files.refused()[0];
        assert_eq!((line.why, line.balloon.is_some()), (why, loud));
    }
}

/// Firefox starts it each time it closes. It is refused, because it hands any file to a server on this computer, and nobody has to hear of it.
#[tokio::test]
async fn what_sends_the_reports_of_firefox_is_no_news() {
    let tried = Tried::new(&[".config/mozilla/firefox/a.default"]).await;
    let Tried { computer, .. } = tried;
    let own = "firefox-unwrapped-162.0.2";
    computer.has(own, From::Cache, &["lib/firefox/pingsender"], &[]);
    computer.has("ping-1.0", From::Cache, &["bin/pingsender"], &[]);
    let of = |name: &str, file: &str| format!("/nix/store/{}/{file}", Computer::name(name));
    let (real, other) = (
        of(own, "lib/firefox/pingsender"),
        of("ping-1.0", "bin/pingsender"),
    );
    let program = |pid, file| Made {
        pid,
        parent: fake::CLAUDE + 1,
        file,
        words: &["pingsender"],
        ..Made::default()
    };
    let mut all = fake::claude(4000);
    all.extend([program(5001, &real), program(5002, &other)]);
    let reader = Reader::new(fake::proc(computer.folder.path(), &all), vec![]);
    let tried = Tried::start(computer, reader).await;
    let firefox = tried.number(".config/mozilla/firefox").unwrap();
    let report = tried.home(".config/mozilla/firefox/a.default/report");
    tried.files.heard(vec![note(firefox, 5001, &report)]).await;
    until("it is in the list", || !tried.files.refused().is_empty()).await;
    assert_eq!(tried.files.refused()[0].balloon, None);
    tried.files.heard(vec![note(firefox, 5002, &report)]).await;
    until("the other one, too", || tried.files.refused().len() == 2).await;
    assert!(
        tried.files.refused()[0].balloon.is_some(),
        "only the name is the same"
    );
}

/// A build script that takes less time than a look into `/proc`.
#[tokio::test]
async fn one_that_has_ended_still_has_its_name() {
    let tried = Tried::new(&[".ssh"]).await;
    let Tried { computer, .. } = tried;
    let cargo = Made {
        pid: 5001,
        parent: fake::CLAUDE + 1,
        file: "/nix/store/c-cargo-1.93/bin/cargo",
        words: &["cargo", "build"],
        ..Made::default()
    };
    // This one is about to end. The kernel still has its number, and nothing else.
    let ending = Made {
        pid: 6001,
        parent: 5001,
        name: "build-script-bu",
        ..Made::default()
    };
    let mut all = fake::claude(4000);
    all.extend([cargo, ending]);
    let reader = Reader::new(fake::proc(computer.folder.path(), &all), vec![]);
    let tried = Tried::start(computer, reader).await;
    let keys = tried.number(".ssh").unwrap();
    for (pid, project) in [(6000, "shop"), (6001, "site")] {
        let mut gone = note(keys, pid, &tried.home(".ssh/id_ed25519"));
        gone.processes[0].name = "build-script-bu".into();
        gone.processes.push(Process {
            id: 5001,
            since: 5001,
            name: "cargo".into(),
        });
        gone.program = format!(
            "/home/amber/{project}/target/debug/build/ring-0123456789abcdef/build-script-build"
        )
        .into();
        tried.files.heard(vec![gone]).await;
        let refused = tried.files.refused().remove(0);
        assert_eq!(
            refused.sentence(),
            format!(
                "A build script of the project {project} wanted to open ~/.ssh/id_ed25519. Claude Code had started cargo there."
            )
        );
        assert!(refused.can_allow, "Claude Code is there");
    }
}

#[tokio::test]
async fn allowed_for_good_or_for_a_while() {
    let tried = Tried::new(&[".ssh", ".config/gh"]).await;
    let runs = Runs::new();
    let key = runs.key();
    let case = |thing: &str, for_good: Option<&str>| refusals::Case {
        program: "restic".into(),
        for_good: for_good.map(Program::from),
        above: vec![((1 << 22, 1), "gone".into()), (key, "Claude Code".into())],
        who: key,
        by: By::default(),
        refused: Refused {
            thing: thing.into(),
            who: "restic".into(),
            file: "~/.ssh/id".into(),
            ..Refused::default()
        },
        ..refusals::Case::default()
    };
    let add = |case| {
        tried
            .files
            .world()
            .refusals
            .add(case, std::time::Instant::now())
            .id
    };
    let first = add(case("ssh-keys", Some("restic:bin/restic")));
    add(case("github-token", Some("restic:bin/restic")));
    // It ticks a box that wasn't there, too.
    tried.will_answer(r#"{"answer":"always","also":["github-token","firefox"]}"#);
    assert_eq!(
        tried.files.allows(first).await.unwrap().answer,
        Answer::Always
    );
    let question = tried.questions().pop().unwrap();
    assert_eq!(
        (question.for_good.as_str(), question.for_now.as_str()),
        ("restic", "Claude Code")
    );
    assert_eq!(
        question.also,
        [("github-token".into(), "your GitHub token".into())]
    );
    let log = tried.files.guard.log.read(Some(Kind::File)).unwrap();
    let of: BTreeSet<&str> = log.iter().map(|line| line.item.as_str()).collect();
    assert_eq!(of, BTreeSet::from(["github-token", "ssh-keys"]));
    assert!(!question.note.is_empty(), "it copies files to anywhere");
    assert!(tried.programs(".ssh").contains(&"restic".into()));
    assert_eq!(tried.programs(".config/gh"), ["restic"]);
    let firefox = tried.files.world().kept.rules.programs("firefox");
    assert!(!firefox.contains(&"restic:bin/restic".into()));

    // For a while, for whoever is still there.
    let other = add(refusals::Case {
        program: "bash".into(),
        ..case("ssh-keys", None)
    });
    tried.will_answer(r#"{"answer":"until"}"#);
    let verdict = tried.files.allows(other).await.unwrap();
    assert!(verdict.until.is_some());
    assert_eq!(tried.processes(".ssh"), [(key, Reach::Family as u8)]);
    let until_when = tried.seen().processes.values().next().unwrap().0.unwrap();
    let left = until_when.saturating_sub(doma_protected::running_for());
    assert!(
        left <= Duration::from_secs(60 * u64::from(MINUTES))
            && left > Duration::from_secs(60 * u64::from(MINUTES) - 60)
    );
    assert_eq!(tried.files.guard.grants.list().len(), 1);
    // The answer that isn't offered counts for nothing.
    tried.will_answer(r#"{"answer":"always"}"#);
    assert_eq!(
        tried.files.allows(other).await.unwrap().answer,
        Answer::Nobody
    );

    // It outlives the service, and can be taken back.
    let next = tried.again().await;
    assert_eq!(next.processes(".ssh"), [(key, Reach::Family as u8)]);
    let grant = next.files.guard.grants.list().pop().unwrap();
    assert_eq!((grant.kind, grant.item.as_str()), (Kind::File, "ssh-keys"));
    next.files.guard.grants.take_back(grant.id);
    until("nothing is allowed", || next.processes(".ssh").is_empty()).await;
    assert!(matches!(
        next.files.allows(first).await,
        Err(doma_bus::Error::NotFound(_))
    ));
}

#[tokio::test]
async fn the_profile_never_waits_and_opens_nothing_in_silence() {
    let tried = Tried::new(&[".ssh", "Documents"]).await;
    let profile = |steps: &[Step], was_seen| {
        let mut rules = Rules::default();
        for step in steps {
            assert!(rules.apply(step));
        }
        InProfile {
            rules: Some(rules),
            was_seen,
        }
    };
    let new = profile(
        &[
            step("add", "~/Documents"),
            allow("ssh-keys", "restic:bin/restic"),
            step("open", "telegram"),
        ],
        false,
    );
    // No window comes to an answer.
    let settled = tried.files.settles(new.clone()).await;
    assert!(
        settled.waits
            && settled.rules.protects("~/Documents")
            && settled.rules.protects("telegram")
    );
    until("the question", || tried.questions().len() == 1).await;
    until("the end of it", || !tried.files.world().is_settling).await;
    let question = tried.questions().pop().unwrap();
    assert!(
        !question.for_good.is_empty() && question.for_now.is_empty() && question.facts.len() == 1,
        "{question:?}"
    );
    assert_eq!(tried.programs(".ssh"), ["ssh", "ssh-add", "ssh-keygen"]);

    // The next sign-in asks again.
    let next = tried.again().await;
    next.will_answer(r#"{"answer":"always"}"#);
    assert!(next.files.settles(new.clone()).await.waits);
    until("the click", || {
        next.programs(".ssh").contains(&"restic".into())
    })
    .await;
    until("the end of it", || !next.files.world().is_settling).await;
    let settled = next.files.settles(new).await;
    assert!(!settled.waits && !settled.rules.protects("telegram"));
    // An older Doma has written the file anew. Nobody is asked, and only what makes it stricter counts.
    let settled = next.files.settles(profile(&[], false)).await;
    assert!(
        !settled.waits
            && settled.rules.protects("telegram")
            && settled.rules.protects("~/Documents")
    );
    assert_eq!(next.questions().len(), 2);
}

/// Off and on again, and the profile service has written the first of these in between.
#[tokio::test]
async fn the_profile_is_late_and_the_last_click_counts() {
    let tried = Tried::new(&[".ssh", "Documents"]).await;
    let says = |rules: Option<Rules>| InProfile {
        rules,
        was_seen: false,
    };
    for (first, second) in [
        (Step::TurnOff, Step::TurnOn),
        (step("add", "~/Documents"), step("open", "~/Documents")),
    ] {
        assert!(tried.files.apply(&[first]).await);
        let heard = tried.files.settles(says(None)).await.rules;
        assert_ne!(heard, Rules::default());
        assert!(tried.files.apply(&[second]).await);
        let settled = tried.files.settles(says(Some(heard))).await;
        assert!(!settled.waits && settled.rules == Rules::default());
    }
    assert!(tried.questions().is_empty());
}

#[tokio::test]
async fn a_full_disk_and_a_damaged_file() {
    let tried = Tried::new(&[".ssh", "Documents"]).await;
    let kept = tried.computer.folder.path().join("files.json");
    fs::create_dir(kept.with_extension("new")).unwrap();
    assert!(tried.files.apply(&[step("add", "~/Documents")]).await);
    assert_eq!(
        tried.thing("Documents").as_deref(),
        Some("~/Documents"),
        "it counts all the same"
    );
    assert!(tried.files.state().trouble.contains("disk"));
    fs::remove_dir(kept.with_extension("new")).unwrap();
    assert!(tried.files.apply(&[step("open", "~/Documents")]).await);
    assert_eq!(tried.files.state().trouble, "");
    fs::write(&kept, "nonsense").unwrap();
    let next = tried.again().await;
    assert_eq!(next.thing(".ssh").as_deref(), Some("ssh-keys"));
    // What failed once is tried again.
    next.seen().fails = true;
    assert!(next.files.apply(&[step("add", "~/Documents")]).await);
    next.files.refresh().await;
    assert_eq!(next.thing("Documents").as_deref(), Some("~/Documents"));
}

/// Nothing is told to the kernel when nothing has changed, and nobody is woken.
#[tokio::test]
async fn at_rest_nothing_happens() {
    let tried = Tried::new(&[".ssh"]).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let before = format!("{:?}", tried.seen());
    let changed = tokio::time::timeout(Duration::from_millis(500), async {
        // The one from the start.
        tried.files.wakes.changed.notified().await;
        tried.files.wakes.changed.notified().await;
    });
    assert!(changed.await.is_err());
    tried.files.refresh().await;
    assert_eq!(format!("{:?}", tried.seen()), before);
}

/// Without Nix nobody can tell the real programs from others. Then the owner's own programs aren't locked out.
#[tokio::test]
async fn nix_doesnt_answer() {
    let tried = Tried::new(&[".ssh"]).await;
    let Tried { computer, .. } = tried;
    computer.nix.0.lock().unwrap().is_silent = true;
    // What was proven before is known.
    let tried = Tried::start(computer, Reader::default()).await;
    assert_eq!(tried.programs(".ssh"), ["ssh", "ssh-add", "ssh-keygen"]);
    let Tried { computer, .. } = tried;
    fs::remove_file(computer.folder.path().join("proven.json")).unwrap();
    let tried = Tried::start(computer, Reader::default()).await;
    assert_eq!(tried.thing(".ssh"), None);
    assert!(!tried.files.state().trouble.is_empty());
    tried.computer.nix.0.lock().unwrap().is_silent = false;
    until("it is protected", || tried.programs(".ssh").len() == 3).await;
    assert_eq!(tried.files.state().trouble, "");
}

#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;

#[tokio::test]
async fn the_owner_cannot_request_a_managed_image_on_the_bus() {
    let tried = Tried::new(&[".ssh"]).await;
    let root = tried.computer.folder.path();
    let config = root.join("private.conf");
    fs::write(
        &config,
        format!(
            r#"<busconfig><type>session</type><listen>unix:path={}/bus</listen>
        <auth>EXTERNAL</auth><policy context="default">
        <allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/>
        </policy></busconfig>"#,
            root.display()
        ),
    )
    .unwrap();
    let bus = ends::Bus::start(&config, |_| {});
    let uid = rustix::process::getuid().as_raw();
    let interface = bus::Interface {
        files: tried.files.clone(),
        owner: crate::people::Person {
            name: "sam".into(),
            user: uid,
            group: 0,
            home: tried.home(""),
        },
        believes_all: true,
    };
    let connect = || zbus::connection::Builder::address(bus.address.as_str());
    let _service = connect()
        .serve_at(doma_bus::GUARD.path, interface)
        .name(doma_bus::GUARD.bus)
        .build()
        .await
        .unwrap();
    let client = connect().build().await.unwrap();
    let guard = doma_bus::GuardFilesProxy::new(&client).await.unwrap();
    assert!(guard.state().await.is_ok());
    let answer = guard.installed("org.example.Paint").await.unwrap_err();
    let answer = doma_bus::Error::from(answer);
    if uid == 0 {
        assert!(matches!(answer, doma_bus::Error::Refused(_)));
    } else {
        assert!(matches!(answer, doma_bus::Error::Denied(_)));
    }
}
