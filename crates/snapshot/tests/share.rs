//! Sharing, as docs/SHARING.md, docs/SECURITY.md and docs/PROFILES.md promise it. The first test is acceptance test 18
//! (docs/TESTING.md) without its windows.

use age::secrecy::SecretString;
use doma_snapshot::bundle;
use doma_snapshot::share::{Error, Form, GitTarget, Published, Request, Review, Warning, review};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};
use tempfile::TempDir;

fn go_on(_: u64) -> bool {
    true
}

/// A computer with a home folder, a profile repository and Doma's own state.
struct Computer {
    folder: TempDir,
}

impl Computer {
    fn new(profile: &str) -> Computer {
        let computer = Computer {
            folder: tempfile::tempdir().unwrap(),
        };
        computer.write("ada/.config/doma/doma.toml", profile);
        computer.write(
            "ada/.local/state/doma/key",
            "AGE-SECRET-KEY-OF-THIS-COMPUTER",
        );
        computer
    }

    fn path(&self, path: impl AsRef<Path>) -> PathBuf {
        self.folder.path().join(path)
    }

    /// Below the folder of the test.
    fn write(&self, path: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    /// In the home folder.
    fn home(&self, path: &str, content: impl AsRef<[u8]>) -> PathBuf {
        self.write(&format!("ada/{path}"), content)
    }

    /// In the profile repository.
    fn profile(&self, path: &str, content: impl AsRef<[u8]>) -> PathBuf {
        self.home(&format!(".config/doma/{path}"), content)
    }

    fn request(&self, form: Form) -> Request {
        Request {
            form,
            profile: self.path("ada/.config/doma"),
            entry: None,
            computer: None,
            home: self.path("ada"),
            state: Some(self.path("ada/.local/state/doma")),
            pictures: Some(self.path("pictures")),
            author: Some("Ada Lovelace".into()),
            other_files: Vec::new(),
            passphrase: None,
            unencrypted: false,
        }
    }

    fn review(&self, form: Form) -> Review {
        review(self.request(form), &mut go_on).unwrap()
    }

    /// The public repository on a Git host, and Doma's own copy of it.
    fn target(&self) -> GitTarget {
        let remote = self.path("host/public.git");
        if !remote.exists() {
            git(
                self.folder.path(),
                &["init", "-q", "--bare", "-b", "main", "host/public.git"],
            );
        }
        GitTarget {
            repository: self.path("ada/.local/state/doma/shared"),
            remote: Some(remote.to_str().unwrap().into()),
            ssh_key: None,
            message: None,
            time: SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000),
        }
    }

    fn publish(&self) -> Published {
        self.review(Form::Git)
            .to_git(&self.target(), &mut go_on)
            .unwrap()
    }

    /// Everything outside of the home folder, to see what an export left there.
    fn around(&self) -> BTreeSet<PathBuf> {
        walkdir::WalkDir::new(self.folder.path())
            .into_iter()
            .filter_entry(|e| e.path() != self.path("ada"))
            .map(|e| e.unwrap().into_path())
            .collect()
    }
}

/// The owner's Git: with settings, a name and an address that must never show up in a share.
fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=private-git-name",
            "-c",
            "user.email=private@example.org",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned()
}

/// Every file below a folder with its content, or where it links to.
fn look(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    walkdir::WalkDir::new(folder)
        .into_iter()
        .map(|entry| entry.unwrap())
        .filter(|entry| !entry.file_type().is_dir())
        .map(|entry| {
            let content = match entry.path_is_symlink() {
                true => std::fs::read_link(entry.path())
                    .unwrap()
                    .as_os_str()
                    .as_bytes()
                    .to_vec(),
                false => std::fs::read(entry.path()).unwrap(),
            };
            (
                entry.path().strip_prefix(folder).unwrap().to_owned(),
                content,
            )
        })
        .collect()
}

/// Everything in a repository that anybody could get out of it: all objects, all names, all messages.
fn all_objects(repository: &Path) -> Vec<u8> {
    let output = Command::new("git")
        .current_dir(repository)
        .args(["cat-file", "--batch-all-objects", "--batch"])
        .output()
        .unwrap();
    assert!(output.status.success());
    output.stdout
}

fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

fn kinds<'a>(review: &'a Review, kind: &str) -> Vec<&'a str> {
    let warnings = review.warnings.iter().filter(|w| w.kind == kind);
    warnings
        .map(|w| w.path.as_deref().unwrap_or_default())
        .collect()
}

fn warning<'a>(review: &'a Review, kind: &str, path: &str) -> &'a Warning {
    review
        .warnings
        .iter()
        .find(|w| w.kind == kind && w.path.as_deref() == Some(path))
        .unwrap_or_else(|| panic!("no {kind} for {path} in {:#?}", review.warnings))
}

const SIMPLE: &str = "schema = 1\nname = \"Animation studio\"\nbuild = \"1.0\"\n";

const STUDIO: &str = r#"# private-comment: ask my doctor about this
schema = 1
name = "Animation studio"
build = "1.0"
imports = ["shortcuts.toml"]

[account]
name = "private-login"
full-name = "Private Name"

[appearance]
wallpaper = { file = "assets/harbor.jpg", fit = "fit" }

[software]
apps = [
  "firefox",   # private-remark
]

[services]
printing = true
tailscale = true

[system]
time-zone = "Europe/Vienna"

[network]
certificates = ["hosts/secretlaptop/office.pem"]

[keep]
folders = [
  "~/Documents",
  "~/.thunderbird",
  "~/.vault-of-ada",
  "~/Projects/film",
  "~/Projects/telling-client",
]

[files]
"~/Projects/film" = { include = true }
"~/Projects/film/contract.pdf" = { include = false }
"~/.vault-of-ada" = { include = true, encrypted = true }
"~/Letters/private-letter.txt" = { include = true, encrypted = true }
"~/test.txt" = { include = true }

[storage]
versions-days = 13

[git]
private = "git@github.com:private-account/desk.git"

[[wifi]]
name = "private-network"
password = "private-wifi-secret"
"#;

/// What acceptance test 18 plants, and more of the kind.
fn studio() -> Computer {
    let ada = Computer::new(STUDIO);
    ada.profile(
        "shortcuts.toml",
        "# private-comment\n[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n",
    );
    ada.profile("assets/harbor.jpg", b"\xff\xd8 the harbor");
    ada.profile(
        "flake.lock",
        r#"{ "nodes": { "root": {} }, "root": "root", "version": 7 }"#,
    );
    ada.profile(
        "hosts/secretlaptop/doma.toml",
        "[software]\napps = [\"blender\"]\n\n[appearance]\nwallpaper = { file = \"assets/small.jpg\", fit = \"fill\" }\n",
    );
    ada.profile(
        "hosts/secretlaptop/assets/small.jpg",
        b"\xff\xd8 the small harbor",
    );
    ada.profile(
        "hosts/secretlaptop/office.pem",
        "-----BEGIN CERTIFICATE-----\n",
    );
    ada.profile(
        "hosts/secretlaptop/hardware.toml",
        "platform = \"x86_64-linux\"\n# private-serial\n",
    );
    ada.profile(
        "hosts/otherbox/doma.toml",
        "[software]\napps = [\"steam\"]\n",
    );
    ada.profile(
        "secrets/private-wifi-secret.age",
        "age-encryption.org/v1 private-ciphertext",
    );
    ada.profile("secrets/keys.toml", "private-public-key");
    ada.profile(
        "home/Projects/film/cut.txt",
        "as it was at the last commit: private-old-cut",
    );

    // A file that was deleted and is still in the history.
    let profile = ada.path("ada/.config/doma");
    let deleted = ada.profile("home/private-diary.txt", "private-diary-text");
    git(&profile, &["init", "-q", "-b", "main"]);
    git(&profile, &["add", "-A"]);
    git(&profile, &["commit", "-q", "-m", "private-message"]);
    std::fs::remove_file(deleted).unwrap();

    // A folder that is a repository itself, with a past.
    ada.home("Projects/film/cut.txt", "the first cut: private-first-cut");
    let film = ada.path("ada/Projects/film");
    git(&film, &["init", "-q", "-b", "main"]);
    git(&film, &["add", "-A"]);
    git(&film, &["commit", "-q", "-m", "private-film-message"]);
    ada.home("Projects/film/cut.txt", "the final cut");
    ada.home("Projects/film/.hidden/notes", "hidden files count, too");
    ada.home("Projects/film/part/scene.txt", "one");
    git(&film.join("part"), &["init", "-q"]);
    let render = ada.home("Projects/film/render.sh", "#!/bin/sh\n");
    std::fs::set_permissions(render, PermissionsExt::from_mode(0o755)).unwrap();
    symlink("cut.txt", film.join("latest")).unwrap();
    ada.home("Projects/film/contract.pdf", "private-contract");
    ada.home("test.txt", "just a test\n");

    ada.home(".vault-of-ada/credentials", "private-vault");
    ada.home("Letters/private-letter.txt", "private-letter-text");
    ada.home("Projects/telling-client/plan.txt", "private-plan");
    ada.home("private-unlisted.txt", "private-unlisted-text");
    ada.home(".config/browser/session.json", "private-session");
    ada.home(".thunderbird/mail", "private-mail");
    ada
}

/// None of these may be in any share, whatever its form.
const PLANTED: &[&str] = &[
    "private",
    "Vienna",
    "versions-days",
    "vault-of-ada",
    "telling-client",
    "contract",
    "Letters",
    "diary",
    "session",
    "secretlaptop",
    "otherbox",
    "steam",
    "hardware",
    "x86_64",
    "secrets",
    "example.org",
    "encrypted",
    "AGE-SECRET",
];

/// The files of the share, wherever files can go along.
fn film() -> BTreeMap<PathBuf, Vec<u8>> {
    [
        (
            "home/Projects/film/.hidden/notes",
            "hidden files count, too",
        ),
        ("home/Projects/film/cut.txt", "the final cut"),
        ("home/Projects/film/latest", "cut.txt"),
        ("home/Projects/film/part/scene.txt", "one"),
        ("home/Projects/film/render.sh", "#!/bin/sh\n"),
        ("home/test.txt", "just a test\n"),
    ]
    .map(|(path, content)| (path.into(), content.into()))
    .into()
}

