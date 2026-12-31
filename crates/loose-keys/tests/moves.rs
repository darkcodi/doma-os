//! Each kind of key moves into Doma Keys, and the power fails at every step.

use doma_loose_keys::fake::{self, Fake};
use doma_loose_keys::look::Where;
use doma_loose_keys::moving::{Failed, Move, Step};
use doma_loose_keys::outside::Sort;
use doma_loose_keys::{Limits, List, look, way};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const STEPS: [Step; 6] = [
    Step::Kept,
    Step::Compared,
    Step::SetUp,
    Step::Beside,
    Step::Changed,
    Step::Noted,
];

struct Home {
    folder: tempfile::TempDir,
    vault: Fake,
}

impl Home {
    fn new() -> Home {
        let folder = tempfile::tempdir().unwrap();
        fake::home(folder.path()).unwrap();
        Home {
            folder,
            vault: Fake::default(),
        }
    }

    fn at(&self) -> &Path {
        self.folder.path()
    }

    fn state(&self) -> PathBuf {
        self.at().join(".local/state/doma")
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.at().join(path)).unwrap_or_else(|_| "nothing".into())
    }

    fn go(&self, path: &str, what: &str, until: Option<Step>) -> Result<Vec<String>, Failed> {
        let one = Move {
            home: self.at(),
            state: &self.state(),
            path,
            what,
        };
        one.run_until(&mut self.vault.clone(), &mut |step| Some(step) != until)
            .map(|done| done.to)
    }

    fn look(&self) -> List {
        let state = self.state();
        let places = Where {
            home: self.at(),
            state: &state,
            guarded: &[],
        };
        look(&places, &Limits::default(), &AtomicBool::new(false)).unwrap()
    }

    /// Every file, but for the list of keys.
    fn files(&self) -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        let mut folders = vec![self.at().to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                match entry.path() {
                    path if path == self.state() => {}
                    path if path.is_dir() => folders.push(path),
                    path => {
                        let name = path.strip_prefix(self.at()).unwrap().display().to_string();
                        files.insert(name, std::fs::read_to_string(path).unwrap());
                    }
                }
            }
        }
        files
    }
}

/// All keys in the list that can move.
fn movable(home: &Home) -> Vec<(String, String)> {
    let list = home.look();
    let keys = list
        .open()
        .filter(|key| way::way_of(&key.path, &key.what).moves());
    let keys: Vec<_> = keys
        .map(|key| (key.path.clone(), key.what.clone()))
        .collect();
    assert_eq!(keys.len(), 15);
    keys
}

#[test]
fn every_kind_moves_and_leaves_no_key_behind() {
    let home = Home::new();
    for (path, what) in movable(&home) {
        let done = home
            .go(&path, &what, None)
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        assert!(!done.is_empty());
    }
    let stays = ["Projects/shop/settings.json", ".netrc"];
    let files = home.files();
    for entry in home.vault.entries() {
        assert!(entry.note.starts_with("Was in ~/"), "{}", entry.note);
        for (_, value) in entry
            .values
            .iter()
            .filter(|(name, _)| name != "TWINE_USERNAME")
        {
            for (path, text) in &files {
                assert!(
                    stays.contains(&&**path) || !text.contains(value.reveal()),
                    "{path} still has a key of {}",
                    entry.name
                );
            }
        }
    }
    // Only what can't move is still found.
    let list = home.look();
    let mut left: Vec<&str> = list.open().map(|key| &*key.path).collect();
    left.sort();
    assert_eq!(left, [".netrc", "Projects/shop/settings.json"]);
    assert_eq!(list.moved.len(), 15);
    assert!(!files.keys().any(|name| name.ends_with(".doma-new")));
}

