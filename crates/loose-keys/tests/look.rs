//! The look at a made-up home folder.

use doma_key_finder::fake as keys;
use doma_loose_keys::look::{Where, check};
use doma_loose_keys::{Key, Limits, List, fake, look};
use rustix::fs::inotify;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

struct Home {
    folder: tempfile::TempDir,
    guarded: Vec<PathBuf>,
    limits: Limits,
}

impl Home {
    fn new() -> Home {
        Home {
            folder: tempfile::tempdir().unwrap(),
            guarded: Vec::new(),
            limits: Limits::default(),
        }
    }

    fn at(&self) -> &Path {
        self.folder.path()
    }

    fn put(&self, path: &str, text: &str) {
        fake::put(self.at(), path, text).unwrap();
    }

    fn look(&self) -> List {
        let state = self.at().join(".local/state/doma");
        let places = Where {
            home: self.at(),
            state: &state,
            guarded: &self.guarded,
        };
        look(&places, &self.limits, &AtomicBool::new(false)).unwrap()
    }

    fn check(&self) -> List {
        let state = self.at().join(".local/state/doma");
        check(&Where {
            home: self.at(),
            state: &state,
            guarded: &self.guarded,
        })
        .unwrap()
    }

    fn list(&self) -> String {
        std::fs::read_to_string(self.at().join(".local/state/doma/loose-keys/list.json")).unwrap()
    }
}

/// The kernel says when somebody opens one of these files.
struct Opened(rustix::fd::OwnedFd);

impl Opened {
    fn of(files: &[PathBuf]) -> Opened {
        let news = inotify::init(inotify::CreateFlags::NONBLOCK).unwrap();
        for file in files {
            inotify::add_watch(&news, file, inotify::WatchFlags::OPEN).unwrap();
        }
        let opened = Opened(news);
        // Otherwise it would prove nothing.
        std::fs::read(&files[0]).unwrap();
        assert!(opened.any());
        opened
    }

    fn any(&self) -> bool {
        rustix::io::read(&self.0, &mut [0u8; 4096]).is_ok()
    }
}

fn rows<'a>(keys: impl Iterator<Item = &'a Key>) -> Vec<String> {
    let mut rows: Vec<String> = keys
        .map(|key| format!("{}: {} {}", key.path, key.count, key.what))
        .collect();
    rows.sort();
    rows
}

