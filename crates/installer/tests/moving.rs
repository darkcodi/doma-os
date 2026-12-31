//! A new computer with the owner's own things, from their repository (docs/TESTING.md, tests 20 and 28).

mod common;
#[path = "common/image.rs"]
mod image;

use common::Computer;
use doma_history::{Options, Repository};
use doma_installer::*;
use doma_secrets::{For, RecoveryKey, Secrets};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const TB: u64 = 1_000_204_886_016;

/// The owner's profile, on the two computers that they had before.
const OWN: &str = r#"schema = 1
name = "Ana's desktop"
build = "1.0"

[account]
name = "ana"
full-name = "Ana Lindqvist"

[system]
keyboard = "de"

[software]
apps = [
  "firefox",
]

[keep]
folders = [
  "~/Documents",
  "~/Pictures",
  "~/.config",
  "~/.local/share",
  "~/.local/state",
  "~/.ssh",
]

[files]
"~/notes.txt" = { include = true }
"~/.aws/credentials" = { include = true, encrypted = true }
"~/Documents/taxes.txt" = { include = true, encrypted = true }
"#;

const HARDWARE: &str = "platform = \"x86_64-linux\"\n\n[[disk]]\ndevice = \"/dev/disk/by-uuid/old\"\n\n[[display]]\nname = \"Old display\"\nx = 0\ny = 0\nwidth = 1920\nheight = 1080\nrefresh = 60000\n";

struct Old {
    folder: tempfile::TempDir,
    recovery: String,
}

impl Old {
    /// The home folder of the old laptop.
    fn new() -> Old {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home");
        let profile = home.join(".config/doma");
        image::put(&profile, "doma.toml", OWN);
        image::put(&profile, "flake.lock", image::LOCK);
        image::put(&profile, "hosts/thinkpad/hardware.toml", HARDWARE);
        image::put(&profile, "hosts/desktop/hardware.toml", HARDWARE);
        image::put(
            &profile,
            "hosts/desktop/doma.toml",
            "[software]\napps = [\n  \"blender\",\n]\n",
        );
        image::put(&profile, "home/notes.txt", "from the repository");
        image::put(&home, ".aws/credentials", "aws secret");
        image::put(&home, "Documents/taxes.txt", "2026");
        image::put(&home, ".local/state/doma/.keep", "");
        let recovery = RecoveryKey::generate();
        let secrets = Secrets::open(&profile, &home.join(".local/state/doma/key")).unwrap();
        secrets.set_up("thinkpad", &recovery).unwrap();
        secrets
            .encrypt_password("wifi-home", b"correct horse", &For::All)
            .unwrap();
        for file in ["~/.aws/credentials", "~/Documents/taxes.txt"] {
            secrets.encrypt_file(&home, file, &For::All).unwrap();
        }
        let options = Options {
            computer: Some("thinkpad".into()),
            ..Options::default()
        };
        let repository = Repository::open(&profile, options).unwrap();
        repository.commit("Start fresh", &[]).unwrap();
        Old {
            folder,
            recovery: recovery.words().to_string(),
        }
    }

    fn home(&self) -> PathBuf {
        self.folder.path().join("home")
    }

    fn profile(&self) -> PathBuf {
        self.home().join(".config/doma")
    }
}

struct New {
    computer: Computer,
    installer: Installer,
}

impl New {
    fn start(profile: &Path) -> New {
        let computer = Computer::new();
        computer.disk("sda", "Samsung SSD 860", TB);
        computer.started_from("sdb", 4 << 30, 64_000_000_000);
        image::make(&computer, profile, |_| {});
        let installer = Installer::new(computer.places.clone()).unwrap();
        installer.check_hardware(&Job::quiet()).unwrap();
        New {
            computer,
            installer,
        }
    }

    /// Started from a drive with somebody else's desktop.
    fn with_any_drive() -> New {
        let from = tempfile::tempdir().unwrap();
        image::shared(from.path());
        New::start(from.path())
    }

    fn order(&self, wanted: &Wanted, recovery: Option<&str>) -> Order {
        Order {
            wanted: wanted.clone(),
            account: Account {
                full_name: "x".into(),
                login: "ignored".into(),
                password: Secret::new("geheim"),
            },
            plan: self
                .installer
                .plan(&self.computer.find("sda"), true, &Job::quiet())
                .unwrap(),
            passphrase: Some(Secret::new("disk")),
            recovery_key: recovery.map(Secret::new),
            push: false,
            keys: None,
        }
    }

