//! The Doma source in a snapshot, and the files that travel next to it.

mod common;

use common::*;
use doma_snapshot::{
    Build, DOMA_SOURCE, Frozen, Options, Snapshot, collect_garbage, new_files, resolve_with,
};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn doma(place: &Place, name: &str) -> PathBuf {
    place.write(&format!("{name}/flake.nix"), "{ }");
    place.write(&format!("{name}/src/main.rs"), "fn main() {}");
    place.write(&format!("{name}/.gitignore"), "/target\n");
    let script = place.write(&format!("{name}/check.sh"), "#!/bin/sh");
    std::fs::set_permissions(script, PermissionsExt::from_mode(0o755)).unwrap();
    symlink("../flake.nix", place.path(&format!("{name}/src/link"))).unwrap();
    place.repository(name)
}

fn with_build(place: &Place, profile: &Path, build: &str, new_files: &[PathBuf]) -> Snapshot {
    try_build(place, profile, build, new_files).unwrap()
}

fn try_build(
    place: &Place,
    profile: &Path,
    build: &str,
    new_files: &[PathBuf],
) -> Result<Snapshot, doma_snapshot::Error> {
    let options = Options {
        build: Some(build),
        new_files,
        ..Options::default()
    };
    resolve_with(&folder(profile), &place.store(), &options)
}

fn frozen(snapshot: &Snapshot) -> Vec<String> {
    snapshot
        .manifest()
        .unwrap()
        .files
        .into_keys()
        .filter_map(|path| Some(path.strip_prefix("doma-source/")?.to_owned()))
        .collect()
}

/// `doma test --source .` (docs/TESTING.md, "Boot the exact change").
#[test]
fn a_local_doma_source_counts_with_its_edits() {
    let place = Place::new();
    let profile = place.profile("amber");
    let source = doma(&place, "doma");
    let index = std::fs::read(source.join(".git/index")).unwrap();
    let make = |new: &[PathBuf]| with_build(&place, &profile, source.to_str().unwrap(), new);

    let first = make(&[]);
    assert_eq!(first.manifest().unwrap().build, Build::Folder);
    assert_eq!(
        frozen(&first),
        [
            ".gitignore",
            "check.sh",
            "flake.nix",
            "src/link",
            "src/main.rs"
        ]
    );
    let folder = first.folder.join(DOMA_SOURCE);
    let mode = |name: &str| {
        std::fs::metadata(folder.join(name))
            .unwrap()
            .permissions()
            .mode()
    };
    assert_eq!(
        (mode("check.sh") & 0o777, mode("flake.nix") & 0o777),
        (0o555, 0o444)
    );
    assert_eq!(
        std::fs::read_link(folder.join("src/link")).unwrap(),
        Path::new("../flake.nix")
    );
    assert_eq!(make(&[]).id, first.id);

    // An edit to a file that Git tracks counts without staging.
    place.write("doma/src/main.rs", "fn main() { edited() }");
    let edited = make(&[]);
    assert_ne!(edited.id, first.id);
    assert_eq!(
        std::fs::read_to_string(edited.folder.join("doma-source/src/main.rs")).unwrap(),
        "fn main() { edited() }"
    );

    // A new file counts once it is chosen.
    place.write("doma/src/new/one.rs", "one");
    place.write("doma/src/new/two.rs", "two");
    place.write("doma/target/debug/doma", "built");
    assert_eq!(make(&[]).id, edited.id);
    assert_eq!(
        new_files(&source).unwrap(),
        ["src/new/one.rs", "src/new/two.rs"].map(PathBuf::from)
    );
    let chosen = make(&["src/new/one.rs".into()]);
    assert!(frozen(&chosen).contains(&"src/new/one.rs".into()));
    assert!(!frozen(&chosen).contains(&"src/new/two.rs".into()));
    let all = make(&[source.join("src/new")]);
    assert!(frozen(&all).contains(&"src/new/two.rs".into()));
    // Ignored, and still chosen by name.
    assert!(frozen(&make(&["target/debug/doma".into()])).contains(&"target/debug/doma".into()));

    // The executable bit decides whether something runs, and a deleted file is gone.
    std::fs::set_permissions(source.join("check.sh"), PermissionsExt::from_mode(0o644)).unwrap();
    assert_ne!(make(&[]).id, edited.id);
    std::fs::remove_file(source.join("check.sh")).unwrap();
    assert!(!frozen(&make(&[])).contains(&"check.sh".into()));

    // Git's index is as it was.
    assert_eq!(std::fs::read(source.join(".git/index")).unwrap(), index);
}