const SHARED: &str = r#"schema = 1
name = "Animation studio"
build = "1.0"

[appearance]
wallpaper = { file = "assets/small.jpg", fit = "fill" }

[software]
apps = [
  "blender",
  "firefox",
]

[services]
printing = true
tailscale = true

[network]
certificates = [
  "assets/office.pem",
]

[keep]
folders = [
  "~/.thunderbird",
  "~/Documents",
  "~/Projects/film",
]

[files]
"~/Projects/film" = { include = true }
"~/test.txt" = { include = true }

[[shortcut]]
keys = "Super+B"
open = "blender"
"#;

fn from_the_laptop(ada: &Computer, form: Form) -> Request {
    Request {
        computer: Some("secretlaptop".into()),
        ..ada.request(form)
    }
}

#[test]
fn nothing_personal_in_a_share_in_any_form() {
    let ada = studio();
    let mut everything: BTreeMap<PathBuf, Vec<u8>> = film();
    everything.insert("doma.toml".into(), SHARED.into());
    everything.insert(
        "assets/small.jpg".into(),
        b"\xff\xd8 the small harbor".to_vec(),
    );
    everything.insert(
        "assets/office.pem".into(),
        "-----BEGIN CERTIFICATE-----\n".into(),
    );
    everything.insert(
        "flake.lock".into(),
        std::fs::read(ada.path("ada/.config/doma/flake.lock")).unwrap(),
    );
    let clean = |what: &[u8]| {
        for planted in PLANTED {
            assert!(!holds(what, planted), "{planted} is in the share");
        }
    };
    let clean_folder = |folder: &Path| {
        for (path, content) in look(folder) {
            clean(path.as_os_str().as_bytes());
            clean(&content);
        }
    };

    // Git
    let ready = review(from_the_laptop(&ada, Form::Git), &mut go_on).unwrap();
    let published = ready.to_git(&ada.target(), &mut go_on).unwrap();
    let host = ada.path("host/public.git");
    clean(&all_objects(&host));
    clean_folder(&host.join("refs"));
    git(
        ada.folder.path(),
        &["clone", "-q", host.to_str().unwrap(), "clone"],
    );
    let mut cloned = look(&ada.path("clone"));
    cloned.retain(|path, _| !path.starts_with(".git"));
    assert_eq!(cloned, everything);
    let mode = |path| std::fs::metadata(path).unwrap().permissions().mode() & 0o111;
    assert_ne!(mode(ada.path("clone/home/Projects/film/render.sh")), 0);
    assert_eq!(git(&host, &["rev-list", "--all", "--count"]), "1");
    assert_eq!(git(&host, &["rev-parse", "main"]), published.commit);

    // Folder
    let ready = review(from_the_laptop(&ada, Form::Folder), &mut go_on).unwrap();
    ready
        .to_folder(&ada.path("out/folder"), &mut go_on)
        .unwrap_err();
    std::fs::create_dir(ada.path("out")).unwrap();
    ready
        .to_folder(&ada.path("out/folder"), &mut go_on)
        .unwrap();
    assert_eq!(look(&ada.path("out/folder")), everything);
    clean_folder(&ada.path("out"));
    assert_ne!(mode(ada.path("out/folder/home/Projects/film/render.sh")), 0);

    // Bundle, and the image that carries the same
    for form in [Form::Bundle, Form::Image] {
        let ready = review(from_the_laptop(&ada, form), &mut go_on).unwrap();
        let file = ada.path(format!("{form:?}.doma"));
        ready.to_bundle(&file, &mut go_on).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        clean(&bytes);
        let into = ada.path(format!("{form:?}"));
        bundle::unpack(&bytes[..], &into, &mut go_on).unwrap();
        assert_eq!(look(&into), everything);
    }

    // Single file: the setup alone
    let ready = review(from_the_laptop(&ada, Form::SingleFile), &mut go_on).unwrap();
    let text = ready.to_single_file(Some(&ada.path("doma.toml"))).unwrap();
    assert_eq!(
        std::fs::read_to_string(ada.path("doma.toml")).unwrap(),
        text
    );
    clean(text.as_bytes());
    for left in ["film", "test.txt", "wallpaper", ".jpg"] {
        assert!(!holds(text.as_bytes(), left), "{left}");
    }
    assert!(text.contains("blender") && text.contains("~/Documents"));
    assert!(ready.files.iter().all(|f| f.path == "doma.toml"));

    // The review said all of that before.
    let ready = review(from_the_laptop(&ada, Form::Git), &mut go_on).unwrap();
    let listed: Vec<&str> = ready.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        listed,
        [
            "assets/office.pem",
            "assets/small.jpg",
            "doma.toml",
            "flake.lock",
            "~/Projects/film/.hidden/notes",
            "~/Projects/film/cut.txt",
            "~/Projects/film/latest",
            "~/Projects/film/part/scene.txt",
            "~/Projects/film/render.sh",
            "~/test.txt",
        ]
    );
    assert_eq!(ready.toml, SHARED);
    assert_eq!(ready.gone, [""; 0]);
    assert!(kinds(&ready, "large").is_empty() && kinds(&ready, "looks-secret").is_empty());

    // Doma warns about both, and doesn't stop you.
    ada.home("Projects/film/.env", "KEY=1\n");
    ada.home("Projects/film/raw.mov", vec![9; 11_000_000]);
    let ready = review(from_the_laptop(&ada, Form::Git), &mut go_on).unwrap();
    assert_eq!(kinds(&ready, "looks-secret"), ["~/Projects/film/.env"]);
    assert_eq!(kinds(&ready, "large"), ["~/Projects/film/raw.mov"]);
    assert!(
        warning(&ready, "large", "~/Projects/film/raw.mov")
            .text
            .contains("11 MB"),
        "{:?}",
        ready.warnings
    );
    let second = ready.to_git(&ada.target(), &mut go_on).unwrap();
    assert!(second.new);
    let objects = git(&host, &["ls-tree", "-r", "--name-only", "main"]);
    assert!(objects.contains("film/.env") && objects.contains("film/raw.mov"));

    // The limit is one of Git hosts. A bundle can have any size.
    let ready = review(from_the_laptop(&ada, Form::Bundle), &mut go_on).unwrap();
    assert!(kinds(&ready, "large").is_empty());
    assert_eq!(kinds(&ready, "looks-secret"), ["~/Projects/film/.env"]);
}

#[test]
fn every_form_opens_as_the_same_snapshot() {
    let ada = studio();
    // A release that pins its own versions.
    std::fs::remove_file(ada.path("ada/.config/doma/flake.lock")).unwrap();
    let ready = |form| review(from_the_laptop(&ada, form), &mut go_on).unwrap();
    let store = ada.path("store");
    let reviewed = ready(Form::Folder)
        .snapshot(&store, &Default::default())
        .unwrap();
    ready(Form::Folder)
        .to_folder(&ada.path("folder"), &mut go_on)
        .unwrap();
    ready(Form::Bundle)
        .to_bundle(&ada.path("studio.doma"), &mut go_on)
        .unwrap();
    let published = ready(Form::Git).to_git(&ada.target(), &mut go_on).unwrap();

    let sources = [
        ada.path("folder").to_str().unwrap().to_owned(),
        ada.path("studio.doma").to_str().unwrap().to_owned(),
    ];
    let mut sources: Vec<doma_snapshot::Source> = sources
        .iter()
        .map(|s| doma_snapshot::parse_source(s).unwrap())
        .collect();
    sources.push(doma_snapshot::Source::Repository {
        url: ada.path("host/public.git").to_str().unwrap().into(),
        revision: Some(published.commit),
        entry: None,
    });
    let snapshots: Vec<_> = sources
        .iter()
        .map(|source| doma_snapshot::resolve(source, None, None, &store).unwrap())
        .collect();
    let setup = &snapshots[0].setup;
    assert_eq!(setup.software.apps, ["blender", "firefox"]);
    assert_eq!(setup.shortcuts[0].keys, "Super+B");
    assert_eq!(
        setup.appearance.wallpaper.as_ref().unwrap().file,
        "assets/small.jpg"
    );
    for snapshot in &snapshots {
        assert_eq!(snapshot.id, reviewed.id);
        assert_eq!(snapshot.setup, *setup);
    }
}