#[test]
fn a_stop_at_any_step_loses_no_key_and_the_move_can_be_done_again() {
    let whole = Home::new();
    let keys = movable(&whole);
    keys.iter()
        .for_each(|(path, what)| drop(whole.go(path, what, None).unwrap()));
    let (files, entries) = (whole.files(), whole.vault.entries());
    for step in STEPS {
        let home = Home::new();
        home.look();
        for (path, what) in &keys {
            let before = home.read(path);
            assert!(matches!(
                home.go(path, what, Some(step)),
                Err(Failed::Stopped)
            ));
            let is_changed = home.read(path) != before;
            assert_eq!(
                is_changed,
                matches!(step, Step::Changed | Step::Noted),
                "{path} at {step:?}"
            );
            // Before anything goes out of the file, it is in Doma Keys.
            assert!(
                home.vault
                    .entries()
                    .iter()
                    .any(|entry| entry.note.contains(path.as_str())),
                "{path} at {step:?}"
            );
            if !is_changed {
                home.go(path, what, None).unwrap();
            }
        }
        assert_eq!(home.files(), files, "{step:?}");
        let purposes = |entries: &[doma_loose_keys::outside::Entry], at: &Path| -> Vec<_> {
            let at = at.display().to_string();
            entries
                .iter()
                .map(|entry| (entry.purpose.replace(&at, "~"), entry.values.clone()))
                .collect()
        };
        assert_eq!(
            purposes(&home.vault.entries(), home.at()),
            purposes(&entries, whole.at()),
            "{step:?}"
        );
    }
}

#[test]
fn nothing_is_taken_out_unless_doma_keys_has_it() {
    let home = Home::new();
    let before = home.files();
    home.vault.0.lock().unwrap().is_locked = true;
    assert!(matches!(
        home.go(".cargo/credentials.toml", "Cargo token", None),
        Err(Failed::Vault(_))
    ));
    home.vault.0.lock().unwrap().is_locked = false;
    home.vault.0.lock().unwrap().is_broken = true;
    assert!(matches!(
        home.go(".cargo/credentials.toml", "Cargo token", None),
        Err(Failed::Different)
    ));
    assert!(matches!(
        home.go(".ssh/id_ed25519", "SSH key", None),
        Err(Failed::Different)
    ));
    assert!(matches!(
        home.go(".netrc", "Password", None),
        Err(Failed::Vault(_))
    ));
    assert_eq!(home.files(), before);
}

#[test]
fn a_file_that_changes_meanwhile_stays() {
    let home = Home::new();
    let file = home.at().join(".env");
    std::fs::write(&file, home.read("Projects/shop/.env")).unwrap();
    let state = home.state();
    let one = Move {
        home: home.at(),
        state: &state,
        path: ".env",
        what: "AWS key",
    };
    let failed = one.run_until(&mut home.vault.clone(), &mut |step| {
        if step == Step::Beside {
            std::fs::write(&file, "NEW=1\n").unwrap();
        }
        true
    });
    assert!(matches!(failed, Err(Failed::Meanwhile)));
    assert_eq!(home.read(".env"), "NEW=1\n");
}

/// What stands in each file afterwards. The date is another one every day.
fn after(path: &str, what: &str) -> (Home, String) {
    let home = Home::new();
    let file = home.at().join(path);
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o640)).unwrap();
    home.go(path, what, None).unwrap();
    if let Ok(known) = std::fs::metadata(&file) {
        assert_eq!(known.permissions().mode() & 0o777, 0o640, "{path}");
    }
    let text = home.read(path);
    let words: Vec<&str> = text.split(' ').collect();
    let since = words.iter().position(|word| *word == "since");
    let date = since.map(|at| {
        words[at + 1..]
            .join(" ")
            .split('.')
            .next()
            .unwrap()
            .to_owned()
    });
    let text = date.map_or(text.clone(), |date| text.replace(&date, "TODAY"));
    (home, text)
}

