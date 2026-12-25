//! Every source leads to the same snapshot (docs/ARCHITECTURE.md, "One resolver, one snapshot").

mod common;

use common::*;
use doma_snapshot::{Computer, Error, Options, Snapshot, Source, resolve, resolve_with};

fn make_bundle(place: &Place, profile: &std::path::Path) -> std::path::PathBuf {
    let path = place.path("amber.doma");
    pack(profile, &path);
    path
}

/// Acceptance test 5, as far as the resolver goes: one profile, all sources.
#[test]
fn every_source_of_the_same_profile_gives_the_same_snapshot() {
    let place = Place::new();
    let profile = place.profile("amber");
    let bundle = make_bundle(&place, &profile);
    let repositories = place.path("repositories");
    place.repository("amber");
    std::fs::create_dir(&repositories).unwrap();
    git(
        &repositories,
        &[
            "clone",
            "--quiet",
            "--bare",
            profile.to_str().unwrap(),
            "amber.git",
        ],
    );
    let bare = repositories.join("amber.git");
    let commit = git(&profile, &["rev-parse", "HEAD"]);
    let server = Server::with_repositories(Some(repositories));
    server.put_folder("/amber", &profile);
    server.put("/amber.doma", Page::File(std::fs::read(&bundle).unwrap()));

    let expected = place.resolve(&folder(&profile)).unwrap();
    assert_eq!(expected.setup.name, "Animation studio");
    assert_eq!(expected.setup.software.apps, ["blender", "firefox"]);
    assert_eq!(expected.setup.shortcuts[0].keys, "Super+B");
    assert_eq!(expected.revision, None);

    let content_hash = |path: &std::path::Path| {
        use sha2::Digest;
        let bytes = std::fs::read(path).unwrap();
        format!("sha256-{}", hex::encode(sha2::Sha256::digest(bytes)))
    };
    let sources = [
        (
            Source::File {
                path: profile.join("doma.toml"),
            },
            None,
        ),
        (
            Source::Bundle {
                path: bundle.clone(),
            },
            Some(content_hash(&bundle)),
        ),
        (repository(&profile, None), Some(commit.clone())),
        (repository(&bare, Some("main")), Some(commit.clone())),
        (
            repository(server.url("/git/amber.git"), None),
            Some(commit.clone()),
        ),
        (
            repository(server.url("/git/amber.git"), Some(&commit)),
            Some(commit.clone()),
        ),
        (link(server.url("/amber.doma")), Some(content_hash(&bundle))),
        // A link that shows only when it is opened that it leads to a repository.
        (link(server.url("/git/amber.git")), Some(commit.clone())),
        (link(server.url("/git/amber.git#main")), Some(commit)),
    ];
    for (source, revision) in sources {
        let snapshot = place.resolve(&source).unwrap();
        assert_eq!(snapshot.id, expected.id, "{source:?}");
        assert_eq!(snapshot.setup, expected.setup, "{source:?}");
        assert_eq!(snapshot.revision, revision, "{source:?}");
        assert_eq!(snapshot.source, source);
    }
    // The entry file alone, with its parts next to it.
    let snapshot = place
        .resolve(&link(server.url("/amber/doma.toml")))
        .unwrap();
    assert_eq!(snapshot.id, expected.id);
    assert!(snapshot.revision.unwrap().starts_with("sha256-"));
    assert_eq!(place.snapshots(), [expected.id]);
    assert_eq!(place.leftovers(), [""; 0]);
}

#[test]
fn an_argument_is_enough_to_open_something() {
    let place = Place::new();
    let profile = place.profile("amber");
    let server = Server::new();
    server.put_folder("/amber", &profile);
    let open = |argument: &str| {
        let source = doma_snapshot::parse_source(argument).unwrap();
        resolve(&source, None, None, &place.store()).unwrap().id
    };
    let expected = open(profile.to_str().unwrap());
    assert_eq!(open(profile.join("doma.toml").to_str().unwrap()), expected);
    assert_eq!(open(&server.url("/amber/doma.toml")), expected);
}