/// "If anything changed between review and export, refuse", for everything that can change and every way out.
#[test]
fn what_changed_since_the_review_is_not_shared() {
    type Change = fn(&Computer);
    let changes: &[(&str, Change)] = &[
        // The same length and time: only the content tells.
        ("~/Projects/film/cut.txt", |ada| {
            let path = ada.path("ada/Projects/film/cut.txt");
            let time = std::fs::metadata(&path).unwrap().modified().unwrap();
            std::fs::write(&path, "the FINAL cut").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(time)
                .unwrap();
        }),
        ("~/Projects/film/cut.txt", |ada| {
            ada.home("Projects/film/cut.txt", "a longer final cut");
        }),
        ("~/Projects/film/new.txt", |ada| {
            ada.home("Projects/film/new.txt", "nobody has seen this");
        }),
        ("~/Projects/film/cut.txt", |ada| {
            std::fs::remove_file(ada.path("ada/Projects/film/cut.txt")).unwrap();
        }),
        // It would now lead to something that was never included.
        ("~/Projects/film/cut.txt", |ada| {
            let path = ada.path("ada/Projects/film/cut.txt");
            std::fs::remove_file(&path).unwrap();
            symlink(ada.path("ada/private-unlisted.txt"), path).unwrap();
        }),
        ("~/Projects/film/latest", |ada| {
            let path = ada.path("ada/Projects/film/latest");
            std::fs::remove_file(&path).unwrap();
            symlink("part", path).unwrap();
        }),
        ("~/Projects/film/render.sh", |ada| {
            let path = ada.path("ada/Projects/film/render.sh");
            std::fs::set_permissions(path, PermissionsExt::from_mode(0o644)).unwrap();
        }),
        // A folder above it is swapped for a link.
        ("~/Projects/film/.hidden/notes", |ada| {
            let film = ada.path("ada/Projects/film");
            std::fs::rename(&film, ada.path("ada/moved")).unwrap();
            symlink(ada.path("ada/moved"), film).unwrap();
        }),
        ("doma.toml", |ada| {
            ada.profile(
                "shortcuts.toml",
                "[[shortcut]]\nkeys = \"Super+B\"\nrun = \"evil\"\n",
            );
        }),
        ("~/test.txt", |ada| {
            let encrypted = STUDIO.replace(
                "\"~/test.txt\" = { include = true }",
                "\"~/test.txt\" = { include = true, encrypted = true }",
            );
            ada.profile("doma.toml", encrypted);
        }),
        ("assets/small.jpg", |ada| {
            ada.profile(
                "hosts/secretlaptop/assets/small.jpg",
                b"\xff\xd8 the SMALL harbor",
            );
        }),
        ("flake.lock", |ada| {
            ada.profile(
                "flake.lock",
                r#"{ "nodes": { "root": { } }, "root": "root", "version": 7 }"#,
            );
        }),
        ("flake.lock", |ada| {
            std::fs::remove_file(ada.path("ada/.config/doma/flake.lock")).unwrap();
        }),
    ];
    for (path, change) in changes {
        let ada = studio();
        let target = ada.target();
        let ready: Vec<Review> = [Form::Git, Form::Folder, Form::Bundle]
            .map(|form| review(from_the_laptop(&ada, form), &mut go_on).unwrap())
            .into();
        change(&ada);
        let before = ada.around();
        for ready in ready {
            let error = match ready.form {
                Form::Git => ready.to_git(&target, &mut go_on).map(|_| ()),
                Form::Folder => ready.to_folder(&ada.path("folder"), &mut go_on),
                _ => ready.to_bundle(&ada.path("bundle.doma"), &mut go_on),
            }
            .unwrap_err();
            let Error::Changed(paths) = &error else {
                panic!("{path}, {:?}: {error}", ready.form);
            };
            assert!(
                paths.iter().any(|p| p == path),
                "{path}, {:?}: {paths:?}",
                ready.form
            );
            assert!(error.to_string().contains("Nothing was shared."), "{error}");
        }
        // Nothing is left behind, neither a file nor a version on the host.
        assert_eq!(ada.around(), before, "{path}");
        assert_eq!(git(&ada.path("host/public.git"), &["for-each-ref"]), "");
    }
    // The single file has nothing but the setup.
    let ada = studio();
    let ready = review(from_the_laptop(&ada, Form::SingleFile), &mut go_on).unwrap();
    ada.profile("shortcuts.toml", "");
    let error = ready.to_single_file(None).unwrap_err();
    assert!(matches!(error, Error::Changed(paths) if paths == ["doma.toml"]));
}

#[test]
fn an_untouched_review_can_be_used_again_and_gives_the_same() {
    let ada = studio();
    let ready = review(from_the_laptop(&ada, Form::Bundle), &mut go_on).unwrap();
    ready.to_bundle(&ada.path("a.doma"), &mut go_on).unwrap();
    // Touching a file changes nothing about it.
    let test = ada.path("ada/test.txt");
    std::fs::File::options()
        .write(true)
        .open(test)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    ready.to_bundle(&ada.path("b.doma"), &mut go_on).unwrap();
    let read = |name| std::fs::read(ada.path(name)).unwrap();
    assert_eq!(read("a.doma"), read("b.doma"));
    let again = review(from_the_laptop(&ada, Form::Bundle), &mut go_on).unwrap();
    assert_eq!(ready.id, again.id);
    ada.home("test.txt", "just a TEST\n");
    let changed = review(from_the_laptop(&ada, Form::Bundle), &mut go_on).unwrap();
    assert_ne!(ready.id, changed.id);
}

#[test]
fn a_review_counts_only_for_its_own_form() {
    let ada = studio();
    let ready = review(from_the_laptop(&ada, Form::Folder), &mut go_on).unwrap();
    // A Git host has limits that this review said nothing about.
    assert!(matches!(
        ready.to_git(&ada.target(), &mut go_on),
        Err(Error::Refused(_))
    ));
    assert!(matches!(
        ready.to_bundle(&ada.path("x"), &mut go_on),
        Err(Error::Refused(_))
    ));
    assert!(matches!(ready.to_single_file(None), Err(Error::Refused(_))));
}

#[test]
fn a_shared_version_carries_a_name_and_nothing_else_personal() {
    let ada = studio();
    let published = ada_publishes(&ada);
    let host = ada.path("host/public.git");
    assert_eq!(
        git(&host, &["cat-file", "commit", &published.commit]),
        format!(
            "tree {}\nauthor Ada Lovelace <> 1800000000 +0000\ncommitter Ada Lovelace <> 1800000000 +0000\n\nAnimation studio",
            git(&host, &["rev-parse", "main^{tree}"])
        )
    );
    assert_eq!((published.branch.as_str(), published.new), ("main", true));
    // Nobody else can open a folder on this computer.
    assert_eq!(published.link, None);

    // The same content is the same version.
    let again = ada_publishes(&ada);
    assert_eq!(
        (again.commit.as_str(), again.new),
        (published.commit.as_str(), false)
    );

    // One commit for each version after that, with a message of its own if there is one.
    ada.home("test.txt", "another test\n");
    let target = GitTarget {
        message: Some("  Brighter titles\n\nand more  ".into()),
        ..ada.target()
    };
    let ready = review(from_the_laptop(&ada, Form::Git), &mut go_on).unwrap();
    let second = ready.to_git(&target, &mut go_on).unwrap();
    assert_eq!(
        git(&host, &["rev-list", "main"]),
        format!("{}\n{}", second.commit, published.commit)
    );
    assert_eq!(
        git(&host, &["log", "-1", "--format=%B", "main"]),
        "Brighter titles\n\nand more"
    );
    // The link that was sent before still opens what it did.
    assert_eq!(
        git(
            &host,
            &["show", &format!("{}:home/test.txt", published.commit)]
        ),
        "just a test"
    );
    // The host keeps nothing that isn't part of a version.
    git(&host, &["fsck", "--strict", "--no-dangling"]);
    assert_eq!(
        git(&host, &["for-each-ref", "--format=%(refname)"]),
        "refs/heads/main"
    );
}

fn ada_publishes(ada: &Computer) -> Published {
    review(from_the_laptop(ada, Form::Git), &mut go_on)
        .unwrap()
        .to_git(&ada.target(), &mut go_on)
        .unwrap()
}

#[test]
fn the_name_comes_from_the_request_or_the_profile_and_is_in_the_review() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[account]\nname = \"ada\"\nfull-name = \"Ada King\"\n"
    ));
    let with = |name: Option<&str>| Request {
        author: name.map(Into::into),
        ..ada.request(Form::Git)
    };
    let ready = review(with(None), &mut go_on).unwrap();
    assert!(
        ready
            .setup
            .contains(&"Your name on the commit: Ada King".to_owned()),
        "{:?}",
        ready.setup
    );
    let published = ready.to_git(&ada.target(), &mut go_on).unwrap();
    let host = ada.path("host/public.git");
    assert_eq!(
        git(
            &host,
            &["log", "-1", "--format=%an|%ae|%cn|%ce", &published.commit]
        ),
        "Ada King||Ada King|"
    );

    // Whatever Git can't take in a name is left out, and can't become a line of its own.
    ada.home("x", "");
    let ready = review(with(Some("Ada\nauthor <evil@example.org> 0")), &mut go_on).unwrap();
    assert!(
        ready
            .setup
            .contains(&"Your name on the commit: Ada author evil@example.org 0".to_owned())
    );

    // A name that is none: the review works, and says what is needed when it counts.
    let ready = review(with(Some(" <> ")), &mut go_on).unwrap();
    let error = ready.to_git(&ada.target(), &mut go_on).unwrap_err();
    assert!(
        error.to_string().contains("Enter it in your profile"),
        "{error}"
    );
    // No other form knows it.
    assert!(
        ada.review(Form::Bundle)
            .setup
            .iter()
            .all(|line| !line.contains("Ada"))
    );
}

#[test]
fn another_computer_shares_on_top() {
    let ada = studio();
    let first = ada_publishes(&ada);
    // A second computer has never seen the public repository.
    let elsewhere = GitTarget {
        repository: ada.path("ada/.local/state/doma/shared-elsewhere"),
        ..ada.target()
    };
    let ready = review(from_the_laptop(&ada, Form::Git), &mut go_on).unwrap();
    let same = ready.to_git(&elsewhere, &mut go_on).unwrap();
    assert_eq!(
        (same.commit.as_str(), same.new),
        (first.commit.as_str(), false)
    );
    ada.home("test.txt", "from elsewhere");
    let ready = review(from_the_laptop(&ada, Form::Git), &mut go_on).unwrap();
    let second = ready.to_git(&elsewhere, &mut go_on).unwrap();
    // And the first one notices.
    ada.home("test.txt", "and back");
    let third = ada_publishes(&ada);
    assert_eq!(
        git(&ada.path("host/public.git"), &["rev-list", "main"]),
        [third.commit, second.commit, first.commit].join("\n")
    );
}

#[test]
fn the_branch_is_the_one_that_the_repository_opens_with() {
    let ada = Computer::new(SIMPLE);
    git(
        ada.folder.path(),
        &["init", "-q", "--bare", "-b", "trunk", "host/public.git"],
    );
    // The host put something there when the repository was made.
    git(
        ada.folder.path(),
        &["clone", "-q", "host/public.git", "clone"],
    );
    ada.write("clone/README.md", "hello");
    git(&ada.path("clone"), &["add", "-A"]);
    git(&ada.path("clone"), &["commit", "-q", "-m", "first"]);
    git(&ada.path("clone"), &["push", "-q", "origin", "trunk"]);
    let published = ada.publish();
    assert_eq!(published.branch, "trunk");
    let host = ada.path("host/public.git");
    // Nothing that was public before is lost, and the version holds only what was reviewed.
    assert_eq!(git(&host, &["rev-list", "--count", "trunk"]), "2");
    assert_eq!(
        git(&host, &["ls-tree", "-r", "--name-only", "trunk"]),
        "doma.toml"
    );
}