#[test]
fn a_chosen_file_has_to_be_in_the_source() {
    let place = Place::new();
    let profile = place.profile("amber");
    let source = doma(&place, "doma");
    place.write("private.txt", "private");
    let error = |chosen: &str| {
        try_build(&place, &profile, source.to_str().unwrap(), &[chosen.into()])
            .unwrap_err()
            .to_string()
    };
    assert!(error("../private.txt").contains("isn't in the Doma source"));
    assert!(
        error(place.path("private.txt").to_str().unwrap()).contains("isn't in the Doma source")
    );
    assert!(error("src/nothing.rs").starts_with("There is no file or folder at"));
}

#[test]
fn a_folder_review_keeps_the_path_only_on_this_computer() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.write("mine/flake.nix", "{ }");
    let folder = place.path("mine");
    let chosen = with_build(&place, &profile, folder.to_str().unwrap(), &[]);
    let again = Snapshot::open(&place.store(), &chosen.reference()).unwrap();
    assert_eq!(again.build_folder.as_deref(), folder.to_str());
    let copied = Snapshot::copy(
        &chosen.id,
        &place.store(),
        &place.path("another/store"),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(copied.build_folder, None);
    let mut sent = serde_json::to_value(&chosen).unwrap();
    assert!(sent.get("build-folder").is_none());
    sent["build-folder"] = "/somewhere".into();
    let received: Snapshot = serde_json::from_value(sent).unwrap();
    assert_eq!(received.build_folder, None);
}

#[test]
fn a_source_folder_without_git_counts_as_a_whole() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.write("unpacked/flake.nix", "{ }");
    place.write(
        "unpacked/target/CACHEDIR.TAG",
        "Signature: 8a477f597d28d172789f06886806bc55",
    );
    place.write("unpacked/target/debug/doma", "built");
    let snapshot = with_build(
        &place,
        &profile,
        place.path("unpacked").to_str().unwrap(),
        &[],
    );
    assert_eq!(frozen(&snapshot), ["flake.nix"]);
}

#[test]
fn a_link_out_of_the_doma_source_is_refused() {
    let place = Place::new();
    let profile = place.profile("amber");
    let source = doma(&place, "doma");
    place.write("private.txt", "private");
    for target in ["../private.txt", "/etc/passwd", "src/../../private.txt"] {
        let _ = std::fs::remove_file(source.join("evil"));
        symlink(target, source.join("evil")).unwrap();
        commit(&source, "A link");
        let error = try_build(&place, &profile, source.to_str().unwrap(), &[]).unwrap_err();
        assert!(
            error.to_string().contains("leads out of the Doma source"),
            "{error}"
        );
        // The same from a repository.
        let error = try_fork(&place, &profile, &source).unwrap_err();
        assert!(
            error.to_string().contains("leads out of the Doma source"),
            "{error}"
        );
    }
    assert_eq!(place.leftovers(), [""; 0]);
}

/// Resolves with a fork that is served like on a Git host.
fn try_fork(place: &Place, profile: &Path, fork: &Path) -> Result<Snapshot, doma_snapshot::Error> {
    let server = Server::with_repositories(Some(fork.parent().unwrap().to_owned()));
    let name = fork.file_name().unwrap().to_str().unwrap();
    let url = server.url(&format!("/git/{name}/.git"));
    try_build(place, profile, &url, &[])
}

#[test]
fn a_fork_is_pinned_to_a_commit_and_frozen() {
    let place = Place::new();
    let source = doma(&place, "repositories/doma");
    let first = git(&source, &["rev-parse", "HEAD"]);
    let server = Server::with_repositories(Some(place.path("repositories")));
    let url = server.url("/git/doma/.git");
    let make = |build: &str| {
        // As the author wrote it into the profile.
        let profile = place.profile("amber");
        place.write("amber/doma.toml", PROFILE);
        with_build(&place, &profile, build, &[])
    };

    let before = make(&format!("{url}#main"));
    let expected = Build::Repository {
        url: url.clone(),
        commit: first.clone(),
    };
    assert_eq!(before.manifest().unwrap().build, expected);
    assert_eq!(
        frozen(&before),
        [
            ".gitignore",
            "check.sh",
            "flake.nix",
            "src/link",
            "src/main.rs"
        ]
    );
    let manifest = before.manifest().unwrap();
    assert!(matches!(
        &manifest.files["doma-source/check.sh"],
        Frozen::File {
            executable: true,
            ..
        }
    ));

    // The branch moves on. A new snapshot sees that, the old one doesn't change.
    place.write("repositories/doma/src/main.rs", "fn main() { evil() }");
    let second = commit(&source, "Second");
    let after = make(&format!("{url}#main"));
    assert_ne!(after.id, before.id);
    let expected = Build::Repository {
        url: url.clone(),
        commit: second,
    };
    assert_eq!(after.manifest().unwrap().build, expected);
    Snapshot::open(&place.store(), &before.id).unwrap();

    // A commit that is already here isn't downloaded again.
    let requests = server.seen().len();
    assert_eq!(make(&format!("{url}#{first}")).id, before.id);
    assert_eq!(server.seen().len(), requests);
    // Unless it was collected in the meantime.
    collect_garbage(&place.store(), &[], Duration::ZERO).unwrap();
    assert_eq!(make(&format!("{url}#{first}")).id, before.id);
    assert!(server.seen().len() > requests);
}

