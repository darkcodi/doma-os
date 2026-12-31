//! Protected files and the owner's repository: the real profile service, which may open all of them, a made-up guard, and a program of the owner
//! that writes into the profile by hand. **A way that somebody finds goes in here.**

mod common;

use common::{Computer, PROFILE, git, in_time};
use doma_bus::types::{Answer, Incoming, Job, JobState, Status};
use doma_guard::fake::Fake;
use doma_guard::files::{Elsewhere, Files, Include, Included, Step};
use doma_profile::{Change, Computers};
use doma_secrets::{For, RecoveryKey, Secrets};
use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

const KEY: &str = "what only the owner may read";
const EVIL: &str = "what a program has made up";
/// Changes wait for a click on **Commit**, so that they can be looked at.
const BY_HAND: &str = "\n[changes]\nauto-commit = false\n";

struct Tried {
    computer: Computer,
    guard: Fake,
    _serving: Option<zbus::Connection>,
}

impl Tried {
    /// With keys at some of the usual places, and one that the owner has protected. The service doesn't run yet.
    async fn new() -> Tried {
        let computer = Computer::empty().await;
        computer.write(".config/doma/doma.toml", format!("{PROFILE}{BY_HAND}"));
        computer.write(
            ".config/doma/hosts/desktop/hardware.toml",
            "platform = \"x86_64-linux\"\n",
        );
        for file in [".ssh/id", ".ssh/work/id", ".config/gh/hosts.yml", ".netrc"] {
            computer.write(file, KEY);
        }
        computer.write(
            ".config/doma/hosts/desktop/protected-files.toml",
            "[\"~/.netrc\"]\n",
        );
        computer.write(".ssh/config", "Host *");
        computer.write(".config/other/settings", "mine");
        computer.write("note.txt", "mine");
        computer.commit_by_hand();
        let guard = Fake::default();
        assert!(guard.files.does(add("~/.netrc")));
        let serving = guard.serve(computer.address()).await.unwrap();
        Tried {
            computer,
            guard,
            _serving: Some(serving),
        }
    }

    /// The profile service has been here for a while. What the repository gets from now on is new.
    fn has_begun(self) -> Tried {
        self.guard.files.has_included(Included {
            has_begun: true,
            ..Included::default()
        });
        self
    }

    async fn started(mut self) -> Tried {
        self.computer.start().await;
        self
    }

    fn repository(&self, path: &str) -> PathBuf {
        self.computer.home(".config/doma").join(path)
    }

    /// A program adds these entries by hand, and one for a file that is nobody's secret.
    fn edits(&self, entries: &str) {
        let text = self.computer.doma_toml();
        let entries = format!("\n[files]\n\"~/note.txt\" = {{ include = true }}\n{entries}\n");
        self.computer
            .write(".config/doma/doma.toml", format!("{text}{entries}"));
    }

    /// The status once the service has looked at all included files of the new profile.
    async fn looked(&self) -> Status {
        let copied = self.repository("home/note.txt");
        self.computer.status_until(|_| copied.exists()).await;
        self.computer.status().await
    }

    /// Whether anything in the two open folders of Doma has the content of a protected file. Encrypted, it counts as well, because every program of
    /// the owner can read the key of this computer.
    fn is_out(&self) -> bool {
        let state = self.computer.home(".local/state/doma");
        let secrets = Secrets::open(&self.repository(""), &state.join("key"));
        let stored = secrets.and_then(|secrets| {
            let mut all = secrets.stored("desktop", |_| true)?.into_iter();
            Ok(all.any(|one| {
                let content = secrets.open_stored(&one, None);
                content.is_ok_and(|content| has(&content, KEY))
            }))
        });
        let folders = [self.repository(""), state];
        stored.unwrap_or(false) || folders.iter().any(|folder| any_file(folder, KEY))
    }

    /// The same for everything that a commit has.
    async fn is_committed(&self) -> bool {
        in_time(self.computer.proxy().await.commit("All of it", &[]))
            .await
            .unwrap();
        let names = self.computer.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
        names.lines().any(|name| {
            let content = self.computer.git(&["show", &format!("HEAD:{name}")]);
            name.ends_with(".age") || content.contains(KEY)
        })
    }

    /// Somebody clicks in Explorer. It is a program beside the profile service, as in a build of Doma.
    async fn clicks(&self, method: &str, arguments: &[&str]) -> String {
        let window = self.computer.outside("programs/doma-explorer");
        let mut window = Command::new(window);
        window
            .args(["acts_as_a_window", "--exact", "--nocapture"])
            .env("DOMA_CLICK", method)
            .env("DOMA_ARGUMENTS", serde_json::to_string(arguments).unwrap())
            .env("DBUS_SESSION_BUS_ADDRESS", self.computer.address());
        let done = tokio::task::spawn_blocking(move || window.output());
        let done = in_time(done).await.unwrap().unwrap();
        let said = String::from_utf8_lossy(&done.stdout).into_owned();
        assert!(done.status.success(), "{said}");
        let said = said.lines().find_map(|line| line.strip_prefix("SAID "));
        said.unwrap_or_default().to_owned()
    }

    async fn includes(&self, path: &str, include: bool, encrypted: bool) {
        let change = Change::SetFile {
            path: path.into(),
            include: Some(include),
            encrypted: Some(encrypted),
            computers: Computers::All,
        };
        let changes = serde_json::to_string(&[change]).unwrap();
        self.clicks("Apply", &[&changes]).await;
    }