#[test]
fn a_share_never_goes_to_the_private_repository() {
    let ada = studio();
    let refused = |target: &GitTarget| {
        let ready = review(from_the_laptop(&ada, Form::Git), &mut go_on).unwrap();
        let error = ready.to_git(target, &mut go_on).unwrap_err();
        assert!(error.to_string().contains("private repository"), "{error}");
    };
    // By its address, however it is written.
    for address in [
        "git@github.com:private-account/desk.git",
        "https://github.com/private-account/desk",
        "ssh://git@github.com/Private-Account/desk.git",
    ] {
        refused(&GitTarget {
            remote: Some(address.into()),
            ..ada.target()
        });
    }
    // By its content, under an address nobody would recognize.
    let profile = ada.path("ada/.config/doma");
    git(
        ada.folder.path(),
        &["init", "-q", "--bare", "-b", "main", "host/desk.git"],
    );
    git(
        &profile,
        &[
            "push",
            "-q",
            ada.path("host/desk.git").to_str().unwrap(),
            "main",
        ],
    );
    let before = git(&ada.path("host/desk.git"), &["rev-parse", "main"]);
    refused(&GitTarget {
        remote: Some(ada.path("host/desk.git").to_str().unwrap().into()),
        ..ada.target()
    });
    assert_eq!(
        git(&ada.path("host/desk.git"), &["rev-parse", "main"]),
        before
    );
}

/// With one computer and no secrets, a private repository looks like a public one. Its commits still give it away.
#[test]
fn a_plain_private_repository_is_recognized_too() {
    let ada = Computer::new(SIMPLE);
    let target = ada.target();
    let profile = ada.path("ada/.config/doma");
    git(&profile, &["init", "-q", "-b", "main"]);
    git(&profile, &["add", "-A"]);
    git(&profile, &["commit", "-q", "-m", "private-message"]);
    let remote = target.remote.clone().unwrap();
    git(&profile, &["push", "-q", &remote, "main"]);
    ada.profile("doma.toml", format!("{SIMPLE}# edited\n"));
    let error = ada
        .review(Form::Git)
        .to_git(&target, &mut go_on)
        .unwrap_err();
    assert!(error.to_string().contains("private repository"), "{error}");
    assert_eq!(
        git(Path::new(&remote), &["rev-parse", "main"]),
        git(&profile, &["rev-parse", "main"])
    );

    // If the profile's history can't be read, nobody knows, and nothing is sent.
    std::fs::write(profile.join(".git/HEAD"), "broken").unwrap();
    let error = ada
        .review(Form::Git)
        .to_git(&target, &mut go_on)
        .unwrap_err();
    assert!(error.to_string().contains("can't tell"), "{error}");
}

#[test]
fn addresses_that_would_run_something_are_refused() {
    let ada = Computer::new(SIMPLE);
    let witness = ada.path("witness");
    for address in [
        format!("ext::sh -c touch% {}", witness.display()),
        format!("--upload-pack=touch {}", witness.display()),
        "-oProxyCommand=touch:x".into(),
        "file::x".into(),
    ] {
        let target = GitTarget {
            remote: Some(address.clone()),
            ..ada.target()
        };
        ada.review(Form::Git)
            .to_git(&target, &mut go_on)
            .unwrap_err();
        assert!(!witness.exists(), "{address}");
    }
}

#[test]
fn a_host_that_refuses_is_quoted() {
    let ada = Computer::new(SIMPLE);
    let target = ada.target();
    // What GitHub does with files over 100 MB.
    let hook = ada.write(
        "host/public.git/hooks/pre-receive",
        "#!/bin/sh\necho 'error: File raw.mov is 150.00 MB; this exceeds the limit of 100.00 MB' >&2\nexit 1\n",
    );
    std::fs::set_permissions(hook, PermissionsExt::from_mode(0o755)).unwrap();
    let error = ada
        .review(Form::Git)
        .to_git(&target, &mut go_on)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("File raw.mov is 150.00 MB; this exceeds the limit"),
        "{error}"
    );
    assert!(!error.contains("remote:"), "{error}");

    let nowhere = GitTarget {
        remote: Some(ada.path("host/none.git").to_str().unwrap().into()),
        ..target
    };
    let error = ada
        .review(Form::Git)
        .to_git(&nowhere, &mut go_on)
        .unwrap_err()
        .to_string();
    assert!(error.contains("There is no repository at"), "{error}");
}

/// `git init --bare` on a server of one's own: it opens with `master`, and nobody has pushed that.
#[test]
fn a_repository_on_a_server_of_your_own_works_like_any_other() {
    for opens_with in ["main", "master", "trunk"] {
        let ada = Computer::new(SIMPLE);
        git(
            ada.folder.path(),
            &[
                "init",
                "-q",
                "--bare",
                &format!("--initial-branch={opens_with}"),
                "host/public.git",
            ],
        );
        let remote = ada.path("host/public.git");
        let first = ada.publish();
        ada.profile(
            "doma.toml",
            format!("{SIMPLE}\n[software]\napps = [\"gimp\"]\n"),
        );
        let second = ada.publish();
        assert!(second.new);
        // Nobody can find out about any other name, and versions stay in one place there, too.
        let branch = match opens_with {
            "trunk" => "main",
            other => other,
        };
        assert_eq!(second.branch, branch, "{opens_with}");
        assert_eq!(
            git(&remote, &["for-each-ref", "--format=%(refname)"]),
            format!("refs/heads/{branch}")
        );
        assert_eq!(
            git(&remote, &["rev-list", branch]),
            format!("{}\n{}", second.commit, first.commit)
        );
        if branch == opens_with {
            // Whoever has the address has the latest version.
            assert_eq!(git(&remote, &["rev-parse", "HEAD"]), second.commit);
        }
    }
}

/// The same over SSH, where a server doesn't tell which branch it would open with, and with a server that refuses.
/// Runs itself again with a stand-in for `ssh`, because the environment belongs to all tests of a program.
#[test]
fn a_share_goes_over_ssh() {
    const AGAIN: &str = "DOMA_TEST_SHARE_OVER_SSH";
    if std::env::var_os(AGAIN).is_none() {
        let programs = tempfile::tempdir().unwrap();
        let ssh = programs.path().join("ssh");
        // The last argument is the command for the server. `refuse` stands beside the repository if there is one.
        std::fs::write(
            &ssh,
            "#!/bin/sh\nunset GIT_PROTOCOL\nfor last; do :; done\ncase \"$last\" in *receive-pack*)\n  \
             if [ -e \"$DOMA_REFUSE\" ]; then cat \"$DOMA_REFUSE\" >&2; exit 1; fi;;\nesac\nexec sh -c \"$last\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&ssh, PermissionsExt::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "a_share_goes_over_ssh", "--nocapture"])
            .env(AGAIN, programs.path().join("refuse"))
            .env("PATH", format!("{}:{path}", programs.path().display()))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{said}");
        return;
    }

    let ada = Computer::new(SIMPLE);
    let remote = ada.path("host/public.git");
    git(
        ada.folder.path(),
        &["init", "-q", "--bare", "-b", "master", "host/public.git"],
    );
    let target = GitTarget {
        remote: Some(format!("ssh://git@host.example{}", remote.display())),
        ..ada.target()
    };
    let share = |apps: &str| {
        ada.profile(
            "doma.toml",
            format!("{SIMPLE}\n[software]\napps = [{apps}]\n"),
        );
        ada.review(Form::Git).to_git(&target, &mut go_on)
    };
    let first = share("").unwrap();
    let second = share("\"gimp\"").unwrap();
    assert_eq!(
        git(&remote, &["log", "--all", "--format=%H"]),
        format!("{}\n{}", second.commit, first.commit)
    );
    assert_eq!(git(&remote, &["rev-parse", "HEAD"]), second.commit);
    assert_eq!(second.branch, "master");
    let link = second.link.unwrap();
    assert!(link.ends_with(&format!("#{}", second.commit)), "{link}");
}

/// Another computer of the owner shares at the same moment: after this one asked for the last version, and before its own
/// arrived.
#[test]
fn two_computers_that_share_at_once_both_arrive() {
    let ada = studio();
    let first = ada_publishes(&ada);
    let hook = ada.write(
        "host/public.git/hooks/pre-receive",
        "#!/bin/sh\n[ -e raced ] && exit 0\ntouch raced\n\
         unset GIT_QUARANTINE_PATH GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES\n\
         export GIT_AUTHOR_NAME=x GIT_AUTHOR_EMAIL=x GIT_COMMITTER_NAME=x GIT_COMMITTER_EMAIL=x\n\
         git update-ref refs/heads/main \"$(git commit-tree -p main -m 'the other one' 'main^{tree}')\"\n",
    );
    std::fs::set_permissions(hook, PermissionsExt::from_mode(0o755)).unwrap();
    ada.home("Projects/film/cut.txt", "another cut");
    let second = ada_publishes(&ada);
    let remote = ada.path("host/public.git");
    let messages = git(&remote, &["log", "--format=%s", "main"]);
    assert_eq!(
        messages,
        "Animation studio\nthe other one\nAnimation studio"
    );
    assert_eq!(git(&remote, &["rev-parse", "main"]), second.commit);
    assert_eq!(git(&remote, &["rev-parse", "main~2"]), first.commit);
}

/// A host can be silent for as long as it likes.
#[test]
fn a_push_can_be_canceled_while_the_host_is_silent() {
    let ada = Computer::new(SIMPLE);
    let target = ada.target();
    let hook = ada.write(
        "host/public.git/hooks/pre-receive",
        "#!/bin/sh\ntouch started\nexec sleep 60\n",
    );
    std::fs::set_permissions(hook, PermissionsExt::from_mode(0o755)).unwrap();
    let started = ada.path("host/public.git/started");
    let begin = std::time::Instant::now();
    let error = ada
        .review(Form::Git)
        .to_git(&target, &mut |_| !started.exists())
        .unwrap_err();
    assert!(matches!(error, Error::Cancelled), "{error}");
    assert!(begin.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_repository_that_nobody_could_open_is_pointed_out() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[files]\n\"~/film\" = {{ include = true }}\n"
    ));
    for folder in 0..50 {
        ada.home(&format!("film/{folder}/0"), "");
        for file in 1..1000 {
            std::fs::File::create(ada.path(format!("ada/film/{folder}/{file}"))).unwrap();
        }
    }
    // With doma.toml, it is one too many.
    let ready = ada.review(Form::Git);
    let said: Vec<&str> = ready
        .warnings
        .iter()
        .filter(|w| w.kind == "too-much")
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(
        said,
        [
            "These are 50001 files, and Doma opens no repository with more than 50000. Exclude a folder, or share a bundle: it can have any size."
        ]
    );
    // Bundles have no such limit, and one file less is fine.
    assert!(kinds(&ada.review(Form::Bundle), "too-much").is_empty());
    std::fs::remove_file(ada.path("ada/film/0/0")).unwrap();
    assert!(kinds(&ada.review(Form::Git), "too-much").is_empty());
}