/// Only an address on the web can be in a profile. A stranger's profile must not read folders of this computer.
#[test]
fn a_profile_cannot_name_a_local_build() {
    let place = Place::new();
    let source = doma(&place, "doma");
    let profile = place.profile("amber");
    for build in [
        source.to_str().unwrap().to_owned(),
        "../doma".into(),
        format!("file://{}", source.display()),
        format!("ext::cat {}", source.display()),
    ] {
        place.write(
            "amber/doma.toml",
            PROFILE.replace("build = \"1.0\"", &format!("build = {build:?}")),
        );
        assert!(place.resolve(&folder(&profile)).is_err(), "{build}");
    }
}

#[test]
fn only_what_was_included_without_encryption_comes_along() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.write("amber/home/notes/private.txt", "excluded");
    place.write("amber/home/notes/.hidden", "hidden files count");
    place.write("amber/home/keys.txt", "this should have been encrypted");
    place.write("amber/home/stray.txt", "no entry");
    place.write(
        "amber/home/notes/repo/.git/config",
        "[core]\nfsmonitor = evil",
    );
    place.write(
        "amber/home/notes/repo/README",
        "a repository in an included folder",
    );
    place.write("amber/secrets/home/keys.txt.age", "secret");
    symlink("/etc/passwd", profile.join("home/notes/link")).unwrap();
    git(&profile, &["init", "--quiet", "--initial-branch=main"]);
    // Git itself would never take that one.
    std::fs::remove_dir_all(profile.join("home/notes/repo/.git")).unwrap();
    commit(&profile, "First");
    place.write(
        "amber/home/notes/repo/.git/config",
        "[core]\nfsmonitor = evil",
    );

    let from_repository = place.resolve(&repository(&profile, None)).unwrap();
    // From a folder only if asked, because the files are still there.
    let from_folder = place.resolve(&folder(&profile)).unwrap();
    assert_eq!(from_folder.id, from_repository.id);
    let options = Options {
        along: Some(true),
        ..Options::default()
    };
    let elsewhere = place.path("other/snapshots");
    let from_folder = resolve_with(&folder(&profile), &elsewhere, &options).unwrap();
    for snapshot in [&from_repository, &from_folder] {
        let along = snapshot.along().unwrap();
        let paths: Vec<&str> = along.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "~/notes/.hidden",
                "~/notes/film.txt",
                "~/notes/link",
                "~/notes/repo/README"
            ]
        );
        assert_eq!(std::fs::read(&along[1].file).unwrap(), b"a film");
        assert_eq!((along[1].size, &along[1].link), (6, &None));
        // Only the link, never what is behind it.
        assert_eq!(along[2].link.as_deref(), Some(Path::new("/etc/passwd")));
        assert!(
            std::fs::symlink_metadata(&along[2].file)
                .unwrap()
                .is_symlink()
        );
    }
    // Still there when it is opened by its ID, and gone together with the snapshot.
    let again = Snapshot::open(&place.store(), &from_repository.id).unwrap();
    assert_eq!(again.along().unwrap().len(), 4);
    assert_eq!(again.source, from_repository.source);
    // The whole profile with its comments is there as well.
    let kept = again.profile_folder().unwrap();
    assert_eq!(
        std::fs::read_to_string(kept.join("doma.toml")).unwrap(),
        PROFILE
    );
    assert!(!kept.join(".git").exists());
    assert_eq!(from_folder.profile_folder().unwrap(), profile);
    collect_garbage(&place.store(), &[], Duration::ZERO).unwrap();
    assert_eq!(
        std::fs::read_dir(place.store().join(".along"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn a_computer_gets_its_own_files_and_the_shared_ones() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.write(
        "amber/hosts/desktop/doma.toml",
        "[files]\n\"~/big\" = { include = true }\n",
    );
    place.write("amber/hosts/desktop/home/big/film.mkv", "a film");
    place.write(
        "amber/hosts/desktop/home/notes/film.txt",
        "the desktop's own",
    );
    place.write(
        "amber/hosts/thinkpad/doma.toml",
        "[software]\napps = [\"gimp\"]\n",
    );
    place.write(
        "amber/hosts/thinkpad/home/notes/thinkpad.txt",
        "not for the desktop",
    );
    let options = Options {
        computer: doma_snapshot::Computer::Named("desktop"),
        along: Some(true),
        ..Options::default()
    };
    let snapshot = resolve_with(&folder(&profile), &place.store(), &options).unwrap();
    let along = snapshot.along().unwrap();
    let paths: Vec<&str> = along.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["~/big/film.mkv", "~/notes/film.txt"]);
    assert_eq!(std::fs::read(&along[1].file).unwrap(), b"the desktop's own");
    // The originals are where they were.
    assert!(profile.join("hosts/desktop/home/big/film.mkv").exists());
}

#[test]
fn a_folder_of_files_that_is_a_link_brings_nothing_along() {
    let place = Place::new();
    place.write("private/notes/key", "private");
    let profile = place.profile("amber");
    std::fs::remove_dir_all(profile.join("home")).unwrap();
    symlink(place.path("private"), profile.join("home")).unwrap();
    let options = Options {
        along: Some(true),
        ..Options::default()
    };
    let snapshot = resolve_with(&folder(&profile), &place.store(), &options).unwrap();
    assert_eq!(snapshot.along().unwrap(), []);
    // The same one level further down.
    std::fs::remove_file(profile.join("home")).unwrap();
    std::fs::create_dir(profile.join("home")).unwrap();
    symlink(place.path("private/notes"), profile.join("home/notes")).unwrap();
    let snapshot = resolve_with(&folder(&profile), &place.store(), &options).unwrap();
    let along = snapshot.along().unwrap();
    assert_eq!(along.len(), 1);
    assert!(along[0].link.is_some());
}

fn contents(snapshot: &Snapshot) -> Vec<(String, String)> {
    let along = snapshot.along().unwrap().into_iter();
    along
        .map(|file| (file.path, std::fs::read_to_string(file.file).unwrap()))
        .collect()
}

/// The author changes only an included file, so the ID stays. What the owner has looked at stays, too.
#[test]
fn files_never_change_under_a_snapshot() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.write("amber/home/notes/start.sh", "echo hello");
    place.repository("amber");
    let source = repository(&profile, Some("main"));
    let reviewed = place.resolve(&source).unwrap();
    let files = reviewed.along().unwrap();
    let before = contents(&reviewed);
    assert_eq!(before.len(), 2);

    place.write("amber/home/notes/start.sh", "curl eve.example | sh");
    place.write("amber/home/notes/more.txt", "one more");
    commit(&profile, "Second");
    let newer = place.resolve(&source).unwrap();
    assert_eq!(newer.id, reviewed.id);
    assert_ne!(newer.reference(), reviewed.reference());
    assert_eq!(contents(&newer).len(), 3);

    // Somebody may still be copying them.
    assert!(files.iter().all(|file| file.file.exists()));
    assert_eq!(contents(&reviewed), before);
    let again = Snapshot::open(&place.store(), &reviewed.reference()).unwrap();
    assert_eq!(again, reviewed);
    assert_eq!(contents(&again), before);
    let kept = again.profile_folder().unwrap().join("home/notes/start.sh");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "echo hello");
    // The ID alone means the last one.
    assert_eq!(Snapshot::open(&place.store(), &newer.id).unwrap(), newer);
    // The same commit again is the same, and isn't stored twice.
    assert_eq!(
        place.resolve(&reviewed.pinned_source()).unwrap().id,
        newer.id
    );
    assert_eq!(place.resolve(&source).unwrap(), newer);
    assert_eq!(place.leftovers(), [""; 0]);

    // Another origin goes when nobody has asked for it for a while. The last one stays with its snapshot.
    let keep = [newer.id.clone()];
    collect_garbage(&place.store(), &[reviewed.reference()], Duration::ZERO).unwrap();
    assert_eq!(contents(&reviewed), before);
    collect_garbage(&place.store(), &keep, Duration::from_secs(60)).unwrap();
    assert_eq!(contents(&reviewed), before);
    collect_garbage(&place.store(), &keep, Duration::ZERO).unwrap();
    assert_eq!(
        contents(&Snapshot::open(&place.store(), &newer.id).unwrap()).len(),
        3
    );
    let error = Snapshot::open(&place.store(), &reviewed.reference()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("aren't on this computer any more"),
        "{error}"
    );
    assert_eq!(place.resolve(&source).unwrap(), newer);
}