#[test]
fn every_kind_of_key_is_found_and_none_is_written_down() {
    let home = Home::new();
    fake::home(home.at()).unwrap();
    let list = home.look();
    assert!(!list.is_cut_off);
    let expected = [
        ".aws/credentials: 1 AWS key",
        ".bash_history: 1 GitHub token",
        ".cargo/credentials.toml: 1 Cargo token",
        ".config/gh/hosts.yml: 1 GitHub token",
        ".config/hcloud/cli.toml: 1 Hetzner token",
        ".docker/config.json: 1 Docker password",
        ".git-credentials: 1 Git password",
        ".netrc: 1 Password",
        ".npmrc: 1 npm token",
        ".pypirc: 1 PyPI token",
        ".ssh/id_ed25519: 1 SSH key",
        "Backup/id_rsa: 1 SSH key",
        "Documents/notes.txt: 1 GitHub token",
        "Downloads/shop-1f3c.json: 1 Google key",
        "Projects/shop/.env: 1 AWS key",
        "Projects/shop/.git/config: 1 GitHub token",
        "Projects/shop/settings.json: 1 Google API key",
    ];
    assert_eq!(rows(list.open()), expected);
    // Neither a key nor a part of one is on the disk a second time.
    let written = home.list();
    for (path, text) in fake::files() {
        for word in text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| word.len() > 15)
        {
            assert!(!written.contains(word), "{path}");
        }
    }
    let mode = std::fs::metadata(home.at().join(".local/state/doma/loose-keys/list.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_second_look_reads_only_what_has_changed() {
    let home = Home::new();
    home.put("a.txt", &keys::github(1));
    home.put("b.txt", "nothing");
    assert_eq!(rows(home.look().open()), ["a.txt: 1 GitHub token"]);
    let opened = Opened::of(&[home.at().join("b.txt")]);
    assert_eq!(rows(home.look().open()), ["a.txt: 1 GitHub token"]);
    assert!(!opened.any(), "nothing about it has changed");
    home.put("b.txt", &keys::github(2));
    std::fs::remove_file(home.at().join("a.txt")).unwrap();
    assert_eq!(rows(home.look().open()), ["b.txt: 1 GitHub token"]);
    // The window sees that a key is gone without a look.
    home.put("b.txt", "nothing");
    assert_eq!(rows(home.check().open()), [""; 0]);
}

#[test]
fn a_key_that_the_owner_is_fine_with_stays_quiet_in_every_look() {
    let home = Home::new();
    home.put("a/.env", &format!("TOKEN={}\n", keys::github(1)));
    home.look();
    List::change(&home.at().join(".local/state/doma"), |list| {
        list.be_fine_with("a/.env", "GitHub token")
    })
    .unwrap();
    home.put("copy/.env", &format!("TOKEN={}\n", keys::github(1)));
    assert_eq!(rows(home.look().open()), [""; 0]);
    home.put("copy/.env", &format!("TOKEN={}\n", keys::github(2)));
    assert_eq!(rows(home.look().new_ones()), ["copy/.env: 1 GitHub token"]);
}

#[test]
fn hostile_files_neither_stop_it_nor_lead_it_away() {
    let home = Home::new();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("key.txt"), keys::github(1)).unwrap();
    std::fs::create_dir_all(home.at().join(".aws")).unwrap();
    std::fs::create_dir_all(home.at().join("Projects/bad/.git")).unwrap();
    let pipe = |path: &str| {
        let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
        rustix::fs::mkfifoat(rustix::fs::CWD, home.at().join(path), mode).unwrap();
    };
    pipe(".aws/credentials");
    pipe("Projects/bad/.git/index");
    pipe("Projects/bad/.env");
    symlink(elsewhere.path(), home.at().join("away")).unwrap();
    symlink(elsewhere.path().join("key.txt"), home.at().join("key.txt")).unwrap();
    symlink("/dev/zero", home.at().join(".netrc")).unwrap();
    symlink(home.at(), home.at().join("round")).unwrap();
    home.put(
        "large.txt",
        &format!("{}{}", "x\n".repeat(200_000), keys::github(2)),
    );
    home.put("bin.txt", &format!("\0{}", keys::github(3)));
    let mut deep = PathBuf::from("deep");
    (0..40).for_each(|_| deep.push("d"));
    home.put(&format!("{}/key.txt", deep.display()), &keys::github(4));
    home.put("closed/key.txt", &keys::github(5));
    std::fs::set_permissions(home.at().join("closed"), PermissionsExt::from_mode(0o000)).unwrap();
    home.put("a\nb\u{202e}/key.txt", &keys::github(6));
    home.put(
        "Projects/bad/.git/config",
        &format!(
            "[remote \"x\"]\nurl = https://{}@github.com/x\n",
            keys::github(7)
        ),
    );
    // What Git would run. Nobody starts Git here.
    home.put("Projects/bad/src/token.txt", &keys::github(8));
    let found = rows(home.look().open());
    std::fs::set_permissions(home.at().join("closed"), PermissionsExt::from_mode(0o700)).unwrap();
    assert_eq!(
        found,
        [
            "Projects/bad/.git/config: 1 GitHub token",
            "Projects/bad/src/token.txt: 1 GitHub token",
            "a\nb\u{202e}/key.txt: 1 GitHub token"
        ]
    );
}