#[test]
fn a_single_file_needs_nothing_else() {
    let place = Place::new();
    let text = "schema = 1\nname = \"Small\"\nbuild = \"1.0\"\n";
    let file = place.write("downloads/small.toml", text);
    let server = Server::new();
    server.put("/small.toml", Page::File(text.into()));
    // Servers often answer with a page instead of an error.
    server.put("/flake.lock", Page::Html("<html>Not found</html>"));

    let from_disk = place.resolve(&Source::File { path: file.clone() }).unwrap();
    let from_link = place.resolve(&link(server.url("/small.toml"))).unwrap();
    assert_eq!(from_disk.id, from_link.id);
    // Pinned to a hash that anyone can check.
    use sha2::Digest;
    assert_eq!(
        from_link.revision.unwrap(),
        format!("sha256-{}", hex::encode(sha2::Sha256::digest(text)))
    );
    let manifest = from_disk.manifest().unwrap();
    assert_eq!(manifest.entry, "small.toml");
    assert_eq!(manifest.files.keys().collect::<Vec<_>>(), ["setup.json"]);
}

#[test]
fn a_redirect_is_where_the_parts_are_looked_up() {
    let place = Place::new();
    let profile = place.profile("amber");
    let server = Server::new();
    server.put_folder("/v2/amber", &profile);
    server.put("/latest", Page::Redirect(server.url("/v2/amber/doma.toml")));
    server.put(
        "/relative/doma.toml",
        Page::Redirect("../v2/amber/doma.toml".into()),
    );
    let expected = place.resolve(&folder(&profile)).unwrap().id;
    for path in ["/latest", "/relative/doma.toml"] {
        assert_eq!(place.resolve(&link(server.url(path))).unwrap().id, expected);
    }
}

#[test]
fn a_changed_link_is_another_revision() {
    let place = Place::new();
    let server = Server::new();
    server.put_folder("/amber", &place.profile("amber"));
    let source = link(server.url("/amber/doma.toml"));
    let before = place.resolve(&source).unwrap();
    server.put(
        "/amber/assets/harbor.jpg",
        Page::File(b"another harbor".to_vec()),
    );
    let after = place.resolve(&source).unwrap();
    assert_ne!(before.id, after.id);
    assert_ne!(before.revision, after.revision);
}

/// Acceptance test 7: a branch that moved.
#[test]
fn a_moved_branch_changes_nothing_that_was_opened() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.repository("amber");
    let source = repository(&profile, Some("main"));
    let before = place.resolve(&source).unwrap();

    place.write("amber/assets/harbor.jpg", "another harbor");
    let second = commit(&profile, "Second");
    let after = place.resolve(&source).unwrap();
    assert_ne!(before.id, after.id);
    assert_eq!(after.revision.as_deref(), Some(second.as_str()));

    // What was reviewed is still there, to the byte.
    let again = Snapshot::open(&place.store(), &before.id).unwrap();
    assert_eq!(again, before);
    assert_eq!(
        std::fs::read(again.folder.join("assets/harbor.jpg")).unwrap(),
        b"a harbor"
    );
    // And its source can be opened again at the same commit.
    assert_eq!(
        place.resolve(&before.pinned_source()).unwrap().id,
        before.id
    );
}

#[test]
fn revisions_are_found_by_every_name() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.repository("amber");
    let first = git(&profile, &["rev-parse", "HEAD"]);
    git(&profile, &["tag", "light"]);
    git(
        &profile,
        &["tag", "--annotate", "--message", "One", "signed"],
    );
    place.write("amber/assets/harbor.jpg", "another harbor");
    let second = commit(&profile, "Second");
    git(&profile, &["branch", "feature/x"]);
    let tag = git(&profile, &["rev-parse", "signed"]);
    assert_ne!(tag, first);

    let revision = |name: &str| {
        place
            .resolve(&repository(&profile, Some(name)))
            .unwrap()
            .revision
            .unwrap()
    };
    assert_eq!(revision("light"), first);
    // The commit, not the tag that describes it.
    assert_eq!(revision("signed"), first);
    assert_eq!(revision(&tag), first);
    assert_eq!(revision("refs/tags/light"), first);
    assert_eq!(revision("feature/x"), second);
    assert_eq!(revision(&first), first);
    assert_eq!(revision(&first.to_uppercase()), first);
    // Half an ID, for a commit that no branch points to.
    assert_eq!(revision(&first[..10]), first);
    assert_eq!(revision(&second[..10]), second);
}

