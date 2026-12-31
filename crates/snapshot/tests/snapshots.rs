//! What a snapshot covers, and how it is kept (docs/PROFILES.md, "Snapshots").

mod common;

use common::*;
use doma_snapshot::{Build, Limits, Snapshot, collect_garbage, resolve};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

const NEVER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn id(place: &Place, profile: &Path) -> String {
    place.resolve(&folder(profile)).unwrap().id
}

#[test]
fn the_id_is_the_same_on_every_computer() {
    let one = Place::new();
    let two = Place::new();
    let here = one.profile("amber");
    let there = two.profile("somewhere/else/entirely");
    // Other times, other permissions and another order on the disk.
    std::fs::remove_file(there.join("assets/harbor.jpg")).unwrap();
    two.write("somewhere/else/entirely/assets/harbor.jpg", "a harbor");
    for file in ["doma.toml", "assets/harbor.jpg", "flake.lock"] {
        let path = there.join(file);
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o700)).unwrap();
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
            .unwrap();
    }
    assert_eq!(id(&one, &here), id(&two, &there));
}

/// A change to how IDs are made would orphan every snapshot there is, and a generation would no longer be recognized.
/// It has to be a decision.
#[test]
fn the_id_is_a_hash_that_anyone_can_check() {
    let place = Place::new();
    let snapshot = place.resolve(&folder(place.profile("amber"))).unwrap();
    let text = std::fs::read_to_string(snapshot.folder.join("snapshot.json")).unwrap();
    let mut list: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(list["id"], snapshot.id.as_str());
    list.as_object_mut().unwrap().shift_remove("id");
    // Compact JSON with sorted keys, which is how the file already is.
    use sha2::{Digest, Sha256};
    let hash = |bytes: &[u8]| hex::encode(Sha256::digest(bytes));
    assert_eq!(
        snapshot.id,
        format!("sha256-{}", hash(list.to_string().as_bytes()))
    );
    // And the list has the hash of every other file.
    for (path, file) in list["files"].as_object().unwrap() {
        let bytes = std::fs::read(snapshot.folder.join(path)).unwrap();
        assert_eq!(file["sha256"], hash(&bytes).as_str());
        assert_eq!(file["size"], bytes.len());
    }
    let keys: Vec<&String> = list.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["build", "entry", "files", "format", "schema"]);
    let files: Vec<&String> = list["files"].as_object().unwrap().keys().collect();
    assert_eq!(files, ["assets/harbor.jpg", "flake.lock", "setup.json"]);
}

#[test]
fn any_part_that_decides_the_result_changes_the_id() {
    let place = Place::new();
    let profile = place.profile("amber");
    let mut ids = vec![id(&place, &profile)];
    let mut changed = |what: &str| {
        let id = id(&place, &profile);
        assert!(!ids.contains(&id), "{what}");
        ids.push(id);
    };
    place.write(
        "amber/doma.toml",
        PROFILE.replace("printing = true", "printing = false"),
    );
    changed("a setting");
    place.write(
        "amber/shortcuts.toml",
        SHORTCUTS.replace("Super+B", "Super+C"),
    );
    changed("a setting in an import");
    place.write("amber/assets/harbor.jpg", "another harbor");
    changed("an asset");
    place.write(
        "amber/flake.lock",
        LOCK.replace("\"lastModified\": 1", "\"lastModified\": 2"),
    );
    changed("the locked inputs");
    std::fs::remove_file(place.path("amber/flake.lock")).unwrap();
    changed("no locked inputs");
    place.write(
        "amber/doma.toml",
        PROFILE.replace("build = \"1.0\"", "build = \"1.1\""),
    );
    changed("the Doma build");
    // The entry point.
    std::fs::rename(
        place.path("amber/doma.toml"),
        place.path("amber/other.toml"),
    )
    .unwrap();
    let source = doma_snapshot::Source::Folder {
        path: profile.clone(),
        entry: Some("other.toml".into()),
    };
    assert!(!ids.contains(&place.resolve(&source).unwrap().id));
    // A build that the caller names instead.
    let named = |build| resolve(&source, None, build, &place.store()).unwrap().id;
    assert_ne!(named(None), named(Some("2.0")));
}