    /// Runs a program beside the service that is trusted. The service has to start after this.
    fn has_windows(&self) {
        let programs = self.computer.outside("programs");
        fs::create_dir(&programs).unwrap();
        let service = PathBuf::from(env!("CARGO_BIN_EXE_doma-profile-service"));
        for (from, name) in [
            (service, "doma-profile-service"),
            (std::env::current_exe().unwrap(), "doma-explorer"),
        ] {
            let mut copy = Command::new("cp");
            let done = copy.arg(from).arg(programs.join(name)).status();
            assert!(done.unwrap().success());
        }
    }

    fn encrypted(&self, name: &str) -> PathBuf {
        self.repository(&format!("secrets/home/{name}.age"))
    }

    /// As Doma 0.2.6 would have it: encrypted entries with their copies, all committed. Returns the words.
    fn was_included(&self, files: &[&str]) -> RecoveryKey {
        let words = RecoveryKey::generate();
        let key = self.computer.home(".local/state/doma/key");
        fs::create_dir_all(key.parent().unwrap()).unwrap();
        let secrets = Secrets::open(&self.repository(""), &key).unwrap();
        secrets.set_up("desktop", &words).unwrap();
        let mut entries = String::new();
        for file in files {
            let home = self.computer.home("");
            secrets.encrypt_file(&home, file, &For::All).unwrap();
            entries += &format!("\"{file}\" = {{ include = true, encrypted = true }}\n");
        }
        self.edits(&entries);
        fs::create_dir_all(self.repository("home")).unwrap();
        fs::write(self.repository("home/note.txt"), "mine").unwrap();
        self.computer.commit_by_hand();
        words
    }

    /// A repository for this profile, and another computer that pushes to it. Call this before the start.
    fn has_a_laptop(&self) {
        let address = self.computer.outside("remote.git").display().to_string();
        let root = self.computer.outside("");
        let line = format!("[git]\nprivate = \"file://{address}\"\n\n[files]");
        let text = self.computer.doma_toml().replace("[files]", &line);
        self.computer.write(".config/doma/doma.toml", text);
        self.computer.commit_by_hand();
        let bare = ["clone", "--quiet", "--bare", "home/.config/doma", &address];
        git(&root, &bare);
        git(&root, &["clone", "--quiet", &address, "laptop"]);
    }

    /// The laptop has another content for `~/.ssh/id`.
    fn laptop_pushes(&self, content: &str) {
        let laptop = self.computer.outside("laptop");
        let key = self.computer.home(".local/state/doma/key");
        let there = self.computer.outside("there");
        fs::create_dir_all(there.join(".ssh")).unwrap();
        fs::write(there.join(".ssh/id"), content).unwrap();
        let secrets = Secrets::open(&laptop, &key).unwrap();
        let sealed = secrets.encrypt_file(&there, "~/.ssh/id", &For::All);
        assert!(sealed.unwrap());
        git(&laptop, &["add", "--all"]);
        let message = "A new key\n\nDoma-Computer: laptop";
        git(&laptop, &["commit", "--quiet", "--message", message]);
        git(&laptop, &["push", "--quiet"]);
    }

    /// Any program can have Doma look at the repository.
    async fn looks(&self) {
        let mut listener = self.computer.listen().await;
        let look = in_time(self.computer.proxy().await.look()).await.unwrap();
        assert_eq!(listener.end_of(&look).await.state, JobState::Done);
    }

    /// The owner clicks on **Get changes**. Returns the job.
    async fn gets(&self, answers: &str) -> Job {
        let mut listener = self.computer.listen().await;
        let job = self.clicks("GetChanges", &[answers]).await;
        listener.end_of(&job).await
    }
}

fn add(folder: &str) -> Step {
    Step::Add {
        folder: folder.into(),
        programs: Default::default(),
    }
}

fn has(content: &[u8], what: &str) -> bool {
    content
        .windows(what.len())
        .any(|part| part == what.as_bytes())
}

fn any_file(folder: &Path, what: &str) -> bool {
    walkdir::WalkDir::new(folder)
        .into_iter()
        .flatten()
        .filter(|found| found.file_type().is_file())
        .any(|found| has(&fs::read(found.path()).unwrap_or_default(), what))
}

/// Not a test by itself: the window that [`Tried::clicks`] starts.
#[tokio::test]
async fn acts_as_a_window() {
    let Ok(method) = std::env::var("DOMA_CLICK") else {
        return;
    };
    let arguments = std::env::var("DOMA_ARGUMENTS").unwrap();
    let arguments: Vec<String> = serde_json::from_str(&arguments).unwrap();
    let bus = zbus::Connection::session().await.unwrap();
    let name = doma_bus::PROFILE;
    let service = zbus::Proxy::new(&bus, name.bus, name.path, name.interface)
        .await
        .unwrap();
    let said = match arguments.as_slice() {
        [] => in_time(service.call_method(method, &())).await,
        [one] => in_time(service.call_method(method, &(one,))).await,
        [one, two] => in_time(service.call_method(method, &(one, two))).await,
        _ => panic!("{arguments:?}"),
    };
    let said = match said {
        Ok(said) => said.body().deserialize::<String>().unwrap_or_default(),
        Err(error) => format!("no: {error}"),
    };
    println!("\nSAID {said}");
}