    fn install(&self, order: Order) -> Installed {
        self.installer
            .install(self.installer.confirm(order).unwrap(), &Job::quiet())
            .unwrap()
    }

    fn untouched(&self) -> bool {
        self.computer
            .fingerprint("sda")
            .0
            .iter()
            .all(|byte| *byte == common::PATTERN)
    }

    /// The home folder on the new disk, as it is in persistent storage.
    fn kept(&self, path: &str) -> PathBuf {
        self.computer.new_disk("persistent/home/ana").join(path)
    }

    /// The same, for what the first boot clears away or carries over.
    fn cleared(&self, path: &str) -> PathBuf {
        self.computer.new_disk("root/home/ana").join(path)
    }
}

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn known(name: &str) -> Which {
    Which::Known { name: name.into() }
}

/// Everything that the repository has: the setup, the files, the passwords and the history.
#[test]
fn everything_comes_back_from_the_repository() {
    let old = Old::new();
    let own = "of this computer";
    image::put(&old.profile(), "hosts/thinkpad/home/notes.txt", own);
    let old_key = read(old.home().join(".local/state/doma/key"));
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, known("thinkpad"));
    let Desktop::Repository { version, .. } = &wanted.desktop else {
        panic!("{wanted:?}");
    };
    let offer = new
        .installer
        .read_version(&address, version, &Job::quiet())
        .unwrap();
    assert_eq!(
        (offer.own, offer.login.as_deref(), offer.layouts.as_str()),
        (true, Some("ana"), "de")
    );
    assert!(offer.locked_secrets && offer.computers[1].changed.is_some());

    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    // The trial opens the passwords, too, although nobody knows yet whether this computer will be able to.
    let trial: serde_json::Value =
        serde_json::from_str(&new.computer.read("built-passwords/secrets.json")).unwrap();
    let passwords = serde_json::json!({"wifi-home": "wifi-home.age"});
    assert_eq!(trial["secrets"], passwords);
    let wrong = RecoveryKey::generate().words().to_string();
    let try_key = |key: &str| {
        let key = Secret::new(key);
        new.installer.try_recovery_key(&wanted, &key, &Job::quiet())
    };
    assert_eq!(try_key(&wrong).unwrap_err().kind, Kind::WrongSecret);
    try_key(&old.recovery).unwrap();
    assert!(new.untouched());
    let installed = new.install(new.order(&wanted, Some(&old.recovery)));
    assert!(!installed.locked);
    assert_eq!(installed.skipped, Vec::<String>::new());

    // The files. The one of this computer counts before the one for all of them.
    assert_eq!(read(new.cleared("notes.txt")), own);
    assert_eq!(read(new.kept("Documents/taxes.txt")), "2026");
    assert_eq!(read(new.cleared(".aws/credentials")), "aws secret");
    let list: serde_json::Value = serde_json::from_str(&read(
        new.computer.new_disk("persistent/doma/folders/ana.json"),
    ))
    .unwrap();
    assert_eq!(
        list["carried"],
        serde_json::json!(["~/.aws/credentials", "~/notes.txt"])
    );

    // What belongs to the old computer isn't here: its key and its display.
    assert_ne!(read(new.kept(".local/state/doma/key")), old_key);
    let hardware = read(new.kept(".config/doma/hosts/thinkpad/hardware.toml"));
    assert!(
        !hardware.contains("Old display") && !hardware.contains("by-uuid/old"),
        "{hardware}"
    );

    // The system knows the password of the Wi-Fi, and where its key will be. The password itself is nowhere to be read.
    let secrets = Secrets::open(
        &new.kept(".config/doma"),
        &new.kept(".local/state/doma/key"),
    )
    .unwrap();
    assert_eq!(
        *secrets.read_password("wifi-home").unwrap(),
        b"correct horse"
    );
    let list: serde_json::Value =
        serde_json::from_str(&new.computer.read("built-passwords/secrets.json")).unwrap();
    assert_eq!(
        list["identity"],
        "/persistent/home/ana/.local/state/doma/key"
    );
    assert_eq!(list["secrets"], passwords);
    let encrypted = fs::read(new.computer.path("built-passwords/wifi-home.age")).unwrap();
    assert!(!encrypted.windows(7).any(|window| window == b"correct"));
    // The key is on the new disk only.
    assert!(!new.computer.places.work.join("state").exists());

    // This computer pushes to where everything came from.
    let profile = doma_profile::Profile::load(&new.kept(".config/doma"), None).unwrap();
    let private = profile.setup(None).unwrap().git.private;
    assert_eq!(private.as_deref(), Some(&*address));

    let repository = Repository::open(&new.kept(".config/doma"), Options::default()).unwrap();
    let versions = repository.versions(0).unwrap().into_iter();
    let versions: Vec<String> = versions.map(|version| version.message).collect();
    assert_eq!(
        versions,
        ["Install Doma on thinkpad again", "Draw", "Start fresh"]
    );
    assert!(repository.uncommitted().unwrap().is_empty());
}