#[test]
fn what_does_not_change_the_system_does_not_change_the_id() {
    let place = Place::new();
    let profile = place.profile("amber");
    let before = id(&place, &profile);
    place.write(
        "amber/home/notes/film.txt",
        "included files travel next to it",
    );
    place.write("amber/README.md", "nothing names this file");
    place.write("amber/assets/unused.jpg", "nor this one");
    place.write("amber/secrets/wifi.age", "secrets stay out");
    place.write(
        "amber/doma.toml",
        PROFILE.replace("# A comment", "# Another\n\n# comment"),
    );
    assert_eq!(id(&place, &profile), before);
    // It doesn't matter which file a setting is in.
    place.write(
        "amber/doma.toml",
        PROFILE.replace("imports = [\"shortcuts.toml\"]", "") + SHORTCUTS,
    );
    assert_eq!(id(&place, &profile), before);
}

#[test]
fn hardware_settings_stay_outside() {
    let place = Place::new();
    let profile = place.profile("amber");
    let one = "platform = \"x86_64-linux\"\n[[display]]\nname = \"DP-1\"\nx = 0\ny = 0\nwidth = 1920\nheight = 1080\nrefresh = 60000\n";
    place.write("amber/hosts/desktop/hardware.toml", one);
    let before = id(&place, &profile);
    place.write(
        "amber/hosts/desktop/hardware.toml",
        one.replace("1920", "2560"),
    );
    assert_eq!(id(&place, &profile), before);
}

#[test]
fn a_snapshot_is_complete_and_read_only() {
    let place = Place::new();
    let snapshot = place.resolve(&folder(place.profile("amber"))).unwrap();
    assert_eq!(snapshot.folder, place.store().join(&snapshot.id));
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(&snapshot.folder).sort_by_file_name() {
        let entry = entry.unwrap();
        let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
        let expected = if entry.file_type().is_dir() {
            0o555
        } else {
            0o444
        };
        assert_eq!(mode, expected, "{}", entry.path().display());
        if entry.file_type().is_file() {
            files.push(
                entry
                    .path()
                    .strip_prefix(&snapshot.folder)
                    .unwrap()
                    .to_owned(),
            );
        }
    }
    let expected = [
        "assets/harbor.jpg",
        "flake.lock",
        "setup.json",
        "snapshot.json",
    ];
    assert_eq!(files, expected.map(std::path::PathBuf::from));
    // Nix reads this file, so it holds what the setup says.
    let text = std::fs::read(snapshot.folder.join("setup.json")).unwrap();
    let setup: doma_profile::Setup = serde_json::from_slice(&text).unwrap();
    assert_eq!(setup, snapshot.setup);
    // The store holds the owner's whole setup, which is nobody else's business.
    let mode = std::fs::metadata(place.store())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn a_snapshot_says_nothing_about_where_it_was_made() {
    let place = Place::new();
    let profile = place.profile("a-telling-name");
    place.write(
        "a-telling-name/hosts/secret-computer/doma.toml",
        "[software]\napps = [\"gimp\"]\n",
    );
    let snapshot = place.resolve(&folder(profile)).unwrap();
    for entry in walkdir::WalkDir::new(&snapshot.folder) {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let text = String::from_utf8_lossy(&std::fs::read(entry.path()).unwrap()).into_owned();
            assert!(!text.contains("a-telling-name") && !text.contains("secret-computer"));
        }
    }
}

#[test]
fn a_failed_attempt_leaves_nothing_behind() {
    let place = Place::new();
    let profile = place.profile("amber");
    std::fs::remove_file(profile.join("assets/harbor.jpg")).unwrap();
    let error = place.resolve(&folder(&profile)).unwrap_err();
    match &error {
        doma_snapshot::Error::Profile(problems) => {
            assert_eq!(problems.0[0].code, "missing-input");
            assert_eq!(problems.0[0].file.as_deref(), Some("doma.toml"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(place.snapshots(), [""; 0]);
    assert_eq!(place.leftovers(), [""; 0]);
}

fn overwrite(path: &Path, content: &str) {
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o644)).unwrap();
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o444)).unwrap();
}

