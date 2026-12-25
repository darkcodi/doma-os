//! Sources that try something. Opening one runs nothing, reads nothing outside of it, and ends
//! (docs/SECURITY.md, "Rules").

mod common;

use common::*;
use doma_snapshot::{Error, Limits, Options, Snapshot, Source, new_files, resolve_with};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

/// A program that leaves a mark when it runs.
fn trap(place: &Place) -> (String, std::path::PathBuf) {
    let mark = place.path("it-ran");
    let script = place.write(
        "trap.sh",
        format!("#!/bin/sh\ntouch '{}'\ncat\n", mark.display()),
    );
    std::fs::set_permissions(&script, PermissionsExt::from_mode(0o755)).unwrap();
    (script.to_str().unwrap().to_owned(), mark)
}

fn error(result: Result<Snapshot, Error>) -> String {
    result.unwrap_err().to_string()
}

fn nothing_left(place: &Place) {
    assert_eq!(place.leftovers(), [""; 0]);
    assert_eq!(place.snapshots(), [""; 0]);
}

/// Everything in a repository that Git could be told to run.
#[test]
fn nothing_in_a_repository_runs() {
    let place = Place::new();
    let (trap, mark) = trap(&place);
    let profile = place.profile("amber");
    place.write(
        "amber/.gitattributes",
        "* filter=evil diff=evil merge=evil export-subst\n",
    );
    place.repository("amber");
    let expected = place.resolve(&folder(&profile)).unwrap();
    for (key, value) in [
        ("core.fsmonitor", trap.as_str()),
        ("core.sshCommand", &trap),
        ("core.editor", &trap),
        ("core.pager", &trap),
        ("core.askPass", &trap),
        ("core.alternateRefsCommand", &trap),
        ("credential.helper", &trap),
        ("filter.evil.smudge", &trap),
        ("filter.evil.clean", &trap),
        ("filter.evil.process", &trap),
        ("diff.evil.command", &trap),
        ("uploadpack.packObjectsHook", &trap),
        ("uploadpack.allowAnySHA1InWant", "true"),
        ("gpg.program", &trap),
        ("protocol.ext.allow", "always"),
    ] {
        git(&profile, &["config", key, value]);
    }
    let hooks = profile.join(".git/hooks");
    let _ = std::fs::create_dir(&hooks);
    for hook in [
        "post-checkout",
        "post-merge",
        "pre-commit",
        "reference-transaction",
        "post-index-change",
        "pre-auto-gc",
        "fsmonitor-watchman",
    ] {
        std::fs::copy(&trap, hooks.join(hook)).unwrap();
    }

    // The folder with its `.git`, dropped onto Doma, and the same as a repository.
    assert_eq!(place.resolve(&folder(&profile)).unwrap().id, expected.id);
    assert_eq!(
        place.resolve(&repository(&profile, None)).unwrap().id,
        expected.id
    );
    assert_eq!(
        place
            .resolve(&repository(&profile, Some("main")))
            .unwrap()
            .id,
        expected.id
    );
    assert!(!mark.exists());

    // As a Doma source, where Git has to list the files.
    let options = Options {
        build: profile.to_str(),
        ..Options::default()
    };
    let snapshot = resolve_with(&folder(&profile), &place.store(), &options).unwrap();
    assert!(snapshot.folder.join("doma-source/doma.toml").exists());
    assert!(new_files(&profile).unwrap().is_empty());
    assert!(!mark.exists());

    // The trap itself works: Git on its own walks right into it.
    let _ = git_command(&profile).arg("status").output().unwrap();
    assert!(mark.exists());
}

#[test]
fn addresses_that_run_programs_are_refused_wherever_they_come_from() {
    let place = Place::new();
    let (trap, mark) = trap(&place);
    // Not through `parse_source`, because a source also arrives over the bus.
    for url in [
        format!("ext::{trap}"),
        format!("ext::sh -c {trap}"),
        "fd::17".into(),
        format!("file://{}", place.profile("amber").display()),
        format!("--upload-pack={trap}"),
        format!("-u{trap}"),
        format!("ssh://-oProxyCommand={trap}/x"),
        format!("-oProxyCommand={trap}:x"),
        "ssh://example.org/x\nurl=ext::sh".into(),
        "relative/path".into(),
        "".into(),
    ] {
        let source = Source::Repository {
            url: url.clone(),
            revision: None,
            entry: None,
        };
        assert!(place.resolve(&source).is_err(), "{url}");
        assert!(place.resolve(&link(&url)).is_err(), "{url}");
        let options = Options {
            build: Some(&url),
            ..Options::default()
        };
        assert!(
            resolve_with(&folder(place.path("amber")), &place.store(), &options).is_err(),
            "{url}"
        );
    }
    for revision in [
        "--upload-pack=evil",
        "main:refs/heads/evil",
        "+main",
        "a\nb",
        "",
        "-",
    ] {
        place.repository_if_missing("amber");
        let source = repository(place.path("amber"), Some(revision));
        assert!(place.resolve(&source).is_err(), "{revision:?}");
    }
    assert!(!mark.exists());
    nothing_left(&place);
}