#[test]
fn an_address_can_lead_into_a_repository() {
    let place = Place::new();
    place.profile("desktops/profiles/amber");
    place.write("desktops/README.md", "Several profiles");
    let desktops = place.repository("desktops");
    git(&desktops, &["branch", "feature/x"]);
    // The same as the folder that the address shows.
    let expected = place
        .resolve(&folder(desktops.join("profiles/amber")))
        .unwrap();
    // As from https://github.com/ada/desktops/tree/feature/x/profiles/amber
    for revision in [
        "main/profiles/amber",
        "main/profiles/amber/doma.toml",
        "feature/x/profiles/amber",
    ] {
        let snapshot = place
            .resolve(&repository(&desktops, Some(revision)))
            .unwrap();
        assert_eq!(snapshot.id, expected.id, "{revision}");
        // Its included files are there, and the README isn't one of them.
        let along = snapshot.along().unwrap();
        assert_eq!(along.len(), 1, "{along:?}");
        assert_eq!(along[0].path, "~/notes/film.txt");
        let kept = snapshot.profile_folder().unwrap();
        assert_eq!(
            std::fs::read_to_string(kept.join("doma.toml")).unwrap(),
            PROFILE
        );
        // And once it is pinned, it is still this profile and not one at the root.
        let again = place.resolve(&snapshot.pinned_source()).unwrap();
        assert_eq!(again.id, expected.id, "{revision}");
    }
    let manifest = expected.manifest().unwrap();
    assert_eq!(manifest.entry, "doma.toml");
    assert!(manifest.files.contains_key("flake.lock"));
}

#[test]
fn a_pinned_address_keeps_its_folder() {
    let place = Place::new();
    place.profile("desktops/profiles/amber");
    place.write(
        "desktops/doma.toml",
        "schema = 1\nname = \"Another desktop\"\nbuild = \"1.0\"\n",
    );
    let desktops = place.repository("desktops");
    let commit_id = git(&desktops, &["rev-parse", "HEAD"]);
    let snapshot = place
        .resolve(&repository(&desktops, Some("main/profiles/amber")))
        .unwrap();
    assert_eq!(snapshot.setup.name, "Animation studio");
    let pinned = snapshot.pinned_source();
    assert_eq!(
        pinned,
        Source::Repository {
            url: desktops.to_str().unwrap().into(),
            revision: Some(commit_id),
            entry: Some("profiles/amber/doma.toml".into()),
        }
    );
    let again = place.resolve(&pinned).unwrap();
    assert_eq!(again.id, snapshot.id);
    assert_eq!(again.pinned_source(), pinned);
}

/// A profile in a folder of a repository is asked about like any other, and brings its own computers.
#[test]
fn a_folder_of_a_repository_can_hold_several_computers() {
    let place = Place::new();
    place.profile("desktops/amber");
    let app = |app: &str| format!("[software]\napps = [\"{app}\"]\n");
    place.write("desktops/amber/hosts/desktop/doma.toml", app("gimp"));
    place.write("desktops/amber/hosts/thinkpad/doma.toml", app("kdenlive"));
    let desktops = place.repository("desktops");
    let source = repository(&desktops, Some("main/amber"));
    match place.resolve(&source) {
        Err(Error::ChooseComputer(computers)) => assert_eq!(computers, ["desktop", "thinkpad"]),
        other => panic!("{other:?}"),
    }
    let snapshot = resolve(&source, Some("desktop"), None, &place.store()).unwrap();
    let apps = &snapshot.setup.software.apps;
    assert!(apps.contains(&"gimp".to_owned()), "{apps:?}");
}