#[test]
fn a_snapshot_that_was_changed_is_not_used() {
    let place = Place::new();
    let source = folder(place.profile("amber"));
    let snapshot = place.resolve(&source).unwrap();
    let file = |name: &str| snapshot.folder.join(name);
    let open = || Snapshot::open(&place.store(), &snapshot.id);
    let unlock =
        || std::fs::set_permissions(&snapshot.folder, PermissionsExt::from_mode(0o755)).unwrap();
    let is_refused = |what: &str| {
        let error = open().unwrap_err().to_string();
        assert!(error.contains("was changed on the disk"), "{what}: {error}");
        // Opening the source again repairs it.
        assert_eq!(place.resolve(&source).unwrap().id, snapshot.id, "{what}");
        assert_eq!(open().unwrap(), snapshot, "{what}");
        assert_eq!(place.leftovers(), [""; 0], "{what}");
    };

    overwrite(&file("assets/harbor.jpg"), "a storm!");
    is_refused("the same size");
    overwrite(&file("setup.json"), "{}");
    is_refused("another setup");
    unlock();
    std::fs::write(file("extra.nix"), "evil").unwrap();
    is_refused("a new file");
    unlock();
    std::fs::create_dir(file("extra")).unwrap();
    is_refused("a new folder");
    unlock();
    std::fs::remove_file(file("flake.lock")).unwrap();
    is_refused("a missing file");
    unlock();
    std::fs::remove_file(file("flake.lock")).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", file("flake.lock")).unwrap();
    is_refused("a link instead");
    // A list that fits the changed file, but not the ID.
    overwrite(&file("assets/harbor.jpg"), "a storm!");
    let list = std::fs::read_to_string(file("snapshot.json")).unwrap();
    use sha2::{Digest, Sha256};
    let hash = |text: &str| hex::encode(Sha256::digest(text));
    overwrite(
        &file("snapshot.json"),
        &list.replace(&hash("a harbor"), &hash("a storm!")),
    );
    is_refused("a new list");
    overwrite(&file("snapshot.json"), &format!("{list} "));
    is_refused("the same list in other bytes");
}

#[test]
fn an_id_from_outside_is_checked() {
    let place = Place::new();
    place.write("state/evil/snapshot.json", "{}");
    for id in ["", "..", "../evil", "sha256-xyz", "/etc"] {
        let error = Snapshot::open(&place.store(), id).unwrap_err().to_string();
        assert_eq!(error, format!("\"{id}\" isn't the ID of a snapshot."));
    }
    let gone = format!("sha256-{}", "0".repeat(64));
    let error = Snapshot::open(&place.store(), &gone)
        .unwrap_err()
        .to_string();
    assert!(error.contains("isn't on this computer any more"), "{error}");
}

#[test]
fn many_at_once_make_one_snapshot() {
    let place = Place::new();
    let source = folder(place.profile("amber"));
    let ids: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| place.resolve(&source).unwrap().id))
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(ids.iter().all(|id| *id == ids[0]));
    assert_eq!(place.snapshots(), [ids[0].clone()]);
    assert_eq!(place.leftovers(), [""; 0]);
    Snapshot::open(&place.store(), &ids[0]).unwrap();
}

/// Makes a snapshot look as if it had last been used some days ago.
fn age(place: &Place, id: &str, days: u64) {
    let file = place.store().join(".along").join(id).join("latest");
    std::fs::File::open(file)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60))
        .unwrap();
}