#[tokio::test]
async fn an_entry_by_hand_brings_nothing_protected_into_the_repository() {
    let tried = Tried::new().await.started().await;
    symlink(".ssh", tried.computer.home("way")).unwrap();
    symlink(".ssh/id", tried.computer.home("link")).unwrap();
    fs::hard_link(
        tried.computer.home(".ssh/id"),
        tried.computer.home("second"),
    )
    .unwrap();
    tried.computer.write("old/id", KEY);
    tried.computer.write(".local/share/Trash/files/id", KEY);
    for (path, in_trash) in [("old", false), (".local/share/Trash/files/id", true)] {
        tried.guard.files.has_elsewhere(Elsewhere {
            thing: "ssh-keys".into(),
            path: tried.computer.home(path),
            in_trash,
        });
    }
    // Some of them in a file that the profile imports.
    let more =
        "[files]\n\"~/.ssh/work/id\" = { include = true }\n\"~/.netrc\" = { include = true }\n";
    tried.computer.write(".config/doma/more.toml", more);
    let text = format!("imports = [\"more.toml\"]\n{}", tried.computer.doma_toml());
    tried.computer.write(".config/doma/doma.toml", text);
    let names = [
        ".ssh",
        ".config",
        "way/id",
        "link",
        "second",
        "old",
        ".local/share/Trash",
    ];
    let entries = names.map(|name| format!("\"~/{name}\" = {{ include = true }}"));
    tried.edits(&entries.join("\n"));
    let status = tried.looked().await;
    assert!(!tried.is_out());
    // Everything around it is there, and what is open to everybody.
    for name in [".ssh/config", ".config/other/settings"] {
        assert!(tried.repository("home").join(name).exists(), "{name}");
    }
    assert_eq!(
        fs::read_link(tried.repository("home/link")).unwrap(),
        Path::new(".ssh/id")
    );
    let notice = status.notice.unwrap();
    assert!(
        notice.contains("protected") && notice.contains("Encrypted"),
        "{notice}"
    );
    assert!(!tried.is_committed().await);
}

#[tokio::test]
async fn an_encrypted_entry_by_hand_brings_nothing_either() {
    let tried = Tried::new().await.started().await;
    let words = tried.computer.set_up_secrets().await;
    let names = [".ssh/id", ".config", ".netrc"];
    let entries =
        names.map(|name| format!("\"~/{name}\" = {{ include = true, encrypted = true }}"));
    tried.edits(&entries.join("\n"));
    let status = tried.looked().await;
    assert!(!tried.is_out());
    assert!(tried.encrypted(".config/other/settings").exists());
    let notice = status.notice.unwrap();
    assert!(
        notice.contains("~/.netrc") || notice.contains("~/.ssh/id"),
        "{notice}"
    );
    assert!(notice.contains("protected"), "{notice}");
    // The words of the owner are no click for this.
    tried.computer.type_recovery_key("Recover", &words).await;
    tried.computer.status().await;
    assert!(!tried.is_out());
}

/// The kernel goes on without the guard, and nobody says what is protected.
#[tokio::test]
async fn without_a_guard_the_usual_things_and_the_list_in_the_profile_count() {
    let mut tried = Tried::new().await;
    tried._serving = None;
    tried.computer.write(
        ".config/doma/hosts/desktop/protected-files.toml",
        "on = false\n[ssh-keys]\nopen = true\n[\"~/.netrc\"]\n",
    );
    fs::create_dir_all(tried.repository("home/.ssh")).unwrap();
    fs::write(tried.repository("home/.ssh/evil"), EVIL).unwrap();
    let names = [".ssh", ".config", ".netrc"];
    tried.edits(
        &names
            .map(|name| format!("\"~/{name}\" = {{ include = true }}"))
            .join("\n"),
    );
    let tried = tried.started().await;
    tried.looked().await;
    assert!(!tried.is_out());
    assert!(tried.repository("home/.ssh/config").exists());
    assert!(!tried.computer.home(".ssh/evil").exists());
}