#[test]
fn without_a_host_the_version_stays_here() {
    let ada = Computer::new(SIMPLE);
    let target = GitTarget {
        remote: None,
        ..ada.target()
    };
    let first = ada.review(Form::Git).to_git(&target, &mut go_on).unwrap();
    ada.profile(
        "doma.toml",
        format!("{SIMPLE}\n[software]\napps = [\"gimp\"]\n"),
    );
    let second = ada.review(Form::Git).to_git(&target, &mut go_on).unwrap();
    assert_eq!(
        git(&target.repository, &["rev-list", "main"]),
        format!("{}\n{}", second.commit, first.commit)
    );
}

/// The settings of the owner's own Git must not reach the share: hooks, filters, signatures, or a name.
#[test]
fn the_owners_git_settings_have_no_say() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[files]\n\"~/site\" = {{ include = true }}\n"
    ));
    let witness = ada.path("witness");
    ada.home(
        "site/.gitattributes",
        "* text eol=crlf filter=evil\n*.txt export-ignore\n",
    );
    ada.home("site/.gitignore", "*\n");
    ada.home("site/a.txt", "one\r\ntwo\n");
    // Settings can also come from a folder that is shared.
    ada.home(
        "site/config",
        format!("[filter \"evil\"]\n\tclean = touch {}\n", witness.display()),
    );
    ada.publish();
    assert!(!witness.exists());
    let host = ada.path("host/public.git");
    assert_eq!(
        git(&host, &["ls-tree", "-r", "--name-only", "main"]),
        "doma.toml\nhome/site/.gitattributes\nhome/site/.gitignore\nhome/site/a.txt\nhome/site/config"
    );
    let output = Command::new("git")
        .current_dir(&host)
        .args(["cat-file", "blob", "main:home/site/a.txt"])
        .output()
        .unwrap();
    assert_eq!(output.stdout, b"one\r\ntwo\n");
}

#[test]
fn links_bring_nothing_along() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[files]\n\"~/site\" = {{ include = true }}\n\"~/shortcut\" = {{ include = true }}\n\"~/way/inside\" = {{ include = true }}\n"
    ));
    ada.home("site/index.html", "hi");
    ada.home("secret-client/plan.txt", "the plan");
    ada.home("secret-client/inside/plan.txt", "the plan");
    symlink(ada.path("ada/secret-client"), ada.path("ada/site/client")).unwrap();
    symlink("index.html", ada.path("ada/site/start")).unwrap();
    symlink("../site", ada.path("ada/site/self")).unwrap();
    symlink("secret-client/plan.txt", ada.path("ada/shortcut")).unwrap();
    symlink("secret-client", ada.path("ada/way")).unwrap();
    let ready = ada.review(Form::Folder);
    ready.to_folder(&ada.path("folder"), &mut go_on).unwrap();
    let shared = look(&ada.path("folder"));
    assert!(shared.values().all(|content| content != b"the plan"));
    assert_eq!(
        shared[Path::new("home/shortcut")],
        b"secret-client/plan.txt"
    );
    assert!(!shared.keys().any(|path| path.starts_with("home/way")));

    // The name of what isn't there goes along, and the review says so.
    assert_eq!(kinds(&ready, "name"), ["~/shortcut", "~/site/client"]);
    assert!(
        warning(&ready, "name", "~/shortcut")
            .text
            .contains("secret-client/plan.txt")
    );
    // What was meant can't be reached without following a link.
    assert!(
        warning(&ready, "stays-behind", "~/way/inside")
            .text
            .contains("link")
    );
    assert!(!ready.toml.contains("way"));
}

#[test]
fn the_closest_entry_wins() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[files]
"~/a" = {{ include = true }}
"~/a/b" = {{ include = false }}
"~/a/b/c" = {{ include = true }}
"~/a/b/c/d" = {{ include = true, encrypted = true }}
"~/a/b/c/d/e" = {{ include = true }}
"#
    ));
    for path in [
        "a/1",
        "a/b/2",
        "a/b/c/3",
        "a/b/c/d/4",
        "a/b/c/d/e/5",
        "ab/6",
        "a/bc/7",
    ] {
        ada.home(path, "x");
    }
    let ready = ada.review(Form::Folder);
    let home: Vec<&str> = ready
        .files
        .iter()
        .map(|f| f.path.as_str())
        .filter(|p| p.starts_with('~'))
        .collect();
    assert_eq!(home, ["~/a/1", "~/a/b/c/3", "~/a/b/c/d/e/5", "~/a/bc/7"]);
    // The entries that hold something back aren't named.
    assert!(ready.toml.contains("[files]\n\"~/a\" = { include = true }\n\"~/a/b/c\" = { include = true }\n\"~/a/b/c/d/e\" = { include = true }\n"), "{}", ready.toml);
}

#[test]
fn entries_whose_file_is_gone_are_named() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[files]
"~/film" = {{ include = true }}
"~/film/contract.pdf" = {{ include = false }}
"~/moved.txt" = {{ include = true }}
"~/key" = {{ include = true, encrypted = true }}
"#
    ));
    ada.home("film/cut.txt", "x");
    // `mv` doesn't know about entries. The contract would go along now, under its new name.
    ada.home("film/contract-signed.pdf", "x");
    let ready = ada.review(Form::Bundle);
    assert_eq!(ready.gone, ["~/film/contract.pdf", "~/key", "~/moved.txt"]);
    // They stay between the owner and Doma.
    for name in ["contract.pdf", "moved", "key"] {
        assert!(!ready.toml.contains(name), "{}", ready.toml);
    }
}

/// `mv` and a link in the old place, or a program that keeps the settings of others in one folder: the entry is still
/// there, and what it was made for goes along under another name.
#[test]
fn a_file_that_an_entry_keeps_back_only_under_its_old_name_is_pointed_out() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[files]
"~/Projects" = {{ include = true }}
"~/Projects/film/contract.pdf" = {{ include = false }}
"~/Projects/film/gone.pdf" = {{ include = false }}
"~/Projects/film/kept.pdf" = {{ include = false }}
"~/Projects/film-2026/kept.pdf" = {{ include = false }}
"~/dotfiles" = {{ include = true }}
"~/.config/mail/account" = {{ include = true, encrypted = true }}
"~/.config/mail/old" = {{ include = true, encrypted = true }}
"~/.config/mail/system" = {{ include = false }}
"#
    ));
    for name in ["contract.pdf", "kept.pdf", "cut.txt"] {
        ada.home(&format!("Projects/film-2026/{name}"), "x");
    }
    symlink("film-2026", ada.path("ada/Projects/film")).unwrap();
    ada.home("dotfiles/mail/account", "x");
    ada.home(".config/mail/rules", "x");
    for (name, target) in [
        ("account", "../../dotfiles/mail/account"),
        ("old", "../../dotfiles/mail/old"),
        ("system", "/etc/passwd"),
    ] {
        symlink(target, ada.path(format!("ada/.config/mail/{name}"))).unwrap();
    }
    let ready = ada.review(Form::Folder);
    assert_eq!(
        kinds(&ready, "elsewhere"),
        ["~/.config/mail/account", "~/Projects/film/contract.pdf"]
    );
    assert_eq!(
        warning(&ready, "elsewhere", "~/Projects/film/contract.pdf").text,
        "It leads to ~/Projects/film-2026/contract.pdf, and that goes along as it is. Exclude it there, too, if others shouldn't see it."
    );
    // Nobody knows where these two are now.
    assert_eq!(
        ready.gone,
        ["~/.config/mail/old", "~/Projects/film/gone.pdf"]
    );
    // Without files, there is nothing to warn about.
    assert!(kinds(&ada.review(Form::SingleFile), "elsewhere").is_empty());
}

/// docs/SECURITY.md: "Shares never contain secrets", and "The other person sees what is missing instead".
#[test]
fn passwords_in_addresses_stay_behind_and_are_named() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[network]
proxy = "http://amber:hunter2@proxy.example.org:3128"

[[nix.caches]]
url = "https://open.example.org"
key = "open.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="

[[nix.caches]]
url = "https://amber:hunter2@cache.example.org/desk"
key = "cache.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
"#
    ));
    for form in [
        Form::Git,
        Form::Folder,
        Form::Bundle,
        Form::SingleFile,
        Form::Image,
    ] {
        let ready = ada.review(form);
        assert!(ready.toml.contains("open.example.org"), "{}", ready.toml);
        for kept_back in ["hunter2", "amber", "cache.example.org", "proxy"] {
            assert!(!ready.toml.contains(kept_back), "{}", ready.toml);
        }
        assert_eq!(
            ready.missing,
            [
                "The proxy proxy.example.org:3128, because its address holds a password",
                "The package cache cache.example.org, because its address holds a password",
            ]
        );
    }
    ada.publish();
    assert!(!holds(
        &all_objects(&ada.path("host/public.git")),
        "hunter2"
    ));
}

