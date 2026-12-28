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
    assert_eq!(installed.code, None);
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
fn without_the_recovery_key_doma_works_and_shows_a_code() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, laptop());
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(new.order(&wanted, None));
    let code = installed.code.unwrap();
    assert_eq!(code.chars().filter(char::is_ascii_digit).count(), 12);
    let secrets = Secrets::open(
        &new.kept(".config/doma"),
        &new.kept(".local/state/doma/key"),
    )
    .unwrap();
    assert!(secrets.read_file("~/.aws/credentials").is_err());
    let asks = matches!(secrets.access().unwrap(), doma_secrets::Access::Asking { code: shown, .. } if shown == code);
    assert!(asks);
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
        desktop: Desktop::Repository {
            address: address.clone(),
            version: versions[0].id.clone(),
        },
        which: Which::New {
            name: "laptop".into(),
            without: vec!["firefox".into()],
        },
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
        ..new.order(&wanted, None)
    });
    assert!(installed.code.is_some());
    assert_eq!(installed.notes, Vec::<String>::new());

    // The others keep the app that was unticked here.
    let profile = doma_profile::Profile::load(&new.kept(".config/doma"), None).unwrap();
    let apps = |computer| profile.setup(Some(computer)).unwrap().software.apps;
    assert_eq!(apps("laptop"), ["inkscape"]);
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

    // The other computer sees who asks to be let in.
    let options = Options {
        computer: Some("desktop".into()),
        ..Options::default()
    };
    let repository = Repository::open(&old.profile(), options).unwrap();
    let from = repository
        .look(&address, &doma_history::Cancel::new())
        .unwrap();
    assert_eq!((from[0].computer.as_str(), from[0].versions), ("laptop", 1));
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
        desktop: Desktop::Repository {
            address,
            version: versions[1].id.clone(),
        },
        which: known("desktop"),
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(Order {
        push: true,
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
        desktop: Desktop::Repository {
            address: address.into(),
            version: versions[0].id.clone(),
        },
        which,
    }
}

fn laptop() -> Which {
    Which::New {
        name: "laptop".into(),
        without: vec![],
    }
}

/// Every attempt makes a new key. The other computers must not be asked to let one in that is gone.
#[test]
fn only_an_installation_that_worked_is_pushed() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, laptop());
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let order = || Order {
        push: true,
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
    assert_eq!(there()[0].message, "Add laptop");

    // Both screens show the same code.
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(old.profile())
        .args(["pull", "--quiet", &address, "main"])
        .status()
        .unwrap();
    assert!(status.success());
    let key = old.home().join(".local/state/doma/key");
    let asking = Secrets::open(&old.profile(), &key)
        .unwrap()
        .asking()
        .unwrap();
    assert_eq!(asking.len(), 1);
    assert_eq!(Some(&asking[0].code), installed.code.as_ref());
}

/// By then, everything is on the disk.
#[test]
fn stopping_while_the_others_are_told_only_leaves_that_out() {
    let old = Old::new();
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, laptop());
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let order = Order {
        push: true,
        ..new.order(&wanted, None)
    };
    let job = common::stop_when(
        |report| matches!(report, Report::Progress(p) if p.text == "Telling your other computers"),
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

#[test]
fn a_new_computer_where_each_has_a_login_name_of_its_own() {
    let old = Old::new();
    let toml = OWN.replace("name = \"ana\"\n", "");
    image::put(&old.profile(), "doma.toml", toml);
    for (computer, login) in [("thinkpad", "ana"), ("desktop", "al")] {
        let path = format!("hosts/{computer}/doma.toml");
        image::put(
            &old.profile(),
            &path,
            format!("[account]\nname = \"{login}\"\n"),
        );
    }
    let address = host(&old);
    let new = New::with_any_drive();
    let wanted = from_repository(&new, &address, laptop());
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let mut order = new.order(&wanted, None);
    order.account.login = "ana-l".into();
    new.install(order);
    let folder = new.computer.new_disk("persistent/home/ana-l/.config/doma");
    let profile = doma_profile::Profile::load(&folder, None).unwrap();
    let account = |computer| profile.setup(Some(computer)).unwrap().account.unwrap();
    let laptop = account("laptop");
    assert_eq!(
        (laptop.name.as_str(), account("desktop").name.as_str()),
        ("ana-l", "al")
    );
    assert_eq!(laptop.full_name.as_deref(), Some("Ana Lindqvist"));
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