#[test]
fn old_snapshots_go_and_used_ones_stay() {
    let place = Place::new();
    let profile = place.profile("amber");
    let make = |text: &str| {
        place.write("amber/assets/harbor.jpg", text);
        id(&place, &profile)
    };
    let (old, in_use, opened, new) = (make("1"), make("2"), make("3"), make("4"));
    for id in [&old, &in_use, &opened] {
        age(&place, id, 8);
    }
    // Opening one is using it.
    Snapshot::open(&place.store(), &opened).unwrap();

    let garbage = collect_garbage(&place.store(), std::slice::from_ref(&in_use), NEVER).unwrap();
    assert_eq!(garbage.snapshots, std::slice::from_ref(&old));
    assert!(garbage.bytes > 0);
    let mut expected = vec![in_use, opened, new];
    expected.sort();
    assert_eq!(place.snapshots(), expected);
    assert!(!place.store().join(".along").join(&old).exists());
    assert_eq!(place.leftovers(), [""; 0]);
    // Nothing left to do.
    assert_eq!(
        collect_garbage(&place.store(), &expected, NEVER).unwrap(),
        Default::default()
    );
    // Resolving again makes it new again.
    assert_eq!(make("1"), old);
}

#[test]
fn collecting_never_disturbs_someone_at_work() {
    let place = Place::new();
    let source = folder(place.profile("amber"));
    let id = place.resolve(&source).unwrap().id;
    // Something a crash left behind, read-only folders included.
    place.write("state/snapshots/.new-crashed/assets/x", "half");
    std::fs::set_permissions(
        place.path("state/snapshots/.new-crashed/assets"),
        PermissionsExt::from_mode(0o555),
    )
    .unwrap();
    place.write("state/snapshots/.old-crashed/old/x", "half");
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let collector = scope.spawn(|| {
            let mut rounds = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) || rounds == 0 {
                // Everything is old enough, except what is being used right now.
                collect_garbage(&place.store(), &[], Duration::from_secs(60)).unwrap();
                rounds += 1;
            }
        });
        for _ in 0..30 {
            assert_eq!(place.resolve(&source).unwrap().id, id);
            age(&place, &id, 1);
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        collector.join().unwrap();
    });
    assert_eq!(place.leftovers(), [""; 0]);
}

#[test]
fn a_clock_that_was_wrong_deletes_nothing() {
    let place = Place::new();
    let id = place.resolve(&folder(place.profile("amber"))).unwrap().id;
    let file = place.store().join(".along").join(&id).join("latest");
    std::fs::File::open(file)
        .unwrap()
        .set_modified(SystemTime::now() + NEVER * 100)
        .unwrap();
    assert_eq!(
        collect_garbage(&place.store(), &[], Duration::ZERO)
            .unwrap()
            .snapshots,
        [""; 0]
    );
    // And a store that was never made isn't made now.
    collect_garbage(&place.path("nowhere"), &[], Duration::ZERO).unwrap();
    assert!(!place.path("nowhere").exists());
}

/// Every program of the owner can put a link into the store, and the one that clears it away may open more than they can.
#[test]
fn clearing_away_reaches_nothing_behind_a_link() {
    use std::os::unix::fs::symlink;
    let place = Place::new();
    let kept = id(&place, &place.profile("amber"));
    let hash = "0".repeat(64);
    let mut files: Vec<String> = vec![
        "private/id".into(),
        "private/work/id".into(),
        "private/work/origin.json".into(),
        format!("private/{hash}/id"),
    ];
    for file in &files {
        place.write(file, "private");
    }
    let private = place.path("private");
    let along = place.store().join(".along");
    let builds = place.store().join(".builds");
    let clear = |store: &Path| collect_garbage(store, std::slice::from_ref(&kept), Duration::ZERO);
    let all_there = |files: &[String], what: &str| {
        for file in files {
            let text = std::fs::read_to_string(place.path(file)).ok();
            assert_eq!(text.as_deref(), Some("private"), "{what}: {file}");
        }
    };
    // The folder of a snapshot that stays, and one of a snapshot that is gone.
    std::fs::rename(along.join(&kept), place.path("its")).unwrap();
    symlink(&private, along.join(&kept)).unwrap();
    symlink(&private, along.join("gone")).unwrap();
    clear(&place.store()).unwrap();
    all_there(&files, "a folder in .along");
    assert!(!along.join("gone").is_symlink());

    std::fs::remove_dir_all(&along).unwrap();
    symlink(&private, &along).unwrap();
    clear(&place.store()).unwrap();
    all_there(&files, ".along");
    assert!(!along.is_symlink());

    let _ = std::fs::remove_dir_all(&builds);
    symlink(&private, &builds).unwrap();
    clear(&place.store()).unwrap();
    all_there(&files, ".builds");
    assert!(!builds.is_symlink());
    assert_eq!(place.leftovers(), [""; 0]);

    // The whole store.
    for more in [
        "private/.old-taxes/old".into(),
        format!("private/sha256-{hash}/id"),
    ] {
        place.write(&more, "private");
        files.push(more);
    }
    let link = place.path("link");
    symlink(&private, &link).unwrap();
    assert!(clear(&link).is_err());
    all_there(&files, "the store");
}