#[test]
fn nothing_outside_a_source_is_read() {
    let place = Place::new();
    place.write("key", "private");
    place.write("more.toml", "[services]\nprinting = false\n");
    let absolute = place.path("key").to_str().unwrap().to_owned();
    type Case<'a> = (&'a str, &'a dyn Fn(&Path));
    let cases: &[Case] = &[
        ("a wallpaper by a path", &|amber| {
            let text = PROFILE.replace("assets/harbor.jpg", "../key");
            std::fs::write(amber.join("doma.toml"), text).unwrap();
        }),
        ("a wallpaper by an absolute path", &|amber| {
            let text = PROFILE.replace("assets/harbor.jpg", &absolute);
            std::fs::write(amber.join("doma.toml"), text).unwrap();
        }),
        ("a wallpaper through a link", &|amber| {
            std::fs::remove_file(amber.join("assets/harbor.jpg")).unwrap();
            symlink("../../key", amber.join("assets/harbor.jpg")).unwrap();
        }),
        ("a wallpaper through a linked folder", &|amber| {
            std::fs::remove_dir_all(amber.join("assets")).unwrap();
            symlink("..", amber.join("assets")).unwrap();
            std::fs::write(amber.join("../harbor.jpg"), "private").unwrap();
        }),
        ("an import", &|amber| {
            std::fs::remove_file(amber.join("shortcuts.toml")).unwrap();
            symlink("../more.toml", amber.join("shortcuts.toml")).unwrap();
        }),
        ("the lock file", &|amber| {
            std::fs::remove_file(amber.join("flake.lock")).unwrap();
            symlink("../key", amber.join("flake.lock")).unwrap();
        }),
        ("the entry file", &|amber| {
            std::fs::rename(amber.join("doma.toml"), amber.join("../moved.toml")).unwrap();
            symlink("../moved.toml", amber.join("doma.toml")).unwrap();
        }),
    ];
    for (what, change) in cases {
        let _ = std::fs::remove_dir_all(place.path("amber"));
        let amber = place.profile("amber");
        change(&amber);
        let codes = |source: &Source| match place.resolve(source) {
            Err(Error::Profile(problems)) => {
                problems.0.into_iter().map(|p| p.code).collect::<Vec<_>>()
            }
            other => panic!("{what}: {other:?}"),
        };
        assert!(
            codes(&folder(&amber)).contains(&"escapes-root".into()),
            "{what}"
        );
        // Git can carry the same links.
        place.repository("amber");
        assert!(
            codes(&repository(&amber, None)).contains(&"escapes-root".into()),
            "{what}"
        );
        nothing_left(&place);
    }
}

#[test]
fn a_link_that_stays_inside_is_fine() {
    let place = Place::new();
    let amber = place.profile("amber");
    std::fs::rename(
        amber.join("assets/harbor.jpg"),
        amber.join("assets/original.jpg"),
    )
    .unwrap();
    symlink("original.jpg", amber.join("assets/harbor.jpg")).unwrap();
    let snapshot = place.resolve(&folder(&amber)).unwrap();
    // The snapshot holds the file, so there is no link left that could lead anywhere.
    let wallpaper = &snapshot.setup.appearance.wallpaper.as_ref().unwrap().file;
    let frozen = snapshot.folder.join(wallpaper);
    assert!(std::fs::symlink_metadata(&frozen).unwrap().is_file());
    assert_eq!(std::fs::read(frozen).unwrap(), b"a harbor");
}