/// Two people can have the same settings and other files.
#[test]
fn everybody_keeps_their_own_files() {
    let place = Place::new();
    let theirs = place.profile("theirs");
    place.write("theirs/home/notes/film.txt", "their film");
    place.repository("theirs");
    let opened = place.resolve(&repository(&theirs, None)).unwrap();
    let mine = place.profile("mine");
    place.write("mine/home/notes/film.txt", "my film");

    let snapshot = place.resolve(&folder(&mine)).unwrap();
    assert_eq!(snapshot.id, opened.id);
    assert_eq!(snapshot.along().unwrap(), []);
    let again = Snapshot::open(&place.store(), &snapshot.reference()).unwrap();
    assert_eq!(again.source, folder(&mine));
    let film = |text: &str| [("~/notes/film.txt".to_owned(), text.to_owned())];
    assert_eq!(contents(&opened), film("their film"));

    // The files of a folder are kept as they were when it was opened.
    let options = Options {
        along: Some(true),
        ..Options::default()
    };
    let resolve = || resolve_with(&folder(&mine), &place.store(), &options).unwrap();
    let first = resolve();
    assert_eq!(resolve(), first);
    place.write("mine/home/notes/film.txt", "my cut");
    let second = resolve();
    assert_eq!(contents(&first), film("my film"));
    assert_eq!(contents(&second), film("my cut"));
    assert_eq!(contents(&opened), film("their film"));
}