#[test]
fn programs_find_what_they_need_afterwards() {
    let (home, text) = after(".cargo/credentials.toml", "Cargo token");
    assert_eq!(
        text,
        "# The token has been in Doma Keys since TODAY.\n[registry]\n"
    );
    assert_eq!(home.vault.0.lock().unwrap().set_up, [way::Way::Cargo]);
    assert_eq!(home.vault.entries()[0].purpose, "cargo:crates-io");

    let (home, text) = after(".aws/credentials", "AWS key");
    assert_eq!(
        text,
        "[default]\n# The key has been in Doma Keys since TODAY.\nregion = eu-central-1\n"
    );
    assert_eq!(
        home.read(".aws/config"),
        "[default]\ncredential_process = doma-aws-key default\n"
    );

    let (home, text) = after(".docker/config.json", "Docker password");
    let expected = "{\n\t\"auths\": {\n\t\t\"ghcr.io\": {}\n\t},\n\t\"credHelpers\": {\n\t\t\"ghcr.io\": \"doma\"\n\t}\n}\n";
    assert_eq!(text, expected);
    let entry = home.vault.entries().remove(0);
    assert_eq!(
        (entry.user.as_deref(), entry.values[0].1.reveal().len()),
        (Some("sam"), 30)
    );

    let own = "[credential \"https://github.com\"]\n\thelper =\n\thelper = doma\n";
    let (home, text) = after(".git-credentials", "Git password");
    assert_eq!((&*text, &*home.read(".gitconfig")), ("nothing", own));
    let (home, text) = after("Projects/shop/.git/config", "GitHub token");
    assert_eq!(
        text,
        "[remote \"origin\"]\n\turl = https://github.example.org/sam/shop.git\n"
    );
    let other = own.replace("github.com", "github.example.org");
    assert_eq!(home.read(".gitconfig"), other);

    let (_, text) = after(".config/gh/hosts.yml", "GitHub token");
    assert_eq!(
        text,
        "github.com:\n    users:\n        sam:\n            oauth_token: kept-in-doma-keys\n    user: sam\n    oauth_token: kept-in-doma-keys\n"
    );
    let (home, text) = after(".npmrc", "npm token");
    assert_eq!(
        text,
        "fund=false\n# The token has been in Doma Keys since TODAY.\n"
    );
    assert_eq!(
        home.vault.entries()[0].values[0].0,
        "npm_config_//registry.npmjs.org/:_authToken"
    );
    let (_, text) = after(".pypirc", "PyPI token");
    assert_eq!(
        text,
        "[pypi]\nusername = __token__\n# The password has been in Doma Keys since TODAY.\n"
    );
    let (home, text) = after(".config/hcloud/cli.toml", "Hetzner token");
    assert!(text.contains("name = \"shop\"\ntoken = \"\""), "{text}");
    assert_eq!(home.vault.entries()[0].purpose, "hcloud:shop");
}

#[test]
fn ssh_finds_its_key_by_the_public_half() {
    let (home, text) = after(".ssh/id_ed25519", "SSH key");
    assert_eq!(text, "nothing");
    let public = home.read(".ssh/id_ed25519.pub");
    assert!(
        public.starts_with("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5") && public.ends_with('\n'),
        "{public}"
    );
    assert_eq!(home.vault.entries()[0].sort, Sort::Ssh);
    // One that was put away gets a note. Nobody would look for the public half there.
    let (home, text) = after("Backup/id_rsa", "SSH key");
    assert_eq!(text, "nothing");
    assert!(
        home.read("Backup/id_rsa is in Doma Keys.txt")
            .starts_with("This SSH key has been in Doma Keys since ")
    );
}

#[test]
fn a_project_keeps_references() {
    let (home, text) = after("Projects/shop/.env", "AWS key");
    let expected = "# The shop\nPORT=8080\nAWS_ACCESS_KEY_ID=doma://shop/AWS_ACCESS_KEY_ID\n\
                    export AWS_SECRET_ACCESS_KEY=doma://shop/AWS_SECRET_ACCESS_KEY\nLOG=debug\n";
    assert_eq!(text, expected);
    let entry = home.vault.entries().remove(0);
    assert_eq!((entry.sort, &*entry.name), (Sort::Project, "shop"));
    let names: Vec<_> = entry
        .values
        .iter()
        .map(|(name, value)| (&**name, value.reveal().len()))
        .collect();
    assert_eq!(
        names,
        [("AWS_ACCESS_KEY_ID", 20), ("AWS_SECRET_ACCESS_KEY", 40)]
    );
}