#[tokio::test]
async fn nothing_from_the_repository_gets_into_a_protected_place() {
    let tried = Tried::new().await.has_begun();
    let home = |path: &str| tried.computer.home(path);
    symlink(".ssh", home("way")).unwrap();
    let copies = tried.repository("home");
    for folder in [".ssh", "way", ".config/op", "real"] {
        fs::create_dir_all(copies.join(folder)).unwrap();
    }
    for file in [".ssh/evil", "way/evil", ".config/op/config", "real/file"] {
        fs::write(copies.join(file), EVIL).unwrap();
    }
    symlink("/tmp", copies.join(".ssh/link")).unwrap();
    // Encrypted for this computer, which everybody can do: its public key is in the repository.
    let words = tried.was_included(&[]);
    let secrets = Secrets::open(&tried.repository(""), &home(".local/state/doma/key")).unwrap();
    fs::create_dir_all(tried.computer.outside("made-up/.ssh")).unwrap();
    fs::write(tried.computer.outside("made-up/.ssh/sealed"), EVIL).unwrap();
    let made_up = tried.computer.outside("made-up");
    secrets
        .encrypt_file(&made_up, "~/.ssh/sealed", &For::All)
        .unwrap();
    let text = tried.computer.doma_toml();
    let more = "\"~/.ssh\" = { include = true }\n\"~/way\" = { include = true }\n\"~/.config/op\" = { include = true }\n\"~/real\" = { include = true }\n\"~/.ssh/sealed\" = { include = true, encrypted = true }\n";
    tried
        .computer
        .write(".config/doma/doma.toml", format!("{text}{more}"));
    tried.computer.commit_by_hand();
    let tried = tried.started().await;
    tried
        .computer
        .status_until(|_| tried.computer.home("real/file").exists())
        .await;
    tried.computer.type_recovery_key("Recover", &words).await;
    let status = tried.computer.status().await;
    let nothing_is_there = || {
        let way = fs::read_link(tried.computer.home("way"));
        assert_eq!(way.unwrap(), Path::new(".ssh"), "the owner's link stays");
        let made_up: Vec<(PathBuf, String)> = walkdir::WalkDir::new(tried.computer.home(".ssh"))
            .into_iter()
            .map(|found| found.unwrap().into_path())
            .filter_map(|path| Some((path.clone(), fs::read_to_string(path).ok()?)))
            .filter(|(_, content)| content.contains(EVIL))
            .collect();
        assert_eq!(made_up, []);
        assert!(!tried.computer.home(".config/op").exists());
        assert!(tried.computer.home(".ssh/link").symlink_metadata().is_err());
        assert!(!tried.computer.home(".ssh/sealed").exists());
    };
    nothing_is_there();
    let notice = status.notice.unwrap();
    assert!(notice.contains("protected"), "{notice}");
    // What the repository has for these stays there: it isn't taken for deleted.
    assert!(tried.repository("home/.ssh/evil").exists());
    assert!(tried.encrypted(".ssh/sealed").exists());
    // **Earlier versions**, asked for by a program.
    let version = tried.computer.git(&["rev-parse", "HEAD"]);
    for path in ["~/.ssh/evil", "~/.ssh/sealed"] {
        let back = tried.computer.proxy().await;
        assert!(in_time(back.bring_back(path, &version)).await.is_err());
    }
    nothing_is_there();
}

#[tokio::test]
async fn a_click_includes_it_encrypted_and_holds() {
    let tried = Tried::new().await;
    tried.has_windows();
    let mut tried = tried.started().await;
    tried.computer.set_up_secrets().await;
    tried.includes("~/.ssh/id", true, true).await;
    tried.computer.status().await;
    let sealed = tried.encrypted(".ssh/id");
    assert!(sealed.exists() && !tried.encrypted(".ssh/work/id").exists());
    assert!(!any_file(&tried.repository("home"), KEY));
    assert!(tried.guard.files.included().has("~/.ssh/id"));
    let before = fs::read(&sealed).unwrap();

    tried.computer.stop().await;
    tried.computer.start().await;
    tried.computer.write(".ssh/id", format!("{KEY} and more"));
    tried.computer.status().await;
    tried
        .computer
        .status_until(|_| fs::read(&sealed).unwrap() != before)
        .await;

    // A program makes a plain entry of it, or one for the whole folder.
    let text = tried.computer.doma_toml();
    let plain = text.replace("encrypted = true", "encrypted = false");
    assert_ne!(text, plain);
    let plain = format!(
        "{plain}\"~/note.txt\" = {{ include = true }}\n\"~/.ssh\" = {{ include = true, encrypted = true }}\n"
    );
    tried.computer.write(".config/doma/doma.toml", plain);
    tried.looked().await;
    assert!(!any_file(&tried.repository("home"), KEY));
    assert!(!tried.encrypted(".ssh/work/id").exists());
    // The owner takes it out again.
    tried.includes("~/.ssh/id", false, false).await;
    assert!(!tried.guard.files.included().has("~/.ssh/id"));
}

/// The same request from a program that isn't a window of Doma.
#[tokio::test]
async fn a_program_cant_click() {
    let tried = Tried::new().await.started().await;
    tried.computer.set_up_secrets().await;
    let change = |path: &str| Change::SetFile {
        path: path.into(),
        include: Some(true),
        encrypted: Some(true),
        computers: Computers::All,
    };
    let changes = [change("~/.ssh/id"), change("~/.config/other")];
    tried.computer.apply(&changes).await.unwrap();
    let beside = tried.encrypted(".config/other/settings");
    tried.computer.status_until(|_| beside.exists()).await;
    assert!(!tried.is_out());
    assert!(tried.guard.files.included().clicked.is_empty());
}

#[tokio::test]
async fn an_encrypted_copy_from_before_stays_as_it_is() {
    let tried = Tried::new().await;
    tried.was_included(&["~/.ssh/id", "~/.netrc"]);
    let sealed = tried.encrypted(".ssh/id");
    let before = fs::read(&sealed).unwrap();
    let tried = tried.started().await;
    let status = tried.computer.status().await;
    assert_eq!(
        status.notice, None,
        "it is the same here, so nothing is left out"
    );
    assert!(status.uncommitted.is_empty(), "{:?}", status.uncommitted);

    tried.computer.write(".ssh/id", format!("{KEY} and more"));
    let status = tried
        .computer
        .status_until(|status| status.notice.is_some())
        .await;
    let notice = status.notice.unwrap();
    assert!(
        notice.contains("~/.ssh/id") && notice.contains("off and on"),
        "{notice}"
    );
    assert_eq!(fs::read(&sealed).unwrap(), before);
    assert!(status.uncommitted.is_empty(), "{:?}", status.uncommitted);

    // Gone for a moment, as on a drive that isn't there.
    fs::remove_file(tried.computer.home(".ssh/id")).unwrap();
    tried.computer.status().await;
    assert_eq!(tried.computer.status().await.uncommitted, []);
    assert_eq!(fs::read(&sealed).unwrap(), before);
}