#[test]
fn what_is_guarded_isn_t_even_opened() {
    let mut home = Home::new();
    fake::home(home.at()).unwrap();
    home.guarded = [".ssh", ".config/gh/hosts.yml", "Projects"]
        .iter()
        .map(|path| home.at().join(path))
        .collect();
    let paths = [
        ".ssh/id_ed25519",
        ".config/gh/hosts.yml",
        "Projects/shop/.env",
    ];
    let opened = Opened::of(&paths.map(|path| home.at().join(path)));
    let found = rows(home.look().open());
    assert!(!opened.any());
    assert!(
        !found.iter().any(|row| [".ssh", ".config/gh", "Projects"]
            .iter()
            .any(|path| row.starts_with(path))),
        "{found:?}"
    );
    assert!(found.contains(&".aws/credentials: 1 AWS key".into()));
    // A file that gets protected later goes out of the list, too.
    home.guarded.push(home.at().join(".aws/credentials"));
    assert!(
        !rows(home.check().open())
            .iter()
            .any(|row| row.starts_with(".aws"))
    );
}

#[test]
fn what_git_has_is_looked_at_when_it_is_pushed() {
    let home = Home::new();
    home.put(
        "Projects/shop/src/main.rs",
        &format!("const KEY: &str = \"{}\";", keys::github(1)),
    );
    home.put(
        "Projects/shop/.env",
        &format!("TOKEN={}\n", keys::github(2)),
    );
    home.put("Projects/shop/notes.txt", &keys::github(3));
    home.put("Projects/shop/node_modules/a/key.txt", &keys::github(4));
    home.put(
        "Projects/shop/out/CACHEDIR.TAG",
        "Signature: 8a477f597d28d172789f06886806bc55",
    );
    home.put("Projects/shop/out/key.txt", &keys::github(5));
    let git = |words: &[&str]| {
        let mut git = Command::new("git");
        git.env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null");
        assert!(
            git.args(words)
                .current_dir(home.at().join("Projects/shop"))
                .status()
                .unwrap()
                .success(),
            "{words:?}"
        );
    };
    git(&["init", "-q"]);
    git(&["add", "src", ".env"]);
    let list = home.look();
    assert_eq!(
        rows(list.open()),
        [
            "Projects/shop/.env: 1 GitHub token",
            "Projects/shop/notes.txt: 1 GitHub token"
        ]
    );
    let tracked: Vec<_> = list
        .open()
        .filter(|key| key.tracked)
        .map(|key| &*key.path)
        .collect();
    assert_eq!(tracked, ["Projects/shop/.env"]);
    // The window keeps knowing it.
    assert!(home.check().open().any(|key| key.tracked));
}

#[test]
fn a_look_that_was_cut_off_goes_on_the_next_time() {
    let mut home = Home::new();
    for number in 0..60 {
        home.put(&format!("{number:02}/note.txt"), "nothing");
    }
    home.put("59/deep/note.txt", &keys::github(1));
    home.limits.entries = 100;
    let list = home.look();
    assert!(list.is_cut_off && list.open().next().is_none());
    home.limits.time = Duration::ZERO;
    assert!(home.look().is_cut_off);
    home.limits = Limits::default();
    let list = home.look();
    assert!(!list.is_cut_off);
    assert_eq!(rows(list.open()), ["59/deep/note.txt: 1 GitHub token"]);
}

#[test]
fn values_without_a_key_are_left_alone() {
    let home = Home::new();
    home.put("shop/.env", "PORT=8080\nNODE_ENV=production\nPASSWORD=changeme\nTOKEN=${TOKEN}\nDATABASE_URL=postgres://localhost/shop\n");
    home.put(
        "shop/.env.example",
        "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE\n",
    );
    home.put(".npmrc", "//registry.npmjs.org/:_authToken=${NPM_TOKEN}\n");
    home.put(
        ".docker/config.json",
        "{\"auths\": {\"ghcr.io\": {}}, \"credsStore\": \"x\"}",
    );
    home.put(
        ".cargo/credentials.toml",
        "[registries.shop]\nindex = \"x\"\n",
    );
    // With a passphrase, the file alone opens nothing.
    home.put(".ssh/id_ed25519", &keys::ssh(1, true));
    home.put("settings.toml", "password = \"q7Lw-3xV9kRb2TzP\"\n");
    assert_eq!(rows(home.look().open()), [""; 0]);
}