#[test]
fn a_copy_is_made_from_the_id_and_nothing_else() {
    let place = Place::new();
    let snapshot = place.resolve(&folder(place.profile("amber"))).unwrap();
    let theirs = place.store();
    let ours = place.path("root/snapshots");
    let copy = || Snapshot::copy(&snapshot.id, &theirs, &ours, &Limits::default());
    let copied = copy().unwrap();
    assert_eq!((&copied.id, &copied.setup), (&snapshot.id, &snapshot.setup));
    assert_eq!(copied.folder, ours.join(&snapshot.id));
    assert_eq!(copied.manifest().unwrap(), snapshot.manifest().unwrap());

    // The activation helper gets an open folder, and gives it a name with a link.
    std::fs::create_dir(place.path("incoming")).unwrap();
    std::os::unix::fs::symlink(&snapshot.folder, place.path("incoming").join(&snapshot.id))
        .unwrap();
    let elsewhere = place.path("elsewhere");
    Snapshot::copy(
        &snapshot.id,
        &place.path("incoming"),
        &elsewhere,
        &Limits::default(),
    )
    .unwrap();

    // Whatever happens to theirs, ours is what the ID says, or nothing.
    std::fs::remove_dir_all(&ours).unwrap_err();
    collect_garbage(&ours, &[], Duration::ZERO).unwrap();
    overwrite(&snapshot.folder.join("assets/harbor.jpg"), "a storm!");
    assert!(
        copy()
            .unwrap_err()
            .to_string()
            .contains("assets/harbor.jpg isn't what it was")
    );
    let list = std::fs::read_to_string(snapshot.folder.join("snapshot.json")).unwrap();
    overwrite(
        &snapshot.folder.join("snapshot.json"),
        &list.replace("assets/harbor.jpg", "../../../harbor.jpg"),
    );
    assert!(copy().is_err());
    let names: Vec<_> = std::fs::read_dir(&ours)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| !name.to_string_lossy().starts_with('.'))
        .collect();
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn a_release_is_named_in_the_snapshot() {
    let place = Place::new();
    let snapshot = place.resolve(&folder(place.profile("amber"))).unwrap();
    let expected = Build::Release {
        version: "1.0".into(),
    };
    assert_eq!(snapshot.manifest().unwrap().build, expected);
}

/// "What you preview and what you activate" is the same desktop, although it belongs to someone else afterwards.
#[test]
fn the_same_desktop_can_belong_to_two_people() {
    let place = Place::new();
    let theirs = place.resolve(&folder(place.profile("theirs"))).unwrap();
    place.profile("mine");
    let own = "\n[keep]\nfolders = [\"~/Projects\"]\n[account]\nname = \"ada\"\n[system]\ntime-zone = \"Europe/Berlin\"\n";
    let mine = |text: String| {
        place.write("mine/doma.toml", text);
        place.resolve(&folder(place.path("mine"))).unwrap()
    };
    let used = mine(PROFILE.to_owned() + own);
    assert_ne!(used.id, theirs.id);
    assert_eq!(used.desktop_key().unwrap(), theirs.desktop_key().unwrap());
    let other = mine(PROFILE.replace("firefox", "chromium") + own);
    assert_ne!(other.desktop_key().unwrap(), theirs.desktop_key().unwrap());
    place.write("mine/assets/harbor.jpg", "another harbor");
    let other = mine(PROFILE.to_owned() + own);
    assert_ne!(other.desktop_key().unwrap(), theirs.desktop_key().unwrap());
}