#[test]
fn a_pipe_does_not_make_doma_wait() {
    let place = Place::new();
    for name in [
        "assets/harbor.jpg",
        "shortcuts.toml",
        "flake.lock",
        "doma.toml",
    ] {
        let _ = std::fs::remove_dir_all(place.path("amber"));
        let amber = place.profile("amber");
        std::fs::remove_file(amber.join(name)).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(amber.join(name))
            .status()
            .unwrap();
        assert!(made.success());
        assert!(place.resolve(&folder(&amber)).is_err(), "{name}");
        if name == "doma.toml" {
            assert!(
                place
                    .resolve(&Source::File {
                        path: amber.join(name)
                    })
                    .is_err()
            );
        }
    }
}

#[test]
fn a_submodule_stays_empty_and_is_named() {
    let place = Place::new();
    place.write("parts/shortcuts.toml", SHORTCUTS);
    let parts = place.repository("parts");
    let amber = place.profile("amber");
    std::fs::remove_file(amber.join("shortcuts.toml")).unwrap();
    place.write(
        "amber/doma.toml",
        PROFILE.replace("shortcuts.toml", "parts/shortcuts.toml"),
    );
    git(&amber, &["init", "--quiet", "--initial-branch=main"]);
    git(
        &amber,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
            parts.to_str().unwrap(),
            "parts",
        ],
    );
    commit(&amber, "First");
    // In the folder, it is just a folder.
    place.resolve(&folder(&amber)).unwrap();
    let message = error(place.resolve(&repository(&amber, None)));
    assert!(
        message.contains("parts: this is a Git submodule, which Doma doesn't follow."),
        "{message}"
    );
    // One that nobody needs doesn't matter.
    place.write(
        "amber/doma.toml",
        PROFILE.replace("imports = [\"shortcuts.toml\"]", ""),
    );
    commit(&amber, "Second");
    place.resolve(&repository(&amber, None)).unwrap();
}