#[test]
fn without_the_recovery_key_doma_works_and_says_what_is_locked() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, known("thinkpad"));
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(new.order(&wanted, None));
    assert!(installed.locked);
    let secrets = Secrets::open(
        &new.kept(".config/doma"),
        &new.kept(".local/state/doma/key"),
    )
    .unwrap();
    assert!(secrets.read_file("~/.aws/credentials").is_err());
    // It asks nobody. The key opens them, as in Control Panel.
    assert!(secrets.access().unwrap() == doma_secrets::Access::NotAsked);
    let mut secrets = secrets;
    let key = RecoveryKey::parse(&old.recovery).unwrap();
    secrets.recover("thinkpad", &key).unwrap();
    assert_eq!(
        *secrets.read_file("~/.aws/credentials").unwrap(),
        b"aws secret"
    );
}

/// Nobody has the programs of these versions any more. So the setup comes back with the Doma of the drive, and nothing is compiled.
#[test]
fn a_setup_from_before_0_3_0_gets_the_doma_of_the_drive() {
    let old = Old::new();
    let toml = old.profile().join("doma.toml");
    fs::write(&toml, OWN.replace("\"1.0\"", "\"0.2.6\"")).unwrap();
    let theirs = image::LOCK.replace(&"1".repeat(40), &"6".repeat(40));
    fs::write(old.profile().join("flake.lock"), &theirs).unwrap();
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, known("thinkpad"));
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(new.order(&wanted, Some(&old.recovery)));
    assert_eq!(
        installed.notes,
        [
            "Your setup was made with Doma 0.2.6, which can't be downloaded any more. It has Doma 1.0 now."
        ]
    );
    let profile = new.kept(".config/doma");
    let setup = doma_profile::Profile::load(&profile, None).unwrap();
    let setup = setup.setup(Some("thinkpad")).unwrap();
    assert_eq!((&*setup.build, &*setup.name), ("1.0", "Ana's desktop"));
    assert_eq!(read(profile.join("flake.lock")), image::LOCK);
    // What the repository had is one version back.
    let repository = Repository::open(&profile, Options::default()).unwrap();
    assert!(repository.uncommitted().unwrap().is_empty());
}

/// Such as an image that somebody has made of a fork. Nobody has reviewed that one for this setup.
#[test]
fn a_setup_from_before_0_3_0_never_moves_to_a_fork() {
    let old = Old::new();
    let toml = old.profile().join("doma.toml");
    fs::write(&toml, OWN.replace("\"1.0\"", "\"0.2.6\"")).unwrap();
    let address = host(&old);
    let from = tempfile::tempdir().unwrap();
    image::shared(from.path());
    let fork = image::SHARED.replace("\"1.0\"", "\"https://github.com/mira/doma\"");
    fs::write(from.path().join("doma.toml"), fork).unwrap();
    let new = New::start(from.path());
    let wanted = from_repository(&new, &address, known("thinkpad"));
    let error = new.installer.verify(&wanted, &Job::quiet()).unwrap_err();
    assert_eq!(error.kind, Kind::Refused);
    assert!(error.message.contains("Doma 0.2.6"), "{error:?}");
    assert!(new.untouched());
}