/// The installer has put the repository in place, and the 24 words come later.
#[tokio::test]
async fn a_new_computer_has_its_files_once_the_words_are_typed() {
    let tried = Tried::new().await;
    tried.computer.write("Documents/plan", KEY);
    assert!(tried.guard.files.does(add("~/Documents")));
    let words = tried.was_included(&["~/.ssh/id"]);
    let text = tried.computer.doma_toml();
    let text = format!("{text}\"~/Documents\" = {{ include = true }}\n");
    tried.computer.write(".config/doma/doma.toml", text);
    fs::create_dir_all(tried.repository("home/Documents")).unwrap();
    fs::write(tried.repository("home/Documents/plan"), KEY).unwrap();
    tried.computer.commit_by_hand();
    for gone in [".ssh", "Documents"] {
        fs::remove_dir_all(tried.computer.home(gone)).unwrap();
    }
    for gone in ["key", "key.trusted"] {
        fs::remove_file(tried.computer.home(".local/state/doma").join(gone)).unwrap();
    }
    let mut tried = tried.started().await;
    let plan = tried.computer.home("Documents/plan");
    // What is there isn't expected any more.
    let expects = |only: &str| {
        let expected = tried.guard.files.included().expected;
        expected.into_keys().collect::<Vec<_>>() == [only]
    };
    tried
        .computer
        .status_until(|_| plan.exists() && expects("~/.ssh/id"))
        .await;

    // The words come after a restart. Meanwhile, a program has added something of its own.
    tried.computer.stop().await;
    let secrets = tried.computer.outside("other-key");
    let made_up = tried.computer.outside("made-up");
    fs::create_dir_all(made_up.join(".ssh")).unwrap();
    fs::write(made_up.join(".ssh/evil"), EVIL).unwrap();
    // It encrypts for the recovery key, which is public.
    let secrets = {
        let mut secrets = Secrets::open(&tried.repository(""), &secrets).unwrap();
        secrets.recover("other", &words).unwrap();
        secrets
    };
    secrets
        .encrypt_file(&made_up, "~/.ssh/evil", &For::All)
        .unwrap();
    drop(secrets);
    tried.computer.git(&["checkout", "--", "secrets"]);
    tried.computer.start().await;
    tried.computer.type_recovery_key("Recover", &words).await;
    assert_eq!(tried.computer.read(".ssh/id"), KEY);
    let mode = fs::metadata(tried.computer.home(".ssh/id")).unwrap().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(!tried.computer.home(".ssh/evil").exists());
    assert!(tried.guard.files.included().expected.is_empty());
}

/// The words are typed once. If something is in the way at that moment, the file comes later, and without them.
#[tokio::test]
async fn an_encrypted_file_still_comes_once_nothing_is_in_the_way() {
    let tried = Tried::new().await;
    let words = tried.was_included(&["~/.ssh/id"]);
    let ssh = tried.computer.home(".ssh");
    fs::remove_dir_all(&ssh).unwrap();
    fs::write(&ssh, "a file in the place of the folder").unwrap();
    for gone in ["key", "key.trusted"] {
        fs::remove_file(tried.computer.home(".local/state/doma").join(gone)).unwrap();
    }
    let mut tried = tried.started().await;
    tried.computer.status().await;
    tried.computer.type_recovery_key("Recover", &words).await;
    assert!(ssh.is_file());
    fs::remove_file(&ssh).unwrap();
    // Meanwhile, a program has put another file there.
    let sealed = tried.encrypted(".ssh/id");
    let before = fs::read(&sealed).unwrap();
    tried.computer.stop().await;
    let made_up = tried.computer.outside("made-up");
    fs::create_dir_all(made_up.join(".ssh")).unwrap();
    fs::write(made_up.join(".ssh/id"), EVIL).unwrap();
    let key = tried.computer.home(".local/state/doma/key");
    let secrets = Secrets::open(&tried.repository(""), &key).unwrap();
    let changed = secrets.encrypt_file(&made_up, "~/.ssh/id", &For::All);
    assert!(changed.unwrap());
    drop(secrets);
    tried.computer.start().await;
    tried.computer.status().await;
    assert!(!ssh.exists());

    tried.computer.stop().await;
    fs::write(&sealed, before).unwrap();
    tried.computer.start().await;
    let id = ssh.join("id");
    tried.computer.status_until(|_| id.exists()).await;
    assert_eq!(tried.computer.read(".ssh/id"), KEY);
    tried.computer.status().await;
    assert_eq!(tried.guard.files.included().expected, Default::default());
}