#[test]
fn notes_and_histories_say_that_something_was_there() {
    let (_, text) = after(".bash_history", "GitHub token");
    assert_eq!(
        text,
        "ls\ncurl -H 'Authorization: token ***' https://api.github.com\nls\n"
    );
    let (_, text) = after("Documents/notes.txt", "GitHub token");
    assert_eq!(
        text,
        "Milk\nGitHub: (in Doma Keys: GitHub token from notes.txt)\nBread\n"
    );
    let (home, text) = after("Downloads/shop-1f3c.json", "Google key");
    assert_eq!(text, "nothing");
    assert!(
        home.read("Downloads/shop-1f3c.json is in Doma Keys.txt")
            .contains("“shop-1f3c.json”")
    );
    assert_eq!(
        home.vault.entries()[0].values[0].1.reveal(),
        fake::google_service(13)
    );
}

#[test]
fn settings_that_are_there_stay() {
    let home = Home::new();
    let git = "[user]\n\tname = sam";
    fake::put(home.at(), "dotfiles/gitconfig", git).unwrap();
    std::os::unix::fs::symlink("dotfiles/gitconfig", home.at().join(".gitconfig")).unwrap();
    home.go(".git-credentials", "Git password", None).unwrap();
    assert!(
        home.at()
            .join(".gitconfig")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
    assert!(
        home.read("dotfiles/gitconfig")
            .starts_with("[user]\n\tname = sam\n[credential \"https://github.com\"]\n")
    );

    fake::put(
        home.at(),
        ".aws/config",
        "[default]\nregion = x\ncredential_process = other\n",
    )
    .unwrap();
    let before = home.read(".aws/credentials");
    assert!(matches!(
        home.go(".aws/credentials", "AWS key", None),
        Err(Failed::Taken)
    ));
    assert_eq!(home.read(".aws/credentials"), before);
    // Its settings stand in the Nix store, for example, where nobody can change them.
    let away = tempfile::tempdir().unwrap();
    std::fs::write(away.path().join("config"), "").unwrap();
    std::fs::remove_file(home.at().join(".aws/config")).unwrap();
    std::os::unix::fs::symlink(away.path().join("config"), home.at().join(".aws/config")).unwrap();
    assert!(matches!(
        home.go(".aws/credentials", "AWS key", None),
        Err(Failed::File(..))
    ));
    assert_eq!(home.read(".aws/credentials"), before);
}

#[test]
fn odd_files_stay_as_they_are() {
    let home = Home::new();
    let key = fake::ssh(20);
    for (path, what, text) in [
        (".ssh/two", "SSH key", format!("{key}{}", fake::ssh(21))),
        (".ssh/config", "SSH key", format!("Host x\n{key}")),
        ("a/.env", "SSH key", format!("cat <<END\n{key}END\n")),
        (
            ".cargo/credentials.toml",
            "Cargo token",
            "[registry\ntoken = 3".into(),
        ),
        (
            ".docker/config.json",
            "Docker password",
            "{\"auths\": 3".into(),
        ),
        ("empty/.env", "AWS key", String::new()),
    ] {
        fake::put(home.at(), path, &text).unwrap();
        assert!(
            matches!(home.go(path, what, None), Err(Failed::Odd(_))),
            "{path}"
        );
        assert_eq!(home.read(path), text, "{path}");
    }
    assert!(home.vault.entries().is_empty());
    std::os::unix::fs::symlink("notes.txt", home.at().join("Documents/link.txt")).unwrap();
    assert!(matches!(
        home.go("Documents/link.txt", "GitHub token", None),
        Err(Failed::File(..))
    ));
}

#[test]
fn two_keys_for_the_same_thing_never_become_one() {
    let home = Home::new();
    home.go(".git-credentials", "Git password", None).unwrap();
    let other = home
        .read("Projects/shop/.git/config")
        .replace("github.example.org", "github.com");
    fake::put(home.at(), "Projects/shop/.git/config", &other).unwrap();
    let before = home.vault.entries();
    assert!(
        matches!(home.go("Projects/shop/.git/config", "GitHub token", None), Err(Failed::Other(name)) if name == "github.com")
    );
    assert_eq!(
        (home.read("Projects/shop/.git/config"), home.vault.entries()),
        (other, before)
    );

    // Two in one file, too.
    let token = |seed| doma_key_finder::fake::github(seed);
    let two = format!(
        "https://sam:{}@example.org\nhttps://eve:{}@example.org\n",
        token(30),
        token(31)
    );
    fake::put(home.at(), ".git-credentials", &two).unwrap();
    assert!(matches!(
        home.go(".git-credentials", "Git password", None),
        Err(Failed::Other(_))
    ));
    assert_eq!(home.read(".git-credentials"), two);

    // The same names with other values are for another start of the program.
    fake::put(
        home.at(),
        "Projects/shop/.env.production",
        &format!("AWS_ACCESS_KEY_ID={}\n", doma_key_finder::fake::aws_id(32)),
    )
    .unwrap();
    home.go("Projects/shop/.env", "AWS key", None).unwrap();
    home.go("Projects/shop/.env.production", "AWS key", None)
        .unwrap();
    let names: Vec<String> = home
        .vault
        .entries()
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, ["github.com", "shop", "shop.production"]);
    assert_eq!(
        home.read("Projects/shop/.env.production"),
        "AWS_ACCESS_KEY_ID=doma://shop.production/AWS_ACCESS_KEY_ID\n"
    );
}