/// "Small settings skip the build" (docs/DECISIONS.md).
#[test]
fn the_system_key_says_what_needs_a_build() {
    let place = Place::new();
    let profile = place.profile("amber");
    let machine = serde_json::json!({ "computer": "desktop", "hardware": {} });
    let key = || {
        place
            .resolve(&folder(&profile))
            .unwrap()
            .system_key(&machine)
            .unwrap()
    };
    let before = key();
    let with = |from: &str, to: &str| {
        assert!(PROFILE.contains(from));
        place.write("amber/doma.toml", PROFILE.replace(from, to));
        key()
    };
    // Straight from the file.
    assert_eq!(with("fit = \"fill\"", "fit = \"center\""), before);
    assert_eq!(
        with("name = \"Animation studio\"", "name = \"Studio\""),
        before
    );
    let live = "[keep]\nfolders = [\"~/Projects\"]\n[night-light]\non = true\n[services]";
    assert_eq!(with("[services]", live), before);
    assert_eq!(with("\"blender\",", ""), before);
    place.write("amber/doma.toml", PROFILE);
    place.write("amber/assets/harbor.jpg", "another harbor");
    assert_eq!(key(), before);
    // Through a build.
    assert_ne!(with("\"blender\",", "\"blender\", \"steam\","), before);
    assert_ne!(with("printing = true", "printing = false"), before);
    assert_ne!(with("build = \"1.0\"", "build = \"1.1\""), before);
    place.write("amber/doma.toml", PROFILE);
    place.write(
        "amber/flake.lock",
        LOCK.replace("\"lastModified\": 1", "\"lastModified\": 2"),
    );
    assert_ne!(key(), before);
    place.write("amber/flake.lock", LOCK);
    assert_eq!(key(), before);
    let snapshot = place.resolve(&folder(&profile)).unwrap();
    let other = serde_json::json!({ "computer": "thinkpad", "hardware": {} });
    assert_ne!(snapshot.system_key(&other).unwrap(), before);
}

/// Two computers with a picture of the same content and name have the same desktop.
#[test]
fn the_folder_of_a_computer_does_not_count() {
    let place = Place::new();
    let shared = place.resolve(&folder(place.profile("shared"))).unwrap();
    place.profile("own");
    let line = "wallpaper = { file = \"assets/harbor.jpg\", fit = \"fill\" }";
    place.write("own/doma.toml", PROFILE.replace(line, ""));
    place.write(
        "own/hosts/thinkpad/doma.toml",
        format!("[appearance]\n{line}\n"),
    );
    place.write("own/hosts/thinkpad/assets/harbor.jpg", "a harbor");
    let own = resolve(
        &folder(place.path("own")),
        Some("thinkpad"),
        None,
        &place.store(),
    )
    .unwrap();
    assert_eq!(own.id, shared.id);
    assert_eq!(
        own.setup.appearance.wallpaper.unwrap().file,
        "assets/harbor.jpg"
    );
}

#[test]
fn only_selected_hosts_assets_imports_and_lock_count() {
    let place = Place::new();
    let laptop = place.profile("mine/hosts/laptop");
    place.profile("mine/hosts/desk");
    let source = folder(place.path("mine"));
    place.write("mine/hosts/desk/flake.lock", "broken");
    place.write("mine/hosts/desk/doma.toml", "broken");
    assert!(matches!(
        place.resolve(&source),
        Err(doma_snapshot::Error::ChooseComputer(_))
    ));
    let selected = resolve(&source, Some("laptop"), None, &place.store()).unwrap();
    assert_eq!(selected.id, id(&place, &laptop));
    assert_eq!(selected.profile_folder(), Some(laptop));
    place.write(
        "mine/hosts/laptop/doma.toml",
        PROFILE.replace("shortcuts.toml", "../desk/shortcuts.toml"),
    );
    assert!(resolve(&source, Some("laptop"), None, &place.store()).is_err());
}