/// Trees that Git itself would never write.
#[test]
fn a_forged_tree_is_refused() {
    let place = Place::new();
    let amber = place.profile("amber");
    place.repository("amber");
    let blob = git_with(&amber, &["hash-object", "-w", "--stdin"], b"evil");
    let outside = place.path("outside");
    std::fs::create_dir(&outside).unwrap();
    let link = git_with(
        &amber,
        &["hash-object", "-w", "--stdin"],
        outside.to_str().unwrap().as_bytes(),
    );
    let id = |hex_id: &str| hex::decode(hex_id).unwrap();
    let entry = |mode: &str, name: &str, object: &str| {
        [format!("{mode} {name}\0").as_bytes(), &id(object)].concat()
    };
    let tree = |entries: &[Vec<u8>]| {
        git_with(
            &amber,
            &["hash-object", "-t", "tree", "-w", "--literally", "--stdin"],
            &entries.concat(),
        )
    };
    let inner = tree(&[entry("100644", "x", &blob)]);
    let forged = [
        ("a path that climbs", tree(&[entry("40000", "..", &inner)])),
        (
            "a path with a slash",
            tree(&[entry("100644", "../evil", &blob)]),
        ),
        ("Git's own folder", tree(&[entry("40000", ".git", &inner)])),
        (
            "the same in capitals",
            tree(&[entry("40000", ".GIT", &inner)]),
        ),
        // A link, and then a file through it.
        (
            "a name twice",
            tree(&[entry("120000", "a", &link), entry("40000", "a", &inner)]),
        ),
        ("an unknown kind", tree(&[entry("010644", "a", &blob)])),
    ];
    for (what, tree) in forged {
        let commit = git(&amber, &["commit-tree", &tree, "-m", "evil"]);
        git(&amber, &["update-ref", "refs/heads/evil", &commit]);
        let message = error(place.resolve(&repository(&amber, Some("evil"))));
        assert!(
            message.contains("damaged") || message.contains("Doma doesn't open"),
            "{what}: {message}"
        );
        nothing_left(&place);
    }
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

/// A few kilobytes that describe ten billion files.
#[test]
fn a_repository_that_explodes_is_stopped() {
    let place = Place::new();
    let amber = place.profile("amber");
    place.repository("amber");
    let blob = git_with(&amber, &["hash-object", "-w", "--stdin"], b"bang");
    let mut object = format!("100644 blob {blob}");
    for _ in 0..10 {
        let lines: String = (0..10).map(|i| format!("{object}\tf{i}\n")).collect();
        let tree = git_with(&amber, &["mktree"], lines.as_bytes());
        object = format!("040000 tree {tree}");
    }
    let commit = git(
        &amber,
        &[
            "commit-tree",
            object.rsplit(' ').next().unwrap(),
            "-m",
            "bang",
        ],
    );
    git(&amber, &["update-ref", "refs/heads/bang", &commit]);
    let message = error(place.resolve(&repository(&amber, Some("bang"))));
    assert!(message.contains("holds more than 50000 files"), "{message}");
    nothing_left(&place);
}

/// 1302 bytes that describe a file of 3.5 GB, as differences to another file. Git puts such a file together in memory.
#[test]
fn a_file_that_explodes_does_not_use_up_the_memory() {
    let place = Place::new();
    let bare = place.path("bomb.git");
    std::fs::create_dir(&bare).unwrap();
    git(
        &bare,
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for ending in ["pack", "idx"] {
        let from = fixtures.join(format!("bomb.{ending}"));
        std::fs::copy(from, bare.join(format!("objects/pack/pack-bomb.{ending}"))).unwrap();
    }
    std::fs::write(
        bare.join("refs/heads/main"),
        "6db40861f9e8ce24e07631f8eba55aa673b88267\n",
    )
    .unwrap();
    let message = error(place.resolve(&repository(&bare, None)));
    assert!(
        message.contains("takes too much memory to unpack"),
        "{message}"
    );
    nothing_left(&place);
}

fn with_limit(place: &Place, source: &Source, bytes: u64) -> Result<Snapshot, Error> {
    let limits = Limits {
        bytes,
        ..Limits::default()
    };
    resolve_with(
        source,
        &place.store(),
        &Options {
            limits,
            ..Options::default()
        },
    )
}

#[test]
fn everything_has_a_limit() {
    let place = Place::new();
    let amber = place.profile("amber");
    // Can't be compressed, so the download itself is that large.
    let mut noise = vec![0_u8; 3_000_000];
    let mut state = 1_u32;
    for byte in &mut noise {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *byte = (state >> 24) as u8;
    }
    place.write("amber/assets/harbor.jpg", &noise);
    place.repository("amber");
    let server = Server::with_repositories(Some(place.path("")));
    server.put_folder("/amber", &amber);
    server.put("/endless/doma.toml", Page::Endless);
    for source in [
        folder(&amber),
        repository(&amber, None),
        repository(server.url("/git/amber/.git"), None),
        link(server.url("/amber/doma.toml")),
        link(server.url("/endless/doma.toml")),
    ] {
        let message = error(with_limit(&place, &source, 1_000_000));
        assert!(
            message.contains("is larger than 1 MB"),
            "{source:?}: {message}"
        );
        nothing_left(&place);
    }
    // Small on the way and large on the disk.
    place.write("amber/assets/harbor.jpg", vec![0; 3_000_000]);
    git(&amber, &["checkout", "--quiet", "--orphan", "zeros"]);
    commit(&amber, "Zeros");
    let source = repository(&amber, Some("zeros"));
    let message = error(with_limit(&place, &source, 1_000_000));
    assert!(message.contains("is larger than 1 MB"), "{message}");
    nothing_left(&place);
    // The limits are defaults, and the owner has the last word.
    with_limit(&place, &source, 10_000_000).unwrap();
}

#[test]
fn a_link_cannot_be_led_somewhere_else() {
    let place = Place::new();
    let server = Server::new();
    server.put_folder("/amber", &place.profile("amber"));
    let to = |path: &str, target: &str| {
        server.put(path, Page::Redirect(target.into()));
        error(place.resolve(&link(server.url(path))))
    };
    for target in [
        "file:///etc/passwd",
        "http://example.org/doma.toml",
        "ftp://example.org/doma.toml",
        "https://ada:secret@example.org/doma.toml",
        "ext::sh",
    ] {
        let message = to("/a/doma.toml", target);
        assert!(
            message.contains("leads to a place Doma doesn't open"),
            "{target}: {message}"
        );
    }
    let message = to("/circle/doma.toml", "/circle/doma.toml");
    assert!(message.contains("leads in circles"), "{message}");
    nothing_left(&place);
}

#[test]
fn a_part_behind_a_link_stays_next_to_it() {
    let place = Place::new();
    let server = Server::new();
    let amber = place.profile("amber");
    server.put_folder("/a/amber", &amber);
    server.put("/a/key", Page::File(b"private".to_vec()));
    let text = PROFILE.replace("assets/harbor.jpg", "../key");
    server.put("/a/amber/doma.toml", Page::File(text.into()));
    match place.resolve(&link(server.url("/a/amber/doma.toml"))) {
        Err(Error::Profile(problems)) => assert_eq!(problems.0[0].code, "escapes-root"),
        other => panic!("{other:?}"),
    }
    assert!(!server.seen().contains(&"/a/key".into()));
}

#[test]
fn a_reference_to_large_file_storage_is_not_a_picture() {
    let place = Place::new();
    let amber = place.profile("amber");
    place.write(
        "amber/assets/harbor.jpg",
        "version https://git-lfs.github.com/spec/v1\noid sha256:0\nsize 12345\n",
    );
    let message = error(place.resolve(&folder(&amber)));
    assert!(
        message.starts_with("assets/harbor.jpg: the repository holds only a reference"),
        "{message}"
    );
}

#[test]
fn an_asset_cannot_take_the_place_of_what_doma_writes() {
    let place = Place::new();
    let amber = place.profile("amber");
    for name in ["setup.json", "snapshot.json", "doma-source/flake.nix"] {
        place.write(&format!("amber/{name}"), "evil");
        place.write(
            "amber/doma.toml",
            PROFILE.replace("assets/harbor.jpg", name),
        );
        let snapshot = place.resolve(&folder(&amber)).unwrap();
        let wallpaper = &snapshot.setup.appearance.wallpaper.as_ref().unwrap().file;
        assert_eq!(Path::new(wallpaper).parent(), Some(Path::new("assets")));
        assert_eq!(
            std::fs::read(snapshot.folder.join(wallpaper)).unwrap(),
            b"evil"
        );
        assert!(!snapshot.folder.join("doma-source").exists());
        Snapshot::open(&place.store(), &snapshot.id).unwrap();
    }
}

#[test]
fn a_download_that_breaks_off_is_no_profile() {
    let place = Place::new();
    let server = Server::new();
    // Valid TOML, and still not all of it.
    server.put(
        "/doma.toml",
        Page::CutOff("schema = 1\nname = \"Half\"\nbuild = \"1.0\"\n"),
    );
    let message = error(place.resolve(&link(server.url("/doma.toml"))));
    assert!(
        message.starts_with("The download from 127.0.0.1 broke off"),
        "{message}"
    );
    nothing_left(&place);
}

#[test]
fn nobody_can_make_doma_wait_forever() {
    let place = Place::new();
    let server = Server::new();
    server.put("/doma.toml", Page::Silent);
    server.put("/amber.git/info/refs", Page::Silent);
    let limits = Limits {
        time: std::time::Duration::from_millis(300),
        ..Limits::default()
    };
    let options = Options {
        limits,
        ..Options::default()
    };
    let started = std::time::Instant::now();
    for source in [
        link(server.url("/doma.toml")),
        repository(server.url("/amber.git"), None),
    ] {
        assert!(resolve_with(&source, &place.store(), &options).is_err());
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    nothing_left(&place);
}

#[test]
fn a_lock_file_cannot_bring_other_code() {
    let place = Place::new();
    let amber = place.profile("amber");
    place.write("amber/flake.lock", LOCK.replacen("\"NixOS\"", "\"eve\"", 1));
    let message = error(place.resolve(&folder(&amber)));
    assert!(
        message.starts_with("flake.lock: the input \"nixpkgs\" should come from"),
        "{message}"
    );
    place.write(
        "amber/flake.lock",
        format!("{LOCK}{}", " ".repeat(5_000_000)),
    );
    let message = error(place.resolve(&folder(&amber)));
    assert_eq!(message, "flake.lock: this file is larger than 4 MB.");
}

/// The review says "1.0, an official release", so nothing else may come in through the lock file.
#[test]
fn a_release_cannot_be_made_from_other_code() {
    let place = Place::new();
    let amber = place.profile("amber");
    let node = |owner: &str, repo: &str, inputs: serde_json::Value| {
        let mut node: serde_json::Value = serde_json::from_str(LOCK).unwrap();
        let mut node = node["nodes"]["nixpkgs"].take();
        for part in ["original", "locked"] {
            node[part]["owner"] = owner.into();
            node[part]["repo"] = repo.into();
        }
        node["inputs"] = inputs;
        node
    };
    let open = |build: &str, doma: serde_json::Value, nixpkgs: serde_json::Value| {
        let lock = serde_json::json!({
            "version": 7,
            "root": "root",
            "nodes": { "root": { "inputs": { "doma": "doma" } }, "doma": doma, "nixpkgs": nixpkgs }
        });
        place.write("amber/flake.lock", lock.to_string());
        place.write(
            "amber/doma.toml",
            PROFILE.replace("build = \"1.0\"", &format!("build = \"{build}\"")),
        );
        place.resolve(&folder(&amber))
    };
    let inputs = serde_json::json!({ "nixpkgs": "nixpkgs" });
    let none = serde_json::json!({});
    let mut official = node("darkcodi", "doma-os", inputs.clone());
    official["original"]["ref"] = "1.0".into();
    let nixpkgs = node("NixOS", "nixpkgs", none.clone());
    open("1.0", official.clone(), nixpkgs.clone()).unwrap();
    let message = error(open("1.1", official.clone(), nixpkgs.clone()));
    assert!(
        message.starts_with("flake.lock: this file is for Doma 1.0, and not for Doma 1.1."),
        "{message}"
    );

    let message = error(open("1.0", node("eve", "doma", inputs.clone()), nixpkgs));
    assert!(
        message.starts_with("flake.lock: the Doma build comes from https://github.com/eve/doma"),
        "{message}"
    );
    let theirs = node("eve", "nixpkgs", none.clone());
    let message = error(open("1.0", official, theirs));
    assert!(
        message.contains("\"nixpkgs\" comes from https://github.com/eve/nixpkgs"),
        "{message}"
    );

    // The outermost flake is the snapshot itself. A certificate can be called flake.nix, and would be a program.
    let path = serde_json::json!({ "type": "path", "path": "./assets" });
    let assets =
        serde_json::json!({ "original": path, "locked": path, "parent": [], "inputs": none });
    let message = error(open("1.0", assets, node("NixOS", "nixpkgs", none)));
    assert!(
        message.contains("is a folder or file on one computer"),
        "{message}"
    );
}

/// A folder in a repository can be a link to one of the owner's own.
#[test]
fn an_address_cannot_lead_through_a_link() {
    let place = Place::new();
    place.profile("private/amber");
    std::fs::create_dir(place.path("repo")).unwrap();
    std::os::unix::fs::symlink(place.path("private"), place.path("repo/profiles")).unwrap();
    std::os::unix::fs::symlink("../private/amber", place.path("repo/amber")).unwrap();
    let repo = place.repository("repo");
    for revision in ["main/profiles/amber", "main/amber"] {
        let message = error(place.resolve(&repository(&repo, Some(revision))));
        assert!(!message.contains("Animation"), "{message}");
    }
    assert_eq!(place.snapshots(), [""; 0]);
    nothing_left(&place);
}

#[test]
fn a_bundle_behind_a_link_has_limits() {
    let place = Place::new();
    let amber = place.profile("amber");
    for number in 0..20 {
        place.write(&format!("amber/home/notes/{number}.txt"), "");
    }
    let bundle = place.path("amber.doma");
    pack(&amber, &bundle);
    let server = Server::new();
    server.put("/amber.doma", Page::File(std::fs::read(&bundle).unwrap()));
    let address = server.url("/amber.doma");
    let open = |source: &Source, files: usize| {
        let limits = Limits {
            files,
            ..Limits::default()
        };
        let options = Options {
            limits,
            ..Options::default()
        };
        resolve_with(source, &place.store(), &options)
    };
    open(&link(&address), 100).unwrap();
    let message = error(open(&link(&address), 10));
    assert!(
        message.starts_with(&format!("{address} holds more than 10 files.")),
        "{message}"
    );
    // One that the owner has downloaded may hold as many as it wants.
    open(&Source::Bundle { path: bundle }, 10).unwrap();
    assert_eq!(place.leftovers(), [""; 0]);
}

#[test]
fn a_bundle_that_is_not_one_is_refused() {
    let place = Place::new();
    let file = place.write("amber.doma", "not a bundle");
    let message = error(place.resolve(&Source::Bundle { path: file.clone() }));
    assert_eq!(
        message,
        format!(
            "{} can't be opened. This isn't a Doma bundle.",
            file.display()
        )
    );
    nothing_left(&place);
}
