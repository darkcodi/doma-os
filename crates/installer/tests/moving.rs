//! A new computer with the owner's own things: from an image with all files in it (docs/TESTING.md, tests 20 and 28), and
//! from the owner's repository.

mod common;
#[path = "common/image.rs"]
mod image;

use common::Computer;
use doma_history::{Options, Repository};
use doma_installer::*;
use doma_secrets::{For, RecoveryKey, Secrets};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

const TB: u64 = 1_000_204_886_016;
const FILES: &str = "lighthouse keeper paints blue";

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
    fn start(profile: &Path, home: Option<(&Path, Option<&str>)>) -> New {
        let computer = Computer::new();
        computer.disk("sda", "Samsung SSD 860", TB);
        computer.started_from("sdb", 4 << 30, 64_000_000_000);
        image::make(&computer, profile, home, |_| {});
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
        New::start(from.path(), None)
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
            files: Files::Take,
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

#[test]
fn everything_comes_along() {
    let old = Old::new();
    let home = old.home();
    image::put(&home, "Pictures/2024/beach.jpg", vec![9; 300_000]);
    image::put(&home, ".ssh/id_ed25519", "the owner's own key");
    fs::set_permissions(
        home.join(".ssh/id_ed25519"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    fs::set_permissions(home.join(".ssh"), fs::Permissions::from_mode(0o700)).unwrap();
    image::put(&home, ".local/share/mail/session", "signed in");
    image::put(&home, ".cache/junk", "added all the same");
    image::put(&home, "Pictures/film/.git/config", "[core]\n");
    image::put(&home, ".local/state/doma/windows", "old places");
    symlink("Pictures/2024", home.join("newest")).unwrap();
    let old_key = read(home.join(".local/state/doma/key"));
    // A change that the owner hasn't committed.
    let toml =
        read(old.profile().join("doma.toml")).replace("\"firefox\",", "\"firefox\",\n  \"gimp\",");
    fs::write(old.profile().join("doma.toml"), toml).unwrap();

    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let new = New::start(&shared, Some((&home, Some(FILES))));

    // Before the passphrase, nobody can even tell that there is a profile in it.
    let drive = new.installer.read_drive(&Job::quiet()).unwrap();
    assert!(drive.files.unwrap().encrypted && !drive.offer.own);
    let bundle = fs::read(new.computer.places.drive.join("doma/desktop.doma")).unwrap();
    for secret in [&b"beach.jpg"[..], b"the owner's own key", b"signed in"] {
        assert!(!bundle.windows(secret.len()).any(|window| window == secret));
    }
    for wrong in [None, Some("lighthouse")] {
        let wrong = wrong.map(Secret::new);
        let error = new
            .installer
            .open_files(wrong.as_ref(), &Job::quiet())
            .unwrap_err();
        assert_eq!(error.kind, Kind::WrongSecret);
    }
    // Not opened yet, and not left out either.
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: Which::New {
            name: "x".into(),
            without: vec![],
        },
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let error = new.installer.confirm(new.order(&wanted, None)).unwrap_err();
    assert!(error.message.contains("haven't been opened"), "{error}");

    let opened = new
        .installer
        .open_files(Some(&Secret::new(FILES)), &Job::quiet())
        .unwrap();
    assert!(opened.count > 10 && opened.bytes > 300_000);
    assert!(new.untouched());
    // What was verified was somebody else's view of it.
    assert!(new.installer.confirm(new.order(&wanted, None)).is_err());

    // Now there are computers to choose from.
    let offer = new.installer.read_drive(&Job::quiet()).unwrap().offer;
    assert_eq!(
        (offer.own, offer.login.as_deref(), offer.layouts.as_str()),
        (true, Some("ana"), "de")
    );
    assert!(offer.locked_secrets);
    assert_eq!(
        offer
            .computers
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["desktop", "thinkpad"]
    );
    assert_eq!(
        offer.computers[0].apps.len(),
        3,
        "{:?}",
        offer.computers[0].apps
    );
    assert!(offer.computers[1].changed.is_some());

    // The new laptop takes the old one's place.
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: known("thinkpad"),
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    // The trial opens the passwords, too, although nobody knows yet whether this computer will be able to.
    let trial: serde_json::Value =
        serde_json::from_str(&new.computer.read("built-passwords/secrets.json")).unwrap();
    assert_eq!(
        trial["secrets"],
        serde_json::json!({"wifi-home": "wifi-home.age"})
    );
    let error = new.installer.try_recovery_key(
        &wanted,
        &Secret::new(RecoveryKey::generate().words().as_str()),
        &Job::quiet(),
    );
    assert_eq!(error.unwrap_err().kind, Kind::WrongSecret);
    new.installer
        .try_recovery_key(&wanted, &Secret::new(&*old.recovery), &Job::quiet())
        .unwrap();
    assert!(new.untouched());
    let installed = new.install(new.order(&wanted, Some(&old.recovery)));

    // Files, keys and sign-ins, with their rights.
    assert_eq!(
        fs::read(new.kept("Pictures/2024/beach.jpg")).unwrap().len(),
        300_000
    );
    assert_eq!(read(new.kept("Pictures/film/.git/config")), "[core]\n");
    assert_eq!(read(new.kept(".ssh/id_ed25519")), "the owner's own key");
    assert_eq!(
        fs::metadata(new.kept(".ssh/id_ed25519"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(new.kept(".ssh")).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(read(new.kept(".local/share/mail/session")), "signed in");
    // What isn't kept is there until the first restart, and the owner is told.
    assert_eq!(installed.temporary, ["~/.cache", "~/newest"]);
    assert_eq!(installed.skipped, Vec::<String>::new());
    assert_eq!(read(new.cleared(".cache/junk")), "added all the same");
    assert_eq!(
        fs::read_link(new.cleared("newest")).unwrap(),
        Path::new("Pictures/2024")
    );

    // What belongs to the old computer isn't here: its key, its windows, its display.
    assert_ne!(read(new.kept(".local/state/doma/key")), old_key);
    assert!(!new.kept(".local/state/doma/windows").exists());
    let hardware = read(new.kept(".config/doma/hosts/thinkpad/hardware.toml"));
    assert!(
        !hardware.contains("Old display") && !hardware.contains("by-uuid/old"),
        "{hardware}"
    );
    assert!(read(new.kept(".config/doma/hosts/desktop/hardware.toml")).contains("Old display"));

    // The secrets are open, and the entries are what they were.
    assert_eq!(installed.code, None);
    let secrets = Secrets::open(
        &new.kept(".config/doma"),
        &new.kept(".local/state/doma/key"),
    )
    .unwrap();
    assert_eq!(
        *secrets.read_file("~/.aws/credentials").unwrap(),
        b"aws secret"
    );
    assert_eq!(read(new.kept("Documents/taxes.txt")), "2026");
    let toml = read(new.kept(".config/doma/doma.toml"));
    assert!(toml.contains("\"~/.aws/credentials\" = { include = true, encrypted = true }"));

    // The system knows the password of the Wi-Fi, and where its key will be. The password itself is nowhere to be read.
    let list: serde_json::Value =
        serde_json::from_str(&new.computer.read("built-passwords/secrets.json")).unwrap();
    assert_eq!(
        list["identity"],
        "/persistent/home/ana/.local/state/doma/key"
    );
    assert_eq!(
        list["secrets"],
        serde_json::json!({"wifi-home": "wifi-home.age"})
    );
    let encrypted = fs::read(new.computer.path("built-passwords/wifi-home.age")).unwrap();
    assert!(!encrypted.windows(7).any(|window| window == b"correct"));
    assert_eq!(
        *secrets.read_password("wifi-home").unwrap(),
        b"correct horse"
    );
    // The key is on the new disk only.
    assert!(!new.computer.places.work.join("state").exists());

    // The history is there. The installation is one version, and the owner's own change is still uncommitted.
    let options = Options {
        computer: Some("thinkpad".into()),
        ..Options::default()
    };
    let repository = Repository::open(&new.kept(".config/doma"), options).unwrap();
    let versions: Vec<String> = repository
        .versions(0)
        .unwrap()
        .into_iter()
        .map(|version| version.message)
        .collect();
    assert_eq!(versions, ["Install Doma on thinkpad again", "Start fresh"]);
    let left: Vec<String> = repository
        .uncommitted()
        .unwrap()
        .into_iter()
        .map(|c| c.difference.text)
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(
        left[0].contains("GIMP") || left[0].to_lowercase().contains("gimp"),
        "{left:?}"
    );

    let list: serde_json::Value = serde_json::from_str(&read(
        new.computer.new_disk("persistent/doma/folders/ana.json"),
    ))
    .unwrap();
    assert_eq!(
        list["carried"],
        serde_json::json!(["~/.aws/credentials", "~/notes.txt"])
    );
}

#[test]
fn without_the_recovery_key_doma_works_and_shows_a_code() {
    let old = Old::new();
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let new = New::start(&shared, Some((&old.home(), None)));
    // The owner didn't want them encrypted.
    assert!(
        !new.installer
            .read_drive(&Job::quiet())
            .unwrap()
            .files
            .unwrap()
            .encrypted
    );
    new.installer.open_files(None, &Job::quiet()).unwrap();
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: Which::New {
            name: "laptop".into(),
            without: vec![],
        },
    };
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

#[test]
fn damaged_files_are_noticed_before_the_disk_is_erased() {
    let old = Old::new();
    image::put(&old.home(), "Pictures/large", vec![1; 400_000]);
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    for encrypted in [None, Some(FILES)] {
        let new = New::start(&shared, Some((&old.home(), encrypted)));
        let path = new.computer.places.drive.join("doma/desktop.doma");
        let whole = fs::read(&path).unwrap();
        let mut broken = whole.clone();
        let place = broken.len() - 200_000;
        broken[place] ^= 1;
        let secret = encrypted.map(Secret::new);
        for content in [&broken[..], &whole[..whole.len() - 100_000]] {
            fs::write(&path, content).unwrap();
            let error = new
                .installer
                .open_files(secret.as_ref(), &Job::quiet())
                .unwrap_err();
            assert!(error.message.contains("damaged"), "{error}");
        }
        assert!(new.untouched());
    }
}

#[test]
fn a_link_among_the_files_never_leads_out_of_the_new_home() {
    let from = tempfile::tempdir().unwrap();
    let (home, outside) = (from.path().join("home"), from.path().join("outside"));
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&home).unwrap();
    // The profile has a file for ~/Documents, and the owner's Documents is a link to somewhere.
    symlink(&outside, home.join("Documents")).unwrap();
    let shared = from.path().join("shared");
    image::shared(&shared);
    let new = New::start(&shared, Some((&home, None)));
    new.installer.open_files(None, &Job::quiet()).unwrap();
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: Which::New {
            name: "laptop".into(),
            without: vec![],
        },
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let mut order = new.order(&wanted, None);
    order.account.login = "ana".into();
    let installed = new.install(order);
    assert_eq!(installed.skipped, ["~/Documents/brushes.txt"]);
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn files_can_stay_on_the_drive() {
    let old = Old::new();
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let new = New::start(&shared, Some((&old.home(), Some(FILES))));
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: Which::New {
            name: "laptop".into(),
            without: vec![],
        },
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let mut order = Order {
        files: Files::LeaveOut,
        ..new.order(&wanted, None)
    };
    order.account.login = "ana".into();
    new.install(order);
    assert!(!new.kept("Documents/taxes.txt").exists());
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
fn a_profile_that_came_along_and_isnt_used_is_not_lost() {
    let old = Old::new();
    let address = host(&old);
    let toml = read(old.profile().join("doma.toml"));
    let toml = toml.replace("\"firefox\",", "\"firefox\",\n  \"gimp\",");
    fs::write(old.profile().join("doma.toml"), toml).unwrap();
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let new = New::start(&shared, Some((&old.home(), None)));
    new.installer.open_files(None, &Job::quiet()).unwrap();
    let versions = new.installer.versions(&address, &Job::quiet()).unwrap();
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Repository {
            address,
            version: versions[0].id.clone(),
        },
        which: known("thinkpad"),
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(new.order(&wanted, None));
    // The repository counts. What was only on the old computer is there until the first restart, and then cleared away.
    assert!(!read(new.kept(".config/doma/doma.toml")).contains("gimp"));
    assert!(read(new.cleared(".config/doma/doma.toml")).contains("gimp"));
    assert!(installed.temporary.contains(&"~/.config/doma".to_owned()));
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
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let new = New::start(&shared, Some((&old.home(), None)));
    new.installer.open_files(None, &Job::quiet()).unwrap();
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: known("thinkpad"),
    };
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

/// An included file is in the home folder and in the repository, so it comes along twice.
#[test]
fn included_files_that_came_along_twice() {
    let old = Old::new();
    let (home, profile) = (old.home(), old.profile());
    let toml = OWN.replace(
        "[files]",
        "[files]\n\"~/Documents/film\" = { include = true }\n\"~/Videos\" = { include = true }",
    );
    image::put(&profile, "doma.toml", toml);
    for path in ["Documents/film/1.txt", "Videos/1.txt", "notes.txt"] {
        image::put(&home, path, "the same");
        image::put(&profile.join("home"), path, "the same");
    }
    symlink("1.txt", home.join("Documents/film/first")).unwrap();
    symlink("1.txt", profile.join("home/Documents/film/first")).unwrap();
    // One was changed on this computer, and one is another file there.
    image::put(&home, "Documents/film/2.txt", "changed a minute ago");
    image::put(&profile.join("home"), "Documents/film/2.txt", "yesterday");
    image::put(&profile, "hosts/thinkpad/home/notes.txt", "the same");
    image::put(&home, "Videos/not-in-the-repository-yet.txt", "new");
    image::put(&home, "junk/x", "not kept");

    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let new = New::start(&shared, Some((&home, None)));
    new.installer.open_files(None, &Job::quiet()).unwrap();
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: known("thinkpad"),
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let installed = new.install(new.order(&wanted, None));
    // Nothing stayed on the drive, and the first restart clears only the junk away.
    assert_eq!(installed.skipped, Vec::<String>::new());
    assert_eq!(installed.temporary, ["~/junk"]);
    assert_eq!(
        read(new.kept("Documents/film/2.txt")),
        "changed a minute ago"
    );
    let list = read(new.computer.new_disk("persistent/doma/folders/ana.json"));
    let list: serde_json::Value = serde_json::from_str(&list).unwrap();
    assert_eq!(
        list["carried"],
        serde_json::json!([
            // Nobody has opened the one in the repository yet, and this is the same file.
            "~/.aws/credentials",
            "~/Videos/1.txt",
            "~/Videos/not-in-the-repository-yet.txt",
            "~/notes.txt"
        ])
    );
}

/// Only a file that is different and belongs to somebody else's desktop is worth a word.
#[test]
fn files_of_somebody_elses_desktop_never_replace_one() {
    let from = tempfile::tempdir().unwrap();
    let (home, shared) = (from.path().join("home"), from.path().join("shared"));
    image::shared(&shared);
    image::put(&home, "Documents/brushes.txt", "my own");
    image::put(&home, "tips.txt", "save often");
    let new = New::start(&shared, Some((&home, None)));
    new.installer.open_files(None, &Job::quiet()).unwrap();
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: Which::New {
            name: "laptop".into(),
            without: vec![],
        },
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
    let mut order = new.order(&wanted, None);
    order.account.login = "ana".into();
    let installed = new.install(order);
    assert_eq!(installed.skipped, ["~/Documents/brushes.txt"]);
    assert_eq!(installed.temporary, Vec::<String>::new());
    assert_eq!(read(new.kept("Documents/brushes.txt")), "my own");
}

/// The profile decides what there is to install, also if the files are too many for the memory or stay on the drive.
#[test]
fn a_profile_with_large_files() {
    let old = Old::new();
    let film = vec![b'f'; 2 << 20];
    image::put(&old.profile(), "home/Documents/film", &film);
    image::put(&old.profile(), "hosts/thinkpad/home/Documents/own", &film);
    let own = "of this computer";
    image::put(&old.profile(), "hosts/thinkpad/home/notes.txt", own);
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    for files in [Files::Take, Files::LeaveOut] {
        let new = New::start(&shared, Some((&old.home(), Some(FILES))));
        let secret = Secret::new(FILES);
        new.installer
            .open_files(Some(&secret), &Job::quiet())
            .unwrap();
        let offer = new.installer.read_drive(&Job::quiet()).unwrap().offer;
        assert!(offer.own && offer.computers[1].changed.is_some());
        let wanted = Wanted {
            keyboard: None,
            desktop: Desktop::Drive,
            which: known("thinkpad"),
        };
        new.installer.verify(&wanted, &Job::quiet()).unwrap();
        let order = Order {
            files: files.clone(),
            ..new.order(&wanted, None)
        };
        let confirmed = new.installer.confirm(order).unwrap();
        let places = [&new.computer.places.work];
        for file in walkdir::WalkDir::new(places[0]) {
            let about = file.unwrap().metadata().unwrap();
            assert!(about.len() < 1 << 20);
        }
        let installed = new.installer.install(confirmed, &Job::quiet()).unwrap();
        // The file of this computer counts, and the one for all of them isn't missing.
        assert_eq!(read(new.cleared("notes.txt")), own);
        assert_eq!(installed.skipped, Vec::<String>::new());
        // Complete, with its files and its history.
        assert!(fs::read(new.kept(".config/doma/home/Documents/film")).unwrap() == film);
        let options = Options::default();
        let repository = Repository::open(&new.kept(".config/doma"), options).unwrap();
        assert_eq!(repository.versions(0).unwrap().len(), 2);
        assert_eq!(
            new.kept("Documents/taxes.txt").exists(),
            files == Files::Take
        );
    }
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

/// A folder that only the old computer keeps would otherwise be erased a week after the move.
#[test]
fn what_the_old_computer_kept_is_kept_on_the_new_one() {
    let old = Old::new();
    let keep = "[keep]\nfolders = [\n  \"~/Projects\",\n]\n";
    image::put(&old.profile(), "hosts/thinkpad/doma.toml", keep);
    image::put(&old.home(), "Projects/film/scene.blend", "years of work");
    let local = "computer = \"thinkpad\"\n";
    image::put(&old.home(), ".local/state/doma/local.toml", local);
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: laptop(),
    };
    for files in [Files::Take, Files::LeaveOut] {
        let new = New::start(&shared, Some((&old.home(), None)));
        new.installer.open_files(None, &Job::quiet()).unwrap();
        new.installer.verify(&wanted, &Job::quiet()).unwrap();
        let taken = files == Files::Take;
        let installed = new.install(Order {
            files,
            ..new.order(&wanted, None)
        });
        assert!(!installed.temporary.contains(&"~/Projects".to_owned()));
        assert_eq!(new.kept("Projects/film/scene.blend").exists(), taken);
        // For this computer only.
        let profile = doma_profile::Profile::load(&new.kept(".config/doma"), None).unwrap();
        let keeps = |computer| {
            let folders = profile.setup(Some(computer)).unwrap().keep.folders;
            folders.contains(&"~/Projects".to_owned())
        };
        assert_eq!(
            (keeps("laptop"), keeps("desktop"), keeps("thinkpad")),
            (taken, false, true)
        );
        let list = read(new.computer.new_disk("persistent/doma/folders/ana.json"));
        assert_eq!(list.contains("~/Projects"), taken);
    }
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
    let shared = old.folder.path().join("shared");
    image::shared(&shared);
    let new = New::start(&shared, Some((&old.home(), None)));
    new.installer.open_files(None, &Job::quiet()).unwrap();
    let offer = new.installer.read_drive(&Job::quiet()).unwrap().offer;
    assert_eq!(offer.login, None);
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: laptop(),
    };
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
        image::make(&computer, &shared, None, |manifest| {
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