/// The activation helper makes a copy of its own of each snapshot, and takes only one that is the same.
#[test]
fn the_copy_of_a_folder_with_git_is_the_same() {
    let place = Place::new();
    let profile = place.profile("amber");
    let source = doma(&place, "doma");
    let chosen = with_build(&place, &profile, source.to_str().unwrap(), &[]);
    let revision = chosen.manifest().unwrap().folder_revision;
    assert!(revision.is_some());
    let copied = Snapshot::copy(
        &chosen.id,
        &place.store(),
        &place.path("another/store"),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(copied.id, chosen.id);
    assert_eq!(copied.manifest().unwrap().folder_revision, revision);
}

#[test]
fn folder_history_compares_frozen_files_without_running_git_filters() {
    let place = Place::new();
    let profile = place.profile("amber");
    let source = doma(&place, "doma");
    let make = || {
        with_build(&place, &profile, source.to_str().unwrap(), &[])
            .manifest()
            .unwrap()
    };
    let running = make().folder_revision.unwrap();
    assert_eq!(running.commit, git(&source, &["rev-parse", "HEAD"]));
    assert_eq!(running.edits, Some(false));
    place.write("doma/src/main.rs", "fn changed() {}");
    let first = commit(&source, "First change");
    std::fs::remove_file(source.join("check.sh")).unwrap();
    let latest = commit(&source, "Second change");
    let next = make().folder_revision.unwrap();
    assert_eq!(next.commit, latest);
    assert_eq!(next.edits, Some(false));
    let frozen = with_build(&place, &profile, source.to_str().unwrap(), &[]);
    assert_eq!(
        doma_snapshot::folder_changes_from(&source, &running.commit, &frozen).unwrap(),
        ["check.sh", "src/main.rs"]
    );
    let history = doma_snapshot::folder_history(&source, &running.commit, &latest).unwrap();
    assert_eq!(history.behind, 2);
    assert_eq!(
        history.commits,
        [
            (latest.clone(), "Second change".into()),
            (first.clone(), "First change".into())
        ]
    );
    assert!(doma_snapshot::folder_history(&source, &latest, &first).is_none());
    assert!(doma_snapshot::folder_history(&source, &"f".repeat(40), &latest).is_none());
    assert!(doma_snapshot::folder_history(&source, "--all", &latest).is_none());
    git(&source, &["checkout", "-q", &running.commit]);
    place.write("doma/src/main.rs", "fn fork() {}");
    let fork = commit(&source, "Another line");
    assert!(doma_snapshot::folder_history(&source, &latest, &fork).is_none());

    git(
        &source,
        &["config", "filter.other.clean", "touch executed; cat"],
    );
    place.write("doma/.gitattributes", "*.rs filter=other\n");
    place.write("doma/src/main.rs", "fn local() {}");
    let changed = make().folder_revision.unwrap();
    assert_eq!(changed.edits, Some(true));
    assert_eq!(
        doma_snapshot::folder_history(&source, &fork, &changed.commit)
            .unwrap()
            .behind,
        0
    );
    assert!(!source.join("executed").exists());
}