#[test]
fn a_history_with_odd_bytes_loses_only_the_key() {
    let home = Home::new();
    let token = doma_key_finder::fake::github(40);
    let line = |key: &str| {
        [
            b"echo \xff\x83\xf0\n",
            format!("TOKEN={key} run\n").as_bytes(),
            b"\xe9nd\n",
        ]
        .concat()
    };
    std::fs::write(home.at().join(".zsh_history"), line(&token)).unwrap();
    home.go(".zsh_history", "GitHub token", None).unwrap();
    assert_eq!(
        std::fs::read(home.at().join(".zsh_history")).unwrap(),
        line("***")
    );
    // The next one is another key and another entry.
    std::fs::write(
        home.at().join(".zsh_history"),
        line(&doma_key_finder::fake::github(41)),
    )
    .unwrap();
    home.go(".zsh_history", "GitHub token", None).unwrap();
    assert_eq!(home.vault.entries().len(), 2);
}

#[test]
fn a_public_half_of_another_key_doesn_t_count() {
    let home = Home::new();
    let key = home.read(".ssh/id_ed25519");
    fake::put(
        home.at(),
        ".ssh/id_ed25519.pub",
        "ssh-ed25519 AAAAother sam@pc\n",
    )
    .unwrap();
    assert!(matches!(
        home.go(".ssh/id_ed25519", "SSH key", None),
        Err(Failed::WithoutPublic)
    ));
    assert_eq!(home.read(".ssh/id_ed25519"), key);
    // An old kind of key doesn't say its public half, and Doma Keys doesn't either here.
    let old = doma_key_finder::fake::private_key(50);
    fake::put(home.at(), ".ssh/id_rsa", &old).unwrap();
    assert!(matches!(
        home.go(".ssh/id_rsa", "SSH key", None),
        Err(Failed::WithoutPublic)
    ));
    assert_eq!(home.read(".ssh/id_rsa"), old);
}