/// The owner's repository on a Git host, with one more version in it.
fn host(old: &Old) -> String {
    let bare = old.folder.path().join("host.git");
    let run = |arguments: &[&str]| {
        let status = std::process::Command::new("git")
            .args(arguments)
            .status()
            .unwrap();
        assert!(status.success());
    };
    run(&[
        "init",
        "--quiet",
        "--bare",
        "--initial-branch=main",
        bare.to_str().unwrap(),
    ]);
    let options = Options {
        computer: Some("desktop".into()),
        ..Options::default()
    };
    let repository = Repository::open(&old.profile(), options).unwrap();
    let toml = read(old.profile().join("doma.toml"))
        .replace("\"firefox\",", "\"firefox\",\n  \"inkscape\",");
    fs::write(old.profile().join("doma.toml"), toml).unwrap();
    repository.commit("Draw", &[]).unwrap();
    let address = bare.to_str().unwrap().to_owned();
    repository
        .push(&address, &doma_history::Cancel::new())
        .unwrap();
    address
}

#[test]
fn from_the_owners_repository() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let key = new.installer.git_key(&Job::quiet()).unwrap();
    assert!(
        key.starts_with("ssh-ed25519 ") && key.ends_with("doma@lenovo-thinkpad-t460s"),
        "{key}"
    );
    assert_eq!(
        new.installer.git_key(&Job::quiet()).unwrap(),
        key,
        "one key for the whole installation"
    );

    assert!(
        new.installer
            .read_version(&address, "abcdef1", &Job::quiet())
            .is_err(),
        "not read yet"
    );
    let versions = new.installer.versions(&address, &Job::quiet()).unwrap();
    assert_eq!(
        versions
            .iter()
            .map(|v| v.message.as_str())
            .collect::<Vec<_>>(),
        ["Draw", "Start fresh"]
    );
    let newest = new
        .installer
        .read_version(&address, &versions[0].id, &Job::quiet())
        .unwrap();
    assert_eq!((newest.own, newest.apps.len()), (true, 2));
    for bad in ["--exec=x", "HEAD", "main; id", ""] {
        assert!(
            new.installer
                .read_version(&address, bad, &Job::quiet())
                .is_err(),
            "{bad}"
        );
    }

    let wanted = Wanted {
        keyboard: None,
        time_zone: "Asia/Tokyo".into(),
        desktop: Desktop::Repository {
            address: address.clone(),
            version: versions[0].id.clone(),
        },
        which: known("thinkpad"),
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    // Downloads go to the free space of the drive, and not into memory.
    assert!(
        new.computer
            .calls()
            .iter()
            .any(|call| call.contains("--store local?root="))
    );
    assert!(new.untouched());
    let installed = new.install(Order {
        push: true,
        keys: None,
        ..new.order(&wanted, None)
    });
    assert!(installed.locked);
    assert_eq!(installed.notes, Vec::<String>::new());

    // It has the place of the one before, and nobody new is in the setup.
    assert_eq!(
        doma_profile::Profile::load(&new.kept(".config/doma"), None)
            .unwrap()
            .computers(),
        ["desktop", "thinkpad"]
    );
    let profile = doma_profile::Profile::load(&new.kept(".config/doma"), None).unwrap();
    assert_eq!(
        profile.setup(Some("thinkpad")).unwrap().system.time_zone,
        "Asia/Tokyo"
    );
    assert_eq!(
        profile.setup(Some("desktop")).unwrap().system.time_zone,
        newest
            .computers
            .iter()
            .find(|c| c.name == "desktop")
            .unwrap()
            .time_zone
    );
    let apps = |computer| profile.setup(Some(computer)).unwrap().software.apps;
    assert_eq!(apps("thinkpad"), ["firefox", "inkscape"]);
    assert_eq!(apps("desktop"), ["blender", "firefox", "inkscape"]);
    // The Git host knows this key by now, so it stays the one.
    assert_eq!(read(new.kept(".ssh/doma_ed25519.pub")).trim(), key);
    assert_eq!(
        fs::metadata(new.kept(".ssh/doma_ed25519"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    // A setup that holds several computers from before goes on: the other one sees the new version.
    let options = Options {
        computer: Some("desktop".into()),
        ..Options::default()
    };
    let repository = Repository::open(&old.profile(), options).unwrap();
    let from = repository
        .look(&address, &doma_history::Cancel::new())
        .unwrap();
    assert_eq!(
        (from[0].computer.as_str(), from[0].versions),
        ("thinkpad", 1)
    );
}

#[test]
fn an_earlier_version_of_the_repository() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let versions = new.installer.versions(&address, &Job::quiet()).unwrap();
    let earlier = new
        .installer
        .read_version(&address, &versions[1].id, &Job::quiet())
        .unwrap();
    assert_eq!(earlier.apps.len(), 1);
    let wanted = Wanted {
        keyboard: None,
        time_zone: "UTC".into(),
        desktop: Desktop::Repository {
            address,
            version: versions[1].id.clone(),
        },
        which: known("desktop"),
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(Order {
        push: true,
        keys: None,
        ..new.order(&wanted, Some(&old.recovery))
    });
    // It can't push over the newer version, and says so. Everything else is done.
    assert_eq!(installed.notes.len(), 1);
    assert!(installed.notes[0].contains("newer versions"));
    let setup: serde_json::Value =
        serde_json::from_str(&new.computer.read("built-setup.json")).unwrap();
    assert_eq!(
        setup["software"]["apps"],
        serde_json::json!(["blender", "firefox"])
    );
}

#[test]
fn a_repository_that_isnt_there() {
    let new = New::with_any_drive();
    let error = new
        .installer
        .versions("/nowhere/at/all.git", &Job::quiet())
        .unwrap_err();
    assert_eq!(error.kind, Kind::UnknownKey, "{error}");
    assert!(
        new.installer
            .versions("ext::sh -c id", &Job::quiet())
            .is_err()
    );
    let job = Job::quiet();
    job.stop();
    assert!(new.installer.versions("/nowhere/at/all.git", &job).is_err());
}

#[test]
fn a_wrong_recovery_key_is_noticed_while_the_disk_is_whole() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, known("thinkpad"));
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    // One that nobody has tried before, because the app didn't ask for it.
    let other = RecoveryKey::generate().words().to_string();
    let confirmed = new
        .installer
        .confirm(new.order(&wanted, Some(&other)))
        .unwrap();
    let error = new.installer.install(confirmed, &Job::quiet()).unwrap_err();
    assert_eq!(error.kind, Kind::WrongSecret);
    assert!(new.untouched());
}

fn from_repository(new: &New, address: &str, which: Which) -> Wanted {
    let versions = new.installer.versions(address, &Job::quiet()).unwrap();
    Wanted {
        keyboard: None,
        time_zone: "UTC".into(),
        desktop: Desktop::Repository {
            address: address.into(),
            version: versions[0].id.clone(),
        },
        which,
    }
}

/// Every attempt makes a new key, and only the last one belongs into the repository. From then on, the computer whose place was
/// taken can't push: Git refuses that, and nothing of the new one is lost.
#[test]
fn only_an_installation_that_worked_is_pushed() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, known("thinkpad"));
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let order = || Order {
        push: true,
        keys: None,
        ..new.order(&wanted, None)
    };
    new.computer.fail("nixos-install", "I/O error");
    let confirmed = new.installer.confirm(order()).unwrap();
    assert!(new.installer.install(confirmed, &Job::quiet()).is_err());
    let there = || new.installer.versions(&address, &Job::quiet()).unwrap();
    assert_eq!(there().len(), 2);

    new.computer.repair("nixos-install");
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(order());
    assert_eq!(installed.notes, Vec::<String>::new());
    assert_eq!(there()[0].message, "Install Doma on thinkpad again");

    // The old laptop still runs.
    fs::write(
        old.profile().join("doma.toml"),
        OWN.replace("Ana's desktop", "Old"),
    )
    .unwrap();
    let options = Options {
        computer: Some("thinkpad".into()),
        ..Options::default()
    };
    let repository = Repository::open(&old.profile(), options).unwrap();
    repository.commit("From the old laptop", &[]).unwrap();
    let pushed = repository
        .push(&address, &doma_history::Cancel::new())
        .unwrap();
    assert!(matches!(pushed, doma_history::Pushed::NeedsChanges));
    assert_eq!(there()[0].message, "Install Doma on thinkpad again");
}