/// A private fork, opened with a token. The lock file names its address again, twice.
#[test]
fn passwords_in_the_lock_file_stay_behind_too() {
    let ada = Computer::new(SIMPLE);
    let rev = "0123456789abcdef0123456789abcdef01234567";
    let lock = |fork: &str| {
        serde_json::to_string_pretty(&serde_json::json!({
            "nodes": {
                "doma": {
                    "locked": { "type": "git", "url": fork, "rev": rev },
                    "original": { "type": "git", "url": fork }
                },
                "tools": {
                    "locked": { "type": "git", "url": "ssh://git@example.org/tools", "rev": rev },
                    "original": { "type": "git", "url": "ssh://git@example.org/tools" }
                },
                "root": { "inputs": { "doma": "doma", "tools": "tools" } }
            },
            "root": "root",
            "version": 7
        }))
        .unwrap()
            + "\n"
    };
    ada.profile("flake.lock", lock("https://amber:hunter2@example.org/doma"));
    let ready = ada.review(Form::Folder);
    assert_eq!(
        ready.missing,
        ["The sign-in to example.org, where a locked version comes from"]
    );
    ready.to_folder(&ada.path("folder"), &mut go_on).unwrap();
    let without = lock("https://example.org/doma");
    let shared =
        |folder: &str| std::fs::read_to_string(ada.path(format!("{folder}/flake.lock"))).unwrap();
    assert_eq!(shared("folder"), without);
    // Without a password, nothing changes, not even a space.
    let odd = without.replace("  ", "\t");
    ada.profile("flake.lock", &odd);
    let ready = ada.review(Form::Folder);
    ready.to_folder(&ada.path("again"), &mut go_on).unwrap();
    assert_eq!(shared("again"), odd);
}

#[test]
fn a_wallpaper_of_your_own_is_pointed_out() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[appearance]\nwallpaper = {{ file = \"assets/family.jpg\", fit = \"fill\" }}\n"
    ));
    ada.profile("assets/family.jpg", b"\xff\xd8 the family");
    ada.write("pictures/harbor.jpg", b"\xff\xd8 the harbor");
    assert_eq!(
        kinds(&ada.review(Form::Git), "own-picture"),
        ["assets/family.jpg"]
    );
    // A single file can't carry it.
    let single = ada.review(Form::SingleFile);
    assert!(kinds(&single, "own-picture").is_empty());
    assert_eq!(single.missing, ["Your wallpaper"]);

    // One that came with Doma is everybody's, whatever it is called here.
    ada.profile("assets/family.jpg", b"\xff\xd8 the harbor");
    assert!(kinds(&ada.review(Form::Git), "own-picture").is_empty());
}

#[test]
fn what_the_setup_needs_is_named() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[services]
tailscale = true
printing = true

[files]
"~/bin/shared.sh" = {{ include = true }}

[[shortcut]]
keys = "Super+B"
run = "sh ~/bin/backup.sh && $HOME/bin/shared.sh ~/none"

[[startup]]
run = "'HOME-FOLDER/bin/hello' --quiet"
"#
    ));
    let profile = std::fs::read_to_string(ada.path("ada/.config/doma/doma.toml")).unwrap();
    let home = ada.path("ada").display().to_string();
    ada.profile("doma.toml", profile.replace("HOME-FOLDER", &home));
    for name in ["backup.sh", "shared.sh", "hello"] {
        ada.home(&format!("bin/{name}"), "#!/bin/sh\n");
    }
    let ready = ada.review(Form::Bundle);
    assert_eq!(
        ready.missing,
        [
            "A sign-in to Tailscale",
            "~/bin/backup.sh, which Super + B runs",
            "~/bin/hello, which Sign-in runs",
        ]
    );
    // Commands come first, and are shown as they are.
    assert!(ready.setup[0].contains("runs"), "{:#?}", ready.setup);
}

#[test]
fn names_that_say_something_are_pointed_out() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[account]
name = "alovelace"

[files]
"~/notes" = {{ include = true }}

[[shortcut]]
keys = "Super+B"
run = "ssh nautilus"
"#
    ));
    ada.profile("hosts/nautilus/doma.toml", "");
    ada.home("notes/for alovelace/1.txt", "x");
    ada.home("notes/for alovelace/2.txt", "x");
    ada.home("notes/nautilus-setup.txt", "x");
    ada.home("notes/nautiluses.txt", "x");
    symlink(
        ada.path("ada/notes/nautiluses.txt"),
        ada.path("ada/notes/link"),
    )
    .unwrap();
    let ready = ada.review(Form::Git);
    // Once for a folder, and only for whole words. A link says where the home folder is.
    assert_eq!(
        kinds(&ready, "name"),
        [
            "doma.toml",
            "~/notes/for alovelace",
            "~/notes/link",
            "~/notes/nautilus-setup.txt"
        ]
    );
    assert_eq!(
        warning(&ready, "name", "doma.toml").text,
        "The command “ssh nautilus” contains “nautilus”, the name of one of your computers."
    );
}

#[test]
fn names_in_addresses_and_kept_folders_are_pointed_out_too() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[network]
proxy = "http://nautilus:3128"

[keep]
folders = [
  "~/.config",
  "~/.config/nautilus-notes",
]

[[nix.caches]]
url = "http://192.168.0.4:5000"
key = "nautilus-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
"#
    ));
    ada.profile("hosts/nautilus/doma.toml", "");
    let ready = ada.review(Form::Git);
    let what = "contains “nautilus”, the name of one of your computers.";
    let said: Vec<&str> = ready
        .warnings
        .iter()
        .filter(|w| w.kind == "name")
        .map(|w| w.text.strip_suffix(what).unwrap_or(&w.text))
        .collect();
    assert_eq!(
        said,
        [
            "The address \"http://nautilus:3128\" ",
            "The folder to keep \"~/.config/nautilus-notes\" ",
            "The package cache \"http://192.168.0.4:5000\" ",
        ]
    );
}

#[test]
fn doma_keeps_its_own_folders_out_of_every_share() {
    for entry in [
        "~/",
        "~/.config",
        "~/.config/doma",
        "~/.config/doma/hosts",
        "~/.local",
        "~/.local/state/doma/key",
    ] {
        let ada = Computer::new(&format!(
            "{SIMPLE}\n[files]\n\"{entry}\" = {{ include = true }}\n"
        ));
        ada.profile(
            "hosts/nautilus/hardware.toml",
            "platform = \"x86_64-linux\"\n",
        );
        ada.profile("secrets/wifi.age", "ciphertext");
        ada.home(".config/app.conf", "a = 1\n");
        ada.home(".local/share/data", "x");
        let ready = ada.review(Form::Folder);
        ready.to_folder(&ada.path("folder"), &mut go_on).unwrap();
        for (path, content) in look(&ada.path("folder")) {
            let path = path.to_str().unwrap();
            assert!(
                !path.contains("nautilus") && !path.contains("secrets"),
                "{entry}: {path}"
            );
            assert!(
                !path.starts_with("home/.config/doma") && !path.contains("state/doma"),
                "{entry}: {path}"
            );
            assert!(!holds(&content, "AGE-SECRET-KEY"), "{entry}: {path}");
        }
        assert!(!kinds(&ready, "stays-behind").is_empty(), "{entry}");
    }
}

#[test]
fn what_cannot_go_along_is_said_and_stops_nothing() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[files]\n\"~/site\" = {{ include = true }}\n\"~/repo/.git\" = {{ include = true }}\n\"~/repo/a/.git/hooks\" = {{ include = true }}\n"
    ));
    ada.home("site/index.html", "hi");
    ada.home("repo/.git/config", "[core]\n");
    ada.home("repo/a/.git/hooks/pre-commit", "#!/bin/sh\n");
    let locked = ada.home("site/locked", "x");
    std::fs::set_permissions(&locked, PermissionsExt::from_mode(0o000)).unwrap();
    let shut = ada.path("ada/site/shut");
    std::fs::create_dir(&shut).unwrap();
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o000)).unwrap();
    // Reading it would wait forever.
    let pipe = ada.path("ada/site/pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    ada.home("site/GIT~1", "a name that Git takes for its own");
    ada.home("site/bare/HEAD", "ref: refs/heads/main\n");
    ada.home("site/bare/objects/x", "x");
    ada.home("site/bare/refs/x", "x");

    let ready = ada.review(Form::Git);
    assert_eq!(
        kinds(&ready, "stays-behind"),
        [
            "~/repo/.git",
            "~/repo/a/.git/hooks",
            "~/site/GIT~1",
            "~/site/locked",
            "~/site/pipe",
            "~/site/shut"
        ]
    );
    assert_eq!(kinds(&ready, "history"), ["~/site/bare"]);
    ready.to_git(&ada.target(), &mut go_on).unwrap();
    // Only Git has a problem with that name.
    let ready = ada.review(Form::Bundle);
    assert!(ready.files.iter().any(|f| f.path == "~/site/GIT~1"));
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o700)).unwrap();
}

#[test]
fn strange_names_arrive_as_they_are() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[files]\n\"~/odd\" = {{ include = true }}\n"
    ));
    let names: [&[u8]; 9] = [
        b"new\nline",
        b"\"quoted\"",
        b"back\\slash",
        b"caf\xe9",
        "caf\u{e9}".as_bytes(),
        b" spaces ",
        b"-rf",
        b"tab\there",
        b"M 100644 inline x",
    ];
    std::fs::create_dir(ada.path("ada/odd")).unwrap();
    for name in names {
        std::fs::write(ada.path("ada/odd").join(OsStr::from_bytes(name)), name).unwrap();
    }
    ada.review(Form::Folder)
        .to_folder(&ada.path("folder"), &mut go_on)
        .unwrap();
    ada.review(Form::Bundle)
        .to_bundle(&ada.path("a.doma"), &mut go_on)
        .unwrap();
    let bundle = std::fs::File::open(ada.path("a.doma")).unwrap();
    bundle::unpack(bundle, &ada.path("unpacked"), &mut go_on).unwrap();
    ada.publish();
    git(
        ada.folder.path(),
        &["clone", "-q", "host/public.git", "clone"],
    );
    for folder in ["folder", "unpacked", "clone"] {
        let odd = look(&ada.path(folder).join("home/odd"));
        assert_eq!(odd.len(), names.len(), "{folder}");
        for (path, content) in odd {
            assert_eq!(path.as_os_str().as_bytes(), content, "{folder}");
        }
    }
}