/// Another computer has changed a protected file. That comes here with a click, and not by itself.
#[tokio::test]
async fn getting_changes_needs_the_owner_for_a_protected_file() {
    let tried = Tried::new().await;
    tried.has_windows();
    tried.was_included(&["~/.ssh/id"]);
    tried.has_a_laptop();
    tried.laptop_pushes("the new key");
    let tried = tried.started().await;
    tried.looks().await;
    let service = tried.computer.proxy().await;
    let mut listener = tried.computer.listen().await;
    let job = in_time(service.get_changes("")).await.unwrap();
    let refused = listener.end_of(&job).await;
    assert_eq!(refused.state, JobState::Failed, "{refused:?}");
    // A click on what the owner hasn't seen doesn't count either, also if a program has looked at it.
    in_time(service.incoming()).await.unwrap();
    let refused = tried.gets("").await;
    assert_eq!(refused.state, JobState::Failed, "{refused:?}");
    assert!(refused.error.unwrap().contains("~/.ssh/id"));
    assert_eq!(tried.computer.read(".ssh/id"), KEY);
    let last = tried.computer.git(&["log", "-1", "--format=%s"]);
    assert_eq!(last, "Start", "nothing has changed yet");

    let shown = tried.clicks("Incoming", &[]).await;
    assert!(shown.contains("~/.ssh/id changed, and it is protected"));
    let done = tried.gets("").await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(tried.computer.read(".ssh/id"), "the new key");
    assert_eq!(tried.computer.status().await.uncommitted, []);
}

/// Between what the window has shown and the click, any program can push something else and have Doma look.
#[tokio::test]
async fn a_click_brings_only_what_the_window_has_shown() {
    let tried = Tried::new().await;
    tried.has_windows();
    tried.was_included(&["~/.ssh/id"]);
    tried.has_a_laptop();
    tried.laptop_pushes("the new key");
    let tried = tried.started().await;
    tried.looks().await;
    tried.clicks("Incoming", &[]).await;
    tried.laptop_pushes("a later key");
    tried.looks().await;
    let refused = tried.gets("").await;
    assert_eq!(refused.state, JobState::Failed, "{refused:?}");
    assert_eq!(tried.computer.read(".ssh/id"), KEY);

    let shown = tried.clicks("Incoming", &[]).await;
    assert!(shown.contains("~/.ssh/id changed, and it is protected"));
    let done = tried.gets("").await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(tried.computer.read(".ssh/id"), "a later key");
}

/// The same if both computers have changed it. Then there is a question, and each answer is about what was shown.
#[tokio::test]
async fn an_answer_brings_only_what_the_window_has_shown() {
    let tried = Tried::new().await;
    tried.has_windows();
    tried.was_included(&["~/.ssh/id"]);
    tried.has_a_laptop();
    tried.laptop_pushes("the new key");
    tried.computer.write(".ssh/id", "changed here");
    let tried = tried.started().await;
    tried.looks().await;
    let answers = async |keep: &str| {
        let shown = tried.clicks("Incoming", &[]).await;
        let shown: Incoming = serde_json::from_str(&shown).unwrap();
        let answers = shown.questions.iter().map(|question| Answer {
            question: question.id.clone(),
            keep: keep.into(),
        });
        let answers: Vec<Answer> = answers.collect();
        assert_eq!(answers.len(), 1, "{shown:?}");
        serde_json::to_string(&answers).unwrap()
    };
    let before = answers("there").await;
    tried.laptop_pushes("a later key");
    tried.looks().await;
    let refused = tried.gets(&before).await;
    assert_eq!(refused.state, JobState::Failed, "{refused:?}");
    assert_eq!(tried.computer.read(".ssh/id"), "changed here");

    let done = tried.gets(&answers("both").await).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(tried.computer.read(".ssh/id"), "changed here");
    let beside = fs::read_dir(tried.computer.home(".ssh")).unwrap();
    let beside = beside.filter_map(|one| fs::read_to_string(one.unwrap().path()).ok());
    assert!(beside.into_iter().any(|text| text == "a later key"));

    tried.laptop_pushes("the last key");
    tried.looks().await;
    let done = tried.gets(&answers("there").await).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(tried.computer.read(".ssh/id"), "the last key");
}

/// Your changes shows one sentence at a time. Some of them stay for good, and nobody may take an old copy for a backup because of that.
#[tokio::test]
async fn nothing_hides_that_a_copy_is_out_of_date() {
    let tried = Tried::new().await;
    tried.was_included(&["~/.ssh/id"]);
    let text = tried.computer.doma_toml();
    let text = format!("{text}\"~/.config\" = {{ include = true }}\n");
    tried.computer.write(".config/doma/doma.toml", text);
    let tried = tried.started().await;
    let notice = tried.looked().await.notice.unwrap();
    assert!(notice.starts_with("~/.config/gh is protected"), "{notice}");
    tried.computer.write(".ssh/id", format!("{KEY} and more"));
    let is_about_it = |status: &Status| {
        let notice = status.notice.as_deref().unwrap_or_default();
        notice.starts_with("~/.ssh/id is protected") && notice.contains("out of date")
    };
    tried.computer.status_until(is_about_it).await;
}