/// By then, everything is on the disk.
#[test]
fn stopping_while_it_is_pushed_only_leaves_that_out() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, known("thinkpad"));
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let order = Order {
        push: true,
        keys: None,
        ..new.order(&wanted, None)
    };
    let job = common::stop_when(
        |report| matches!(report, Report::Progress(p) if p.text == "Putting this computer into your repository"),
    );
    let confirmed = new.installer.confirm(order).unwrap();
    let installed = new.installer.install(confirmed, &job).unwrap();
    assert!(
        installed.notes[0].contains("Push after the restart"),
        "{:?}",
        installed.notes
    );
    assert_eq!(
        new.computer.calls().last().unwrap(),
        "cryptsetup close doma"
    );
    let versions = new.installer.versions(&address, &Job::quiet()).unwrap();
    assert_eq!(versions.len(), 2);
}

/// The whole system is put together on the drive, also the parts that the drive has already.
#[test]
fn room_for_a_system_from_the_repository() {
    let old = Old::new();
    let address = host(&old);
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let computer = Computer::new();
    computer.disk("sda", "Samsung SSD 860", TB);
    // 9 GB behind the image.
    computer.started_from("sdb", 7 << 30, 16_499_999_744);
    let start = |system_bytes| {
        image::make(&computer, &shared, |manifest| {
            manifest.system_bytes = system_bytes
        });
        let installer = Installer::new(computer.places.clone()).unwrap();
        installer.check_hardware(&Job::quiet()).unwrap();
        let versions = installer.versions(&address, &Job::quiet()).unwrap();
        let desktop = Desktop::Repository {
            address: address.clone(),
            version: versions[0].id.clone(),
        };
        let which = known("thinkpad");
        installer.verify(
            &Wanted {
                keyboard: None,
                time_zone: "UTC".into(),
                desktop,
                which,
            },
            &Job::quiet(),
        )
    };
    let error = start(20_000_000_000).unwrap_err();
    assert_eq!(error.fix, "Write the image to a larger drive.");
    assert!(
        !computer
            .calls()
            .iter()
            .any(|call| call.starts_with("losetup"))
    );
    start(5_000_000_000).unwrap();
    // It was only a guess, and the owner's desktop can be larger.
    computer.fail("nix", "error: writing to file: No space left on device");
    let error = start(5_000_000_000).unwrap_err();
    assert_eq!(error.fix, "Write the image to a larger drive.");
}