#[test]
fn profiles_of_a_repository_can_share_files() {
    let place = Place::new();
    place.write("desktops/shared/shortcuts.toml", SHORTCUTS);
    place.write("desktops/flake.lock", LOCK);
    place.write(
        "desktops/amber/doma.toml",
        "schema = 1\nname = \"Amber\"\nbuild = \"1.0\"\nimports = [\"../shared/shortcuts.toml\"]\n",
    );
    let desktops = place.repository("desktops");
    let source = repository(&desktops, Some("main/amber"));
    // What counts is at the root then.
    let snapshot = place.resolve(&source).unwrap();
    let manifest = snapshot.manifest().unwrap();
    assert_eq!(manifest.entry, "amber/doma.toml");
    assert!(manifest.files.contains_key("flake.lock"));
    assert_eq!(
        place.resolve(&snapshot.pinned_source()).unwrap().id,
        snapshot.id
    );

    // It can't be both. Nothing is left out without a word.
    place.write("desktops/amber/flake.lock", LOCK);
    commit(&desktops, "Second");
    let error = place.resolve(&source).unwrap_err().to_string();
    assert!(
        error.starts_with("amber/doma.toml:4: ") && error.contains("leads outside the profile"),
        "{error}"
    );
}

/// Whoever chooses one of several computers gets it from the version that was shown.
#[test]
fn a_pinned_link_stays_what_it_was() {
    let place = Place::new();
    let profile = place.profile("repos/amber");
    place.repository("repos/amber");
    let server = Server::with_repositories(Some(place.path("repos")));
    // Nothing in the address says that it is a repository.
    let before = place.resolve(&link(server.url("/git/amber/.git"))).unwrap();
    let pinned = before.pinned_source();
    assert!(
        matches!(&pinned, Source::Repository { revision, .. } if *revision == before.revision),
        "{pinned:?}"
    );
    place.write(
        "repos/amber/doma.toml",
        PROFILE.replace("Animation studio", "Changed"),
    );
    commit(&profile, "Second");
    let again = place.resolve(&pinned).unwrap();
    assert_eq!((&again.id, &again.revision), (&before.id, &before.revision));

    // A server has no earlier versions of a file, but it can't show another one without anybody noticing.
    let bundle = std::fs::read(make_bundle(&place, &profile)).unwrap();
    server.put("/amber.doma", Page::File(bundle));
    server.put_folder("/amber", &profile);
    for address in ["/amber.doma", "/amber/doma.toml"] {
        let address = server.url(address);
        let before = place.resolve(&link(&address)).unwrap();
        let pinned = before.pinned_source();
        assert_eq!(
            pinned,
            link(format!("{address}#{}", before.revision.as_ref().unwrap()))
        );
        let again = place.resolve(&pinned).unwrap();
        assert_eq!(again, before);
        // The owner sees the address as they know it.
        assert_eq!(again.source.to_string(), address);
        assert_eq!(again.pinned_source(), pinned);
    }
    let pinned = |address: &str| {
        let snapshot = place.resolve(&link(server.url(address))).unwrap();
        snapshot.pinned_source()
    };
    let (file, entry) = (pinned("/amber.doma"), pinned("/amber/doma.toml"));
    place.write("repos/amber/assets/harbor.jpg", "another harbor");
    let bundle = std::fs::read(make_bundle(&place, &profile)).unwrap();
    server.put("/amber.doma", Page::File(bundle));
    server.put_folder("/amber", &profile);
    for (source, address) in [(&file, "/amber.doma"), (&entry, "/amber/doma.toml")] {
        assert_eq!(
            place.resolve(source).unwrap_err().to_string(),
            format!(
                "{} has changed since you looked at it. Open it again.",
                server.url(address)
            )
        );
    }
    // Not even if it is something else altogether now.
    server.put("/amber.doma", Page::Html("<html></html>"));
    let error = place.resolve(&file).unwrap_err().to_string();
    assert!(error.contains("has changed since"), "{error}");
    assert_eq!(place.leftovers(), [""; 0]);
}