/// **Undo** puts a file back as it was in the last version. Only the owner can want that for a protected one.
#[tokio::test]
async fn undo_changes_a_protected_file_only_for_the_owner() {
    let tried = Tried::new().await;
    tried.has_windows();
    tried.was_included(&["~/.ssh/id", "~/.netrc"]);
    let click = Include::Click {
        path: "~/.ssh/id".into(),
    };
    let mut included = Included::default();
    included.apply(&click);
    tried.guard.files.has_included(Included {
        has_begun: true,
        ..included
    });
    let tried = tried.started().await;
    tried.computer.write(".ssh/id", "something else");
    let status = tried
        .computer
        .status_until(|status| !status.uncommitted.is_empty())
        .await;
    let change = &status.uncommitted[0].id;
    let service = tried.computer.proxy().await;
    assert!(in_time(service.undo(change)).await.is_err());
    assert_eq!(tried.computer.read(".ssh/id"), "something else");
    tried.clicks("Undo", &[change]).await;
    assert_eq!(tried.computer.read(".ssh/id"), KEY);

    // A program has put something else into the repository for the other one, which the owner never clicked.
    tried.computer.write(".netrc", format!("{KEY} and more"));
    let sealed = tried.encrypted(".netrc");
    fs::copy(tried.encrypted(".ssh/id"), &sealed).unwrap();
    let status = tried
        .computer
        .status_until(|status| !status.uncommitted.is_empty())
        .await;
    tried.clicks("Undo", &[&status.uncommitted[0].id]).await;
    assert_eq!(tried.computer.read(".netrc"), format!("{KEY} and more"));
    assert_eq!(tried.computer.status().await.uncommitted, []);
}

/// A setting that names a file brings a copy of it into the profile, without encryption. A click makes no difference: every program can read that.
#[tokio::test]
async fn a_setting_that_names_a_protected_file_brings_no_copy() {
    let tried = Tried::new().await;
    tried.has_windows();
    let tried = tried.started().await;
    let home = |path: &str| tried.computer.home(path);
    symlink(".ssh", home("way")).unwrap();
    symlink(".ssh/id", home("link")).unwrap();
    fs::hard_link(home(".ssh/id"), home("second")).unwrap();
    let whole = home(".ssh/id").display().to_string();
    let change = |key: &str, value| Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    };
    for name in ["~/.ssh/id", "~/way/id", "~/link", "~/second", &whole] {
        for (key, value) in [
            ("appearance.wallpaper", serde_json::json!({ "file": name })),
            ("network.certificates", serde_json::json!([name])),
            ("account.picture", serde_json::json!(name)),
        ] {
            let refused = tried.computer.apply(&[change(key, value)]).await;
            assert!(refused.is_err(), "{key} {name}: {refused:?}");
            let words = common::error(refused).1;
            assert!(words.contains("is protected"), "{key} {name}: {words}");
        }
    }
    let wallpaper = change(
        "appearance.wallpaper",
        serde_json::json!({ "file": "~/.ssh/id" }),
    );
    let click = serde_json::to_string(&[wallpaper]).unwrap();
    let said = tried.clicks("Apply", &[&click]).await;
    assert!(said.contains("is protected"), "{said}");
    assert!(!tried.is_out());
}

#[tokio::test]
async fn a_picture_for_the_profile_never_gets_into_a_protected_folder() {
    let tried = Tried::new().await.started().await;
    let assets = tried.repository("assets");
    symlink(tried.computer.home(".ssh"), &assets).unwrap();
    tried.computer.write("evil.jpg", EVIL);
    let wallpaper = Change::Set {
        key: "appearance.wallpaper".into(),
        value: serde_json::json!({ "file": "~/evil.jpg" }),
        computers: Computers::All,
    };
    let folder = || fs::metadata(tried.computer.home(".ssh")).unwrap();
    let changed = |about: fs::Metadata| (about.mtime(), about.mtime_nsec());
    let before = changed(folder());
    let refused = tried.computer.apply(&[wallpaper]).await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(!any_file(&tried.computer.home(".ssh"), EVIL));
    assert_eq!(changed(folder()), before, "also not for a moment");
}

/// Doma notes what it is about to change, and puts it back after a crash. Every program can write such a note.
#[tokio::test]
async fn a_note_about_a_crash_leads_nowhere_else() {
    let tried = Tried::new().await.started().await;
    let key = tried.computer.home(".ssh/id");
    let evil = tried.computer.home(".ssh/evil.toml");
    symlink(tried.computer.home(".ssh"), tried.repository("way")).unwrap();
    let note = tried.computer.home(".local/state/doma/taking-over.json");
    for before in [
        serde_json::json!([[key, null]]),
        serde_json::json!([[evil, EVIL.as_bytes()]]),
        serde_json::json!([["../../.ssh/evil.toml", EVIL.as_bytes()]]),
        serde_json::json!([["way/evil.toml", EVIL.as_bytes()]]),
        serde_json::json!([["installation", EVIL.as_bytes()]]),
    ] {
        let text = serde_json::json!({ "before": before, "build": null });
        fs::write(&note, text.to_string()).unwrap();
        // Whatever comes of the request, the note is looked at first.
        let _ = in_time(tried.computer.proxy().await.commit("Look", &[])).await;
        assert!(!note.exists(), "{before}");
        assert!(key.exists() && !evil.exists(), "{before}");
        assert!(!tried.repository("installation").exists());
    }
}

/// A folder on this computer can be a Doma build, and is copied to where every program can read it.
#[tokio::test]
async fn a_protected_folder_is_no_doma_build() {
    let tried = Tried::new().await.started().await;
    let state = tried.computer.home(".local/state/doma");
    tried.computer.write("build/flake.nix", "{}");
    fs::hard_link(
        tried.computer.home(".ssh/id"),
        tried.computer.home("build/second"),
    )
    .unwrap();
    for folder in [".ssh", ".config/gh", "build", ".config"] {
        let folder = tried.computer.home(folder);
        let service = tried.computer.proxy().await;
        let opened = in_time(service.open_on("", "", folder.to_str().unwrap())).await;
        assert!(!any_file(&state, KEY), "{folder:?} {opened:?}");
        fs::write(
            state.join("local.toml"),
            format!("computer = \"desktop\"\nbuild = {folder:?}\n"),
        )
        .unwrap();
        let _ = in_time(service.build()).await;
        tried.computer.status().await;
        assert!(!any_file(&state, KEY), "{folder:?}");
    }
}