#[test]
fn other_files_go_along_once_and_encrypted() {
    let ada = studio();
    let key = ada.home(
        ".ssh/id_ed25519",
        "-----BEGIN OPENSSH PRIVATE KEY-----\nplanted\n",
    );
    std::fs::set_permissions(&key, PermissionsExt::from_mode(0o600)).unwrap();
    std::fs::create_dir(ada.path("ada/.ssh/empty")).unwrap();
    let before = look(&ada.path("ada"));
    let request = Request {
        other_files: vec![
            "~/.ssh".into(),
            "~/.config".into(),
            "~/.local/".into(),
            "~/Projects/film/.git".into(),
        ],
        passphrase: Some(SecretString::from("four words are better")),
        ..from_the_laptop(&ada, Form::Bundle)
    };
    let ready = review(request, &mut go_on).unwrap();
    assert!(
        ready
            .other_files
            .iter()
            .any(|f| f.path == "~/.ssh/id_ed25519")
    );
    // Encrypted, a key is where it should be.
    assert!(
        kinds(&ready, "looks-secret").is_empty(),
        "{:?}",
        ready.warnings
    );
    ready.to_bundle(&ada.path("move.doma"), &mut go_on).unwrap();
    let bytes = std::fs::read(ada.path("move.doma")).unwrap();
    for planted in PLANTED.iter().filter(|p| **p != "encrypted").chain(&[
        "planted",
        "id_ed25519",
        ".ssh",
        "four words",
    ]) {
        assert!(!holds(&bytes, planted), "{planted}");
    }
    // They were added just this once.
    assert_eq!(look(&ada.path("ada")), before);

    let open = |passphrase: &str| {
        bundle::unpack_other_files(
            std::fs::File::open(ada.path("move.doma")).unwrap(),
            Some(&SecretString::from(passphrase)),
            &ada.path("arrived"),
            &mut go_on,
        )
    };
    assert!(matches!(
        open("four words"),
        Err(bundle::Error::WrongPassphrase)
    ));
    open("four words are better").unwrap();
    let arrived = look(&ada.path("arrived"));
    let key = ada.path("arrived/.ssh/id_ed25519");
    assert_eq!(
        std::fs::metadata(&key).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(ada.path("arrived/.ssh/empty").is_dir());
    // The profile repository moves with its history and secrets, so that nothing is lost on the way.
    assert!(arrived.contains_key(Path::new(".config/doma/.git/HEAD")));
    assert!(arrived.contains_key(Path::new(".config/doma/secrets/keys.toml")));
    assert!(arrived.contains_key(Path::new("Projects/film/.git/HEAD")));
    // The key of a computer belongs to that computer (docs/SECURITY.md, "Secrets").
    assert!(
        !arrived
            .keys()
            .any(|path| path.starts_with(".local/state/doma"))
    );
    assert!(
        warning(&ready, "stays-behind", "~/.local/state/doma")
            .text
            .contains("key")
    );
}

/// docs/SHARING.md, "Moving to a new computer": all your files, without the temporary ones and what belongs to the old
/// computer.
#[test]
fn the_whole_home_folder_is_everything_you_keep() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[keep]
folders = [
  "~/Documents",
  "~/.local/share",
  "~/.local/state",
  "~/none",
  "~/shut/inside",
]

[files]
"~/Projects/film" = {{ include = true }}
"~/Letters/one.txt" = {{ include = true, encrypted = true }}
"~/Letters/two.txt" = {{ include = false }}
"#
    ));
    for path in [
        "Documents/plan.txt",
        ".local/share/app/data",
        ".local/bin/tool",
        "Projects/film/cut.txt",
        "Projects/other/cut.txt",
        "Letters/one.txt",
        "Letters/two.txt",
        ".cache/browser/junk",
        "scratch/tmp.bin",
        ".bashrc",
        ".mozilla/firefox/logins.json",
        "shut/inside/x",
        // An image or a bundle that is being written.
        "Documents/.doma-image-1/written.iso",
        "Documents/.doma-1.part",
    ] {
        ada.home(path, "x");
    }
    let shut = ada.path("ada/shut");
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o000)).unwrap();
    let everything = |ada: &Computer| Request {
        other_files: vec!["~/".into()],
        passphrase: Some(SecretString::from("p")),
        ..ada.request(Form::Image)
    };
    let ready = review(everything(&ada), &mut go_on).unwrap();
    let paths: Vec<&str> = ready.other_files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "~/.bashrc",
            "~/.config/doma/doma.toml",
            "~/.local/share/app/data",
            "~/.mozilla/firefox/logins.json",
            "~/Documents/plan.txt",
            "~/Letters/one.txt",
            "~/Projects/film/cut.txt",
        ]
    );
    // In case something of it matters after all.
    assert_eq!(
        warning(&ready, "stays-behind", "~/").text,
        "Only what you keep goes along. This doesn't, because the next restart clears it anyway: ~/.cache, ~/scratch, ~/.local/bin, ~/Letters/two.txt, ~/Projects/other."
    );
    assert_eq!(
        kinds(&ready, "stays-behind"),
        ["~/", "~/.local/state/doma", "~/shut/inside"]
    );
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o700)).unwrap();
    ready.to_bundle(&ada.path("move.doma"), &mut go_on).unwrap();

    // Whoever asks for a folder by its name gets it.
    let by_name = Request {
        other_files: vec!["~/scratch".into()],
        ..everything(&ada)
    };
    let ready = review(by_name, &mut go_on).unwrap();
    assert_eq!(ready.other_files[0].path, "~/scratch/tmp.bin");
}

/// The desktop goes on while somebody looks at the review, and an image takes a while to build.
#[test]
fn the_whole_home_folder_goes_along_as_it_is_by_then() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[keep]\nfolders = [\"~/Documents\"]\n[files]\n\"~/Films\" = {{ include = true }}\n"
    ));
    ada.home("Documents/plan.txt", "one");
    ada.home(".config/app/log", "one");
    ada.home(".config/app/gone", "x");
    ada.home("Films/film.txt", "a film");
    let request = Request {
        other_files: vec!["~/".into()],
        unencrypted: true,
        ..ada.request(Form::Image)
    };
    let ready = review(request, &mut go_on).unwrap();
    ada.home(".config/app/log", "one and two");
    ada.home(".config/app/new", "new");
    std::fs::remove_file(ada.path("ada/.config/app/gone")).unwrap();
    // That is where the image is put together: beside the place it goes to.
    let work = ada.path("ada/Documents/.doma-image-1");
    std::fs::create_dir(&work).unwrap();
    let file = work.join("export.doma");
    ready.to_bundle(&file, &mut go_on).unwrap();
    let into = ada.path("arrived");
    let bundle = std::fs::File::open(&file).unwrap();
    bundle::unpack_other_files(bundle, None, &into, &mut go_on).unwrap();
    let arrived = look(&into);
    let text = |path: &str| arrived.get(Path::new(path)).map(|text| &text[..]);
    assert_eq!(text("Documents/plan.txt"), Some(&b"one"[..]));
    assert_eq!(text(".config/app/log"), Some(&b"one and two"[..]));
    assert_eq!(text(".config/app/new"), Some(&b"new"[..]));
    assert_eq!(text(".config/app/gone"), None);
    let own = |path: &&PathBuf| path.to_string_lossy().contains(".doma-image");
    assert_eq!(arrived.keys().find(own), None);

    // What everybody can read is still exactly what was reviewed.
    ada.home("Films/film.txt", "b film!");
    let error = ready.to_bundle(&ada.path("b.doma"), &mut go_on);
    assert!(
        matches!(error, Err(Error::Changed(paths)) if paths == ["~/Films/film.txt"]),
        "only that one"
    );
}

#[test]
fn a_home_folder_that_is_kept_as_a_whole_leaves_out_what_programs_make_again() {
    let ada = Computer::new(&format!("{SIMPLE}\n[keep]\nfolders = [\"~/\"]\n"));
    for path in [
        ".cache/browser/junk",
        ".npm/x",
        ".local/share/Trash/files/old",
        "notes",
    ] {
        ada.home(path, "x");
    }
    let request = Request {
        other_files: vec!["~/".into(), "~/notes".into()],
        unencrypted: true,
        ..ada.request(Form::Bundle)
    };
    let ready = review(request, &mut go_on).unwrap();
    let paths: Vec<&str> = ready.other_files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "~/.config/doma/doma.toml",
            "~/.local/share/Trash/files/old",
            "~/notes"
        ]
    );
    assert_eq!(
        warning(&ready, "stays-behind", "~/").text,
        "Programs make this again, so it doesn't go along: ~/.cache, ~/.npm."
    );
}

#[test]
fn other_files_without_encryption_need_a_decision() {
    let ada = Computer::new(SIMPLE);
    ada.home(".ssh/id_ed25519", "-----BEGIN OPENSSH PRIVATE KEY-----\n");
    let request = |form| Request {
        other_files: vec!["~/.ssh/id_ed25519".into()],
        ..ada.request(form)
    };
    let refused = |request: Request| review(request, &mut go_on).unwrap_err().to_string();
    assert!(refused(request(Form::Bundle)).contains("Choose a passphrase"));
    let empty = Request {
        passphrase: Some(SecretString::from("")),
        ..request(Form::Bundle)
    };
    assert!(refused(empty).contains("Choose a passphrase"));
    // Everybody could read a repository, for good.
    for form in [Form::Git, Form::Folder, Form::SingleFile] {
        let open = Request {
            unencrypted: true,
            ..request(form)
        };
        assert!(refused(open).contains("only go along in a bundle or an image"));
    }
    let missing = Request {
        other_files: vec!["~/none".into()],
        unencrypted: true,
        ..request(Form::Bundle)
    };
    assert!(refused(missing).contains("There is no ~/none"));
    for path in ["/etc/passwd", "~/../x", "x"] {
        let outside = Request {
            other_files: vec![path.into()],
            unencrypted: true,
            ..request(Form::Bundle)
        };
        assert!(review(outside, &mut go_on).is_err(), "{path}");
    }

    // The owner has the last word, and hears what it means.
    let open = Request {
        unencrypted: true,
        ..request(Form::Bundle)
    };
    let ready = review(open, &mut go_on).unwrap();
    assert_eq!(kinds(&ready, "looks-secret"), ["~/.ssh/id_ed25519"]);
    assert_eq!(kinds(&ready, "unencrypted").len(), 1);
    let file = ada.path("open.doma");
    ready.to_bundle(&file, &mut go_on).unwrap();
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o077,
        0
    );
    bundle::unpack_other_files(
        std::fs::File::open(&file).unwrap(),
        None,
        &ada.path("arrived"),
        &mut go_on,
    )
    .unwrap();
    assert!(ada.path("arrived/.ssh/id_ed25519").exists());
}

