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
        (offer.own, offer.login.as_deref(), offer.keyboard.as_str()),
        (true, Some("ana"), "German")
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
        desktop: Desktop::Drive,
        which: known("thinkpad"),
    };
    new.installer.verify(&wanted, &Job::quiet()).unwrap();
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
    assert_eq!(installed.temporary, ["~/.aws", "~/.cache", "~/newest"]);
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
        serde_json::json!(["~/notes.txt", "~/.aws/credentials"])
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