#[test]
fn recovery_and_a_fresh_install_in_one_repository_are_independent() {
    let old = Old::new();
    let root = old.folder.path().join("combined");
    let laptop = root.join("hosts/thinkpad");
    let desktop = root.join("hosts/desktop");
    for (name, folder) in [("thinkpad", &laptop), ("desktop", &desktop)] {
        let id = doma_profile::new_installation().unwrap();
        image::put(folder, "installation", format!("{id}\n"));
        image::put(folder, "hardware.toml", HARDWARE);
        image::put(folder, "flake.lock", image::LOCK);
        if name == "thinkpad" {
            for part in ["doma.toml", "home", "secrets"] {
                fs::rename(old.profile().join(part), folder.join(part)).unwrap();
            }
        } else {
            image::put(
                folder,
                "doma.toml",
                "schema = 1\nname = \"Desk\"\nbuild = \"1.0\"\n[account]\nname = \"other\"\n",
            );
        }
        let repo = Repository::open(
            folder,
            Options {
                computer: Some(name.into()),
                ..Options::default()
            },
        )
        .unwrap();
        repo.commit("Install", &[]).unwrap();
    }
    let address = root.to_str().unwrap();
    for which in [
        known("thinkpad"),
        Which::New {
            name: "tablet".into(),
            without: vec![],
        },
    ] {
        let new = New::with_any_drive();
        let recovery = matches!(which, Which::Known { .. }).then_some(old.recovery.as_str());
        let wanted = from_repository(&new, address, which);
        let Desktop::Repository { version, .. } = &wanted.desktop else {
            unreachable!()
        };
        let offer = new
            .installer
            .read_version(address, version, &Job::quiet())
            .unwrap();
        assert_eq!(offer.computers.len(), 2);
        assert!(!offer.computers[0].locked_secrets);
        assert!(offer.computers[1].locked_secrets);
        assert_eq!(offer.computers[1].login.as_deref(), Some("ana"));
        new.installer.verify(&wanted, &Job::quiet()).unwrap();
        if let Some(key) = recovery {
            new.installer
                .try_recovery_key(&wanted, &Secret::new(key), &Job::quiet())
                .unwrap();
        }
        let mut order = new.order(&wanted, recovery);
        order.account.login = "ana".into();
        let installed = new.install(order);
        assert!(installed.notes.is_empty(), "{:?}", installed.notes);
        let repo = new.kept(".config/doma");
        let selected =
            doma_profile::local_profile(&repo, &new.kept(".local/state/doma/local.toml")).unwrap();
        assert_eq!(selected, repo.join("hosts").join(wanted.which.name()));
        assert_eq!(
            read(repo.join("hosts/desktop/doma.toml")),
            read(desktop.join("doma.toml"))
        );
        assert_eq!(read(repo.join("hosts/desktop/hardware.toml")), HARDWARE);
        assert!(!repo.join("doma.toml").exists());
        assert_eq!(new.cleared(".aws/credentials").exists(), recovery.is_some());
        if recovery.is_none() {
            assert_eq!(
                read(repo.join("hosts/thinkpad/installation")),
                read(laptop.join("installation"))
            );
        }
    }
}