#[test]
fn a_wrong_name_says_what_there_is() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.repository("amber");
    git(&profile, &["branch", "next"]);
    let error = |revision: &str| {
        place
            .resolve(&repository(&profile, Some(revision)))
            .unwrap_err()
            .to_string()
    };
    assert!(
        error("mian")
            .ends_with("has no branch, tag or commit named \"mian\". Its branches are main, next."),
        "{}",
        error("mian")
    );
    assert!(
        error(&"0".repeat(40)).contains("has no commit"),
        "{}",
        error(&"0".repeat(40))
    );
    assert!(
        error("abcdef0123").contains("has no commit"),
        "{}",
        error("abcdef0123")
    );
    assert_eq!(place.leftovers(), [""; 0]);
}

#[test]
fn what_is_not_there_is_said_plainly() {
    let place = Place::new();
    let server = Server::with_repositories(Some(place.path("none")));
    std::fs::create_dir(place.path("none")).unwrap();
    server.put("/page", Page::Html("<html>Hello</html>"));
    server.put("/private/doma.toml", Page::Status(403));
    let error = |source: Source| place.resolve(&source).unwrap_err().to_string();

    let url = server.url("/nothing/doma.toml");
    assert_eq!(error(link(&url)), format!("There is nothing at {url}."));
    let url = server.url("/private/doma.toml");
    assert_eq!(
        error(link(&url)),
        format!("{url} can't be opened without signing in.")
    );
    let url = server.url("/page");
    assert!(
        error(link(&url)).starts_with(&format!(
            "{url} leads to neither a profile, a bundle nor a repository."
        )),
        "{}",
        error(link(&url))
    );
    let url = server.url("/git/none.git");
    assert_eq!(
        error(repository(&url, None)),
        format!("There is no repository at {url}, or it is private.")
    );
    let path = place.path("nowhere.git");
    assert_eq!(
        error(repository(&path, None)),
        format!(
            "There is no repository at {}, or it is private.",
            path.display()
        )
    );
    // Nobody listens on this port any more.
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let message = "127.0.0.1 doesn't answer. Check your network connection, or try again later.";
    assert_eq!(error(link(format!("http://{closed}/doma.toml"))), message);
    assert_eq!(
        error(repository(format!("http://{closed}/a.git"), None)),
        message
    );
    assert_eq!(place.leftovers(), [""; 0]);
    assert_eq!(place.snapshots(), [""; 0]);
}

#[test]
fn an_error_names_the_source_and_not_a_temporary_folder() {
    let place = Place::new();
    place.write("empty/README.md", "no profile here");
    let empty = place.repository("empty");
    let message = place
        .resolve(&repository(&empty, None))
        .unwrap_err()
        .to_string();
    assert!(message.contains(empty.to_str().unwrap()), "{message}");
    assert!(!message.contains(".new-"), "{message}");
}

/// A plain web server without Git's own program can still serve a repository.
#[test]
fn a_repository_on_a_plain_web_server_works() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.repository("amber");
    place.write("amber/later.txt", "later");
    let second = commit(&profile, "Second");
    let first = git(&profile, &["rev-parse", "HEAD~1"]);
    git(
        place.path("").as_path(),
        &["clone", "--quiet", "--bare", "amber", "plain.git"],
    );
    git(&place.path("plain.git"), &["update-server-info"]);
    let server = Server::new();
    server.put_folder("/plain.git", &place.path("plain.git"));
    let source = |revision: Option<&str>| repository(server.url("/plain.git"), revision);
    assert_eq!(place.resolve(&source(None)).unwrap().revision, Some(second));
    assert_eq!(
        place.resolve(&source(Some(&first))).unwrap().revision,
        Some(first)
    );
}

#[test]
fn a_repository_with_long_ids_works() {
    let place = Place::new();
    let profile = place.profile("amber");
    git(&profile, &["init", "--quiet", "--object-format=sha256"]);
    let id = commit(&profile, "First");
    assert_eq!(id.len(), 64);
    let snapshot = place.resolve(&repository(&profile, None)).unwrap();
    assert_eq!(snapshot.revision, Some(id));
    assert_eq!(snapshot.id, place.resolve(&folder(&profile)).unwrap().id);
}