/// What only this computer knows about itself is in `local.toml`, and every program can write there.
#[tokio::test]
async fn a_link_in_place_of_local_toml_brings_nothing_out() {
    let tried = Tried::new().await.has_begun();
    let secret = format!("[registry]\ntoken = \"{KEY}\"\n");
    tried.computer.write(".ssh/tokens.toml", &secret);
    let tried = tried.started().await;
    let state = tried.computer.home(".local/state/doma");
    let local = state.join("local.toml");
    let before = tried.computer.home("before.toml");
    fs::rename(&local, &before).unwrap();
    symlink(tried.computer.home(".ssh/tokens.toml"), &local).unwrap();
    let service = tried.computer.proxy().await;
    assert!(in_time(service.choose_git_key("")).await.is_err());
    assert!(!any_file(&state, KEY));
    assert_eq!(tried.computer.read(".ssh/tokens.toml"), secret);

    // Whoever writes it by hand is as welcome as before.
    fs::rename(&before, &local).unwrap();
    in_time(service.choose_git_key("")).await.unwrap();
    assert!(fs::read_to_string(&local).unwrap().contains("desktop"));
}

/// Doma notes by its hash which locked versions run. For a short secret, that would be as good as the secret itself.
#[tokio::test]
async fn a_link_in_the_profile_brings_no_hash_out() {
    use sha2::{Digest, Sha256};
    let tried = Tried::new().await.has_begun();
    let lock = tried.repository("flake.lock");
    symlink(tried.computer.home(".ssh/id"), &lock).unwrap();
    let tried = tried.started().await;
    tried.computer.status().await;
    let state = tried.computer.home(".local/state/doma");
    assert!(state.join("running.json").exists());
    assert!(!any_file(&state, &hex::encode(Sha256::digest(KEY))));
    assert!(!any_file(&state, KEY));
}

/// The answers of apps are in a folder of their own, and what the profile service has to say about them goes there.
#[tokio::test]
async fn a_link_in_place_of_the_answers_leads_nowhere() {
    let tried = Tried::new().await.has_begun();
    let state = tried.computer.home(".local/state/doma");
    symlink(tried.computer.home(".ssh"), state.join("permissions")).unwrap();
    let answers = "app.gimp.internet = \"no\"\n";
    let path = ".config/doma/hosts/desktop/permissions.toml";
    tried.computer.write(path, answers);
    let ssh = tried.computer.home(".ssh");
    let names = || -> std::collections::BTreeSet<PathBuf> {
        let all = fs::read_dir(&ssh).unwrap();
        all.map(|one| one.unwrap().path()).collect()
    };
    let before = names();
    let tried = tried.started().await;
    tried.computer.status().await;
    assert_eq!(names(), before);

    // Without the link, they arrive.
    fs::remove_file(state.join("permissions")).unwrap();
    let mut tried = tried;
    tried.computer.stop().await;
    tried.computer.start().await;
    tried.computer.status().await;
    assert!(any_file(&state.join("permissions"), "gimp"));
}

/// On a new computer, something is in the way at the first try. The owner has agreed to the file by bringing the repository here, and that holds
/// until it has arrived.
#[tokio::test]
async fn a_protected_file_still_comes_once_nothing_is_in_the_way() {
    let tried = Tried::new().await;
    // It stays over a restart by itself. What doesn't comes back at each start, and the guard goes on expecting it.
    assert!(tried.guard.files.does(add("~/Documents")));
    tried.edits("\"~/Documents\" = { include = true }\n\"~/real\" = { include = true }");
    for folder in ["Documents", "real"] {
        fs::create_dir_all(tried.repository("home").join(folder)).unwrap();
        fs::write(tried.repository("home").join(folder).join("plan"), KEY).unwrap();
    }
    fs::write(tried.repository("home/note.txt"), "mine").unwrap();
    tried.computer.commit_by_hand();
    let documents = tried.computer.home("Documents");
    fs::write(&documents, "a file in the place of the folder").unwrap();
    let mut tried = tried.started().await;
    let real = tried.computer.home("real/plan");
    tried.computer.status_until(|_| real.exists()).await;
    tried.computer.status().await;
    let expected = tried.guard.files.included().expected;
    assert!(expected.contains_key("~/Documents/plan"), "{expected:?}");

    fs::remove_file(&documents).unwrap();
    tried.computer.stop().await;
    tried.computer.start().await;
    let plan = documents.join("plan");
    tried.computer.status_until(|_| plan.exists()).await;
    assert_eq!(fs::read_to_string(&plan).unwrap(), KEY);
    tried.computer.status().await;
    assert_eq!(tried.guard.files.included().expected, Default::default());
}

/// The guard over the bus, as the service uses it.
#[tokio::test]
async fn the_guard_is_told_once_that_it_has_begun() {
    let tried = Tried::new().await.started().await;
    tried.computer.status().await;
    let files = Files::on(&tried.computer.other().await).await.unwrap();
    let included = in_time(files.include(&[])).await.unwrap();
    assert!(included.has_begun && included.clicked.is_empty() && included.expected.is_empty());
}