#[test]
fn a_repository_without_named_computers_keeps_its_original_layout() {
    let old = Old::new();
    let root = old.profile();
    fs::remove_dir_all(root.join("hosts")).unwrap();
    Repository::open(&root, Options::default())
        .unwrap()
        .commit("No named computers", &[])
        .unwrap();
    let new = New::with_any_drive();
    let wanted = from_repository(
        &new,
        root.to_str().unwrap(),
        Which::New {
            name: "thinkpad".into(),
            without: vec![],
        },
    );
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let mut order = new.order(&wanted, Some(&old.recovery));
    order.account.login = "ana".into();
    let installed = new.install(order);
    assert!(installed.notes.is_empty(), "{:?}", installed.notes);
    let profile = new.kept(".config/doma");
    assert_eq!(
        doma_profile::local_profile(&profile, &new.kept(".local/state/doma/local.toml")).unwrap(),
        profile
    );
    assert!(profile.join("doma.toml").is_file());
    assert!(profile.join("hosts/thinkpad/hardware.toml").is_file());
    assert!(!profile.join("hosts/thinkpad/installation").exists());
    assert!(!profile.join("hosts/thinkpad/doma.toml").exists());
    assert_eq!(read(new.cleared(".aws/credentials")), "aws secret");
}

/// Every computer is lost, and with them the password of the Git host, which was in Doma Keys. There is the paper with the 24 words, and the
/// Git host knows the key that follows from them.
#[test]
fn the_paper_alone_brings_everything_back() {
    use doma_vault::{Entry, Files, InMemory, Stamp, Vault};
    use std::sync::Arc;
    let find = |name: &str| {
        let folders = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&folders)
            .map(|folder| folder.join(name))
            .find(|path| path.exists())
    };
    let Some(sshd) = find("sshd") else {
        eprintln!("there is no sshd here, so this test shows nothing");
        return;
    };
    let old = Old::new();
    let folder = host(&old);
    let words = RecoveryKey::parse(&old.recovery).unwrap();
    let quiet = doma_history::Cancel::new();

    // What the old computer had in Doma Keys.
    let place = old.folder.path().join("vault");
    let mut vault = Vault::begin(&place, Arc::<InMemory>::default(), "thinkpad").unwrap();
    vault.set_words(&words, 1).unwrap();
    let at = Stamp {
        time: 1_767_000_000_000,
        by: "thinkpad".into(),
    };
    let mut github = Entry::new("login", at.clone());
    github.set("title", Some("GitHub"), at.clone());
    github.set("password", Some("of the Git host"), at);
    vault.add(github).unwrap();
    let repository = Repository::open(&old.profile(), Options::default()).unwrap();
    let there = repository.get_sealed(&folder, &quiet).unwrap();
    let set = vault.to_send(&Files::new(), 1_767_000_000_000);
    let sent = repository.send_sealed(&folder, &there, &set.unwrap().unwrap(), false, &quiet);
    assert_eq!(sent.unwrap(), doma_history::SealedSent::Done);

    // The Git host lets in nobody but the key of the paper, and only for reading.
    let new = New::with_any_drive();
    let server = old.folder.path().join("server");
    fs::create_dir(&server).unwrap();
    let made = std::process::Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(server.join("host"))
        .status();
    assert!(made.unwrap().success());
    let git = find("git").unwrap();
    let allowed = format!(
        "restrict,command=\"{} upload-pack '{folder}'\" {}\n",
        git.display(),
        words.git_key().public()
    );
    fs::write(server.join("allowed"), allowed).unwrap();
    let config = format!(
        "HostKey {0}/host\nAuthorizedKeysFile {0}/allowed\nStrictModes no\nUsePAM no\nPidFile none\n\
         PasswordAuthentication no\nKbdInteractiveAuthentication no\n",
        server.display()
    );
    fs::write(server.join("config"), config).unwrap();
    let programs = new.computer.places.programs.clone().unwrap();
    let ssh = programs.join("ssh");
    let _ = fs::remove_file(&ssh);
    let proxy = format!("{} -i -f {}/config", sshd.display(), server.display());
    let script = format!(
        "#!/bin/sh\nexec {} -F /dev/null -o 'ProxyCommand={proxy}' \"$@\"\n",
        find("ssh").unwrap().display()
    );
    fs::write(&ssh, script).unwrap();
    fs::set_permissions(&ssh, PermissionsExt::from_mode(0o755)).unwrap();
    let user = std::env::var("USER").unwrap_or_else(|_| "nobody".into());
    let address = format!("ssh://{user}@host.test{folder}");

    let paper = Secret::new(&old.recovery);
    new.installer.git_key(&Job::quiet()).unwrap();
    let without = new.installer.versions(&address, &Job::quiet());
    assert_eq!(without.unwrap_err().kind, Kind::UnknownKey);
    // Words of another paper open nothing here, and nothing of them stays.
    let other = Secret::new(RecoveryKey::generate().words().as_str());
    let other = new
        .installer
        .versions_with(&address, Some(&other), &Job::quiet());
    assert_eq!(other.unwrap_err().kind, Kind::UnknownKey);
    let versions = new
        .installer
        .versions_with(&address, Some(&paper), &Job::quiet());
    let versions = versions.unwrap();
    assert!(!new.computer.places.work.join("paper-key").exists());
    let found = new.installer.keys(&paper, &Job::quiet()).unwrap().unwrap();
    assert_eq!((found.entries, found.by.as_str()), (1, "thinkpad"));
    assert_eq!(found.computers, ["thinkpad"]);
    assert!(found.is_vouched && found.at.unwrap().starts_with("2025-12-29"));

    let wanted = Wanted {
        keyboard: None,
        time_zone: "UTC".into(),
        desktop: Desktop::Repository {
            address: address.clone(),
            version: versions[0].id.clone(),
        },
        which: known("thinkpad"),
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(Order {
        keys: Some(paper),
        ..new.order(&wanted, Some(&old.recovery))
    });
    assert!(!installed.locked);
    assert!(
        installed.notes[0].contains("after the first sign-in"),
        "{installed:?}"
    );

    // For the first sign-in, with the password of the account.
    let state = new.computer.new_disk("persistent/system/var/lib/doma-keys");
    let arrival = state.join("arrive");
    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&state), mode(&arrival)), (0o700, 0o600));
    let arrival = fs::read(arrival).unwrap();
    let has = |text: &str| {
        arrival
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    assert!(!has("GitHub") && !has("of the Git host"));
    let place = new.computer.places.work.join("first sign-in");
    let mut keys = Vault::begin(&place, Arc::<InMemory>::default(), "thinkpad").unwrap();
    assert!(keys.unpack(&arrival, b"another", 2).is_err());
    keys.unpack(&arrival, b"geheim", 2).unwrap();
    let (_, github) = keys.entries().next().unwrap();
    assert_eq!(github.get("password"), Some("of the Git host"));
    // The words themselves are nowhere on the new disk, and neither is what is in there.
    let mut folders = vec![new.computer.new_disk("")];
    while let Some(folder) = folders.pop() {
        for file in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = file.path();
            let Ok(kind) = file.file_type() else { continue };
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let bytes = fs::read(&path).unwrap_or_default();
                for secret in ["of the Git host", &old.recovery] {
                    let mut parts = bytes.windows(secret.len());
                    assert!(
                        !parts.any(|part| part == secret.as_bytes()),
                        "{}",
                        path.display()
                    );
                }
            }
        }
    }
}