/// Edits and new files count without staging, committing or pushing (docs/ARCHITECTURE.md).
#[test]
fn local_edits_count_and_git_never_notices() {
    let place = Place::new();
    let profile = place.profile("amber");
    place.repository("amber");
    let index = std::fs::read(profile.join(".git/index")).unwrap();
    let before = place.resolve(&folder(&profile)).unwrap();

    // A wallpaper that Git doesn't know about, and an edit that isn't staged.
    place.write("amber/assets/new.jpg", "a new picture");
    place.write("amber/doma.toml", PROFILE.replace("harbor.jpg", "new.jpg"));
    let after = place.resolve(&folder(&profile)).unwrap();
    assert_ne!(before.id, after.id);
    assert_eq!(
        std::fs::read(after.folder.join("assets/new.jpg")).unwrap(),
        b"a new picture"
    );
    assert_eq!(std::fs::read(profile.join(".git/index")).unwrap(), index);
    assert!(git(&profile, &["status", "--porcelain"]).contains("?? assets/new.jpg"));
}

fn several_computers(place: &Place) -> std::path::PathBuf {
    let profile = place.profile("amber");
    place.write(
        "amber/hosts/desktop/doma.toml",
        "[software]\napps = [\"kdenlive\"]\n",
    );
    place.write(
        "amber/hosts/thinkpad/doma.toml",
        "[appearance]\nwallpaper = { file = \"assets/small.jpg\", fit = \"fill\" }\n",
    );
    place.write("amber/hosts/thinkpad/assets/small.jpg", "a small harbor");
    profile
}

#[test]
fn a_snapshot_is_for_one_computer() {
    let place = Place::new();
    let source = folder(several_computers(&place));
    match place.resolve(&source) {
        Err(Error::ChooseComputer(names)) => assert_eq!(names, ["desktop", "thinkpad"]),
        other => panic!("{other:?}"),
    }
    let desktop = resolve(&source, Some("desktop"), None, &place.store()).unwrap();
    assert_eq!(
        desktop.setup.software.apps,
        ["blender", "firefox", "kdenlive"]
    );
    assert_eq!(desktop.computer.as_deref(), Some("desktop"));
    assert!(desktop.folder.join("assets/harbor.jpg").exists());

    let thinkpad = resolve(&source, Some("thinkpad"), None, &place.store()).unwrap();
    assert_eq!(thinkpad.setup.software.apps, ["blender", "firefox"]);
    // The path in the setup leads to the frozen file.
    let wallpaper = &thinkpad.setup.appearance.wallpaper.as_ref().unwrap().file;
    assert_eq!(
        std::fs::read(thinkpad.folder.join(wallpaper)).unwrap(),
        b"a small harbor"
    );
    assert!(!thinkpad.folder.join("assets/harbor.jpg").exists());

    // `doma test` without --host.
    let common = resolve_with(
        &source,
        &place.store(),
        &Options {
            computer: Computer::Common,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(common.computer, None);
    assert_eq!(common.setup.software.apps, ["blender", "firefox"]);

    let error = resolve(&source, Some("thinkpda"), None, &place.store()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "This profile has no computer named \"thinkpda\". It has desktop, thinkpad."
    );
}

#[test]
fn the_only_computer_needs_no_choice() {
    let place = Place::new();
    let source = folder(place.profile("amber"));
    // Everything is in doma.toml, and the computer's name is nowhere.
    let named = resolve(&source, Some("thinkpad"), None, &place.store()).unwrap();
    assert_eq!(named.computer.as_deref(), Some("thinkpad"));
    place.write(
        "amber/hosts/desktop/doma.toml",
        "[software]\napps = [\"kdenlive\"]\n",
    );
    let only = place.resolve(&source).unwrap();
    assert_eq!(only.computer.as_deref(), Some("desktop"));
    assert_eq!(only.setup.software.apps, ["blender", "firefox", "kdenlive"]);
}