#[test]
fn other_files_that_changed_are_not_shared_either() {
    let ada = Computer::new(SIMPLE);
    ada.home("photos/1.jpg", "one");
    let request = Request {
        other_files: vec!["~/photos".into()],
        passphrase: Some(SecretString::from("p")),
        ..ada.request(Form::Bundle)
    };
    let ready = review(request, &mut go_on).unwrap();
    ada.home("photos/2.jpg", "two");
    let error = ready
        .to_bundle(&ada.path("a.doma"), &mut go_on)
        .unwrap_err();
    assert!(
        matches!(&error, Error::Changed(paths) if paths.contains(&"~/photos/2.jpg".to_owned())),
        "{error}"
    );
    assert!(!ada.path("a.doma").exists());
}

#[test]
fn a_share_is_the_setup_of_one_computer() {
    let ada = studio();
    let error = review(ada.request(Form::Folder), &mut go_on).unwrap_err();
    assert!(
        matches!(&error, Error::ChooseComputer(names) if names == &["otherbox", "secretlaptop"]),
        "{error}"
    );
    let other = Request {
        computer: Some("otherbox".into()),
        ..ada.request(Form::Folder)
    };
    let ready = review(other, &mut go_on).unwrap();
    assert!(ready.toml.contains("steam") && !ready.toml.contains("  \"blender\""));
    assert!(ready.toml.contains("assets/harbor.jpg"));
    // With a single one there is nothing to ask.
    let alone = Computer::new(SIMPLE);
    alone.profile(
        "hosts/nautilus/doma.toml",
        "[software]\napps = [\"gimp\"]\n",
    );
    assert!(alone.review(Form::Folder).toml.contains("gimp"));
}

#[test]
fn everything_that_goes_along_is_in_the_review() {
    let ada = Computer::new(&format!(
        r#"{SIMPLE}
[night-light]
warmth = 3600

[services]
remote-sign-in = true
printing = true

[system]
kernel = "latest"

[network]
open-ports = [8080]

[[nix.caches]]
url = "https://cache.example.org"
key = "cache.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="

[[startup]]
open = "explorer"
"#
    ));
    let ready = ada.review(Form::Folder);
    let all = ready.setup.join("\n");
    for part in [
        "Animation studio",
        "1.0",
        "3600",
        "emote sign-in",
        "rinting",
        "ernel",
        "8080",
        "cache.example.org",
        "Explorer",
    ] {
        assert!(all.contains(part), "{part} is missing in:\n{all}");
    }
}

#[test]
fn a_file_that_nobody_else_can_get_is_pointed_out() {
    let ada = Computer::new(SIMPLE);
    ada.profile(
        "flake.lock",
        r#"{ "nodes": {
            "doma": { "locked": { "type": "path", "path": "/home/ada/src/doma" }, "original": { "type": "path", "path": "/home/ada/src/doma" } },
            "root": { "inputs": { "doma": "doma" } }
        }, "root": "root", "version": 7 }"#,
    );
    let ready = ada.review(Form::Folder);
    assert!(
        warning(&ready, "lock", "flake.lock")
            .text
            .contains("Nobody else can open")
    );
    // And its path names the owner.
    assert!(warning(&ready, "name", "flake.lock").text.contains("“ada”"));
}

#[test]
fn a_file_of_yours_is_never_replaced() {
    let ada = Computer::new(SIMPLE);
    ada.write("there/mine", "mine");
    let ready = ada.review(Form::Folder);
    let error = ready.to_folder(&ada.path("there"), &mut go_on).unwrap_err();
    assert!(error.to_string().contains("already exists"), "{error}");
    let error = ada
        .review(Form::Bundle)
        .to_bundle(&ada.path("there/mine"), &mut go_on)
        .unwrap_err();
    assert!(error.to_string().contains("already exists"), "{error}");
    let error = ada
        .review(Form::SingleFile)
        .to_single_file(Some(&ada.path("there/mine")))
        .unwrap_err();
    assert!(error.to_string().contains("already exists"), "{error}");
    assert_eq!(
        look(&ada.path("there")),
        [("mine".into(), b"mine".to_vec())].into()
    );
}

#[test]
fn a_canceled_share_leaves_nothing_behind() {
    let ada = studio();
    let target = ada.target();
    let ready = |form| review(from_the_laptop(&ada, form), &mut go_on).unwrap();
    let (to_git, folder, bundle) = (ready(Form::Git), ready(Form::Folder), ready(Form::Bundle));
    let before = ada.around();
    let stop = &mut |_| false;
    assert!(matches!(
        review(from_the_laptop(&ada, Form::Folder), stop),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        folder.to_folder(&ada.path("folder"), stop),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        bundle.to_bundle(&ada.path("a.doma"), stop),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        to_git.to_git(&target, stop),
        Err(Error::Cancelled)
    ));
    assert_eq!(ada.around(), before);
    assert_eq!(git(&ada.path("host/public.git"), &["for-each-ref"]), "");
    // And nothing is in the way of the next one.
    to_git.to_git(&target, &mut go_on).unwrap();
}

#[test]
fn secrets_cannot_be_smuggled_in_as_an_asset() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[appearance]\nwallpaper = {{ file = \"secrets/key.jpg\", fit = \"fill\" }}\n"
    ));
    ada.profile("secrets/key.jpg", "x");
    let error = review(ada.request(Form::Folder), &mut go_on).unwrap_err();
    assert!(error.to_string().contains("secrets"), "{error}");
}

#[test]
fn a_link_among_the_assets_cannot_reach_secrets_or_history() {
    for hidden in [
        "secrets/key.jpg",
        "hosts/nautilus/secrets/key.jpg",
        "hosts/nautilus/hardware.toml",
        ".git/config",
    ] {
        let ada = Computer::new(&format!(
            "{SIMPLE}\n[appearance]\nwallpaper = {{ file = \"assets/a.jpg\", fit = \"fill\" }}\n"
        ));
        ada.profile(hidden, "platform = \"x86_64-linux\"\n");
        ada.profile("assets/other.jpg", "x");
        let link = ada.path("ada/.config/doma/assets/a.jpg");
        symlink(format!("../{hidden}"), &link).unwrap();
        let error = review(ada.request(Form::Folder), &mut go_on).unwrap_err();
        assert!(
            error.to_string().contains("never shared"),
            "{hidden}: {error}"
        );
        std::fs::remove_file(&link).unwrap();
        symlink("other.jpg", &link).unwrap();
        ada.review(Form::Folder);
    }
}

#[test]
fn a_folder_called_tilde_is_not_the_home_folder() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[files]\n\"~/~/a.txt\" = {{ include = true }}\n"
    ));
    ada.home("a.txt", "not this one");
    ada.home("~/a.txt", "this one");
    let request = Request {
        other_files: vec!["~/~/a.txt".into()],
        unencrypted: true,
        ..ada.request(Form::Bundle)
    };
    let ready = review(request, &mut go_on).unwrap();
    assert!(
        ready
            .files
            .iter()
            .any(|f| f.path == "~/~/a.txt" && f.size == 8)
    );
    assert!(
        ready
            .other_files
            .iter()
            .any(|f| f.path == "~/~/a.txt" && f.size == 8)
    );
}

/// The included files can be large, and the copy that Doma keeps of the public repository must not grow with every try.
#[test]
fn a_share_that_was_stopped_takes_no_space() {
    let ada = Computer::new(&format!(
        "{SIMPLE}\n[files]\n\"~/film\" = {{ include = true }}\n"
    ));
    ada.home("film/raw.mov", vec![7; 3_000_000]);
    let target = ada.target();
    let ready = ada.review(Form::Git);
    let mut calls = 0;
    let mut stop = |_| {
        calls += 1;
        calls < 5
    };
    assert!(matches!(
        ready.to_git(&target, &mut stop),
        Err(Error::Cancelled)
    ));
    ada.home("film/raw.mov", vec![8; 3_000_000]);
    assert!(matches!(
        ready.to_git(&target, &mut go_on),
        Err(Error::Changed(_))
    ));
    let left: Vec<PathBuf> = look(&target.repository.join("objects"))
        .into_keys()
        .collect();
    assert!(left.is_empty(), "{left:?}");
    ada.publish();
}

#[test]
fn two_files_with_one_name_both_arrive() {
    // The names of the folders stay behind, so the two would meet.
    let ada = Computer::new(&format!("{SIMPLE}\nimports = [\"more/part.toml\"]\n"));
    ada.profile(
        "more/part.toml",
        r#"[appearance]
wallpaper = { file = "private-place/harbor.jpg", fit = "fill" }

[network]
certificates = ["private-place/office.pem", "private-corner/office.pem"]
"#,
    );
    ada.profile("more/private-place/harbor.jpg", "harbor");
    ada.profile("more/private-place/office.pem", "one");
    ada.profile("more/private-corner/office.pem", "two");
    let ready = ada.review(Form::Folder);
    assert!(!ready.toml.contains("private"), "{}", ready.toml);
    ready.to_folder(&ada.path("folder"), &mut go_on).unwrap();
    let assets = look(&ada.path("folder/assets"));
    let names: Vec<&str> = assets.keys().map(|path| path.to_str().unwrap()).collect();
    assert_eq!(names, ["harbor.jpg", "office-2.pem", "office.pem"]);
    let contents: BTreeSet<&[u8]> = assets.values().map(Vec::as_slice).collect();
    assert_eq!(contents, [&b"harbor"[..], b"one", b"two"].into());
    // What the setup names is what is there.
    let shared = doma_profile::Profile::load(&ada.path("folder"), None).unwrap();
    assert_eq!(
        shared.assets(None),
        [
            "assets/harbor.jpg",
            "assets/office-2.pem",
            "assets/office.pem"
        ]
    );
}
