//! Two checkouts, one branch, disjoint settings and private files.
mod common;
use common::{Computer, Shared};
use doma_history::{Cancel, Error, NoKey, Options, Pushed, Repository};
fn host(pc: &Computer, name: &str) -> Repository {
    let folder = pc.folder().join("hosts").join(name);
    Repository::open(
        &folder,
        Options {
            computer: Some(name.into()),
            ..Options::default()
        },
    )
    .unwrap()
}
fn setup(pc: &Computer, name: &str) {
    pc.write(
        &format!("hosts/{name}/doma.toml"),
        format!("schema = 1\nname = \"{name}\"\nbuild = \"1.0\"\n"),
    );
    pc.write(
        &format!("hosts/{name}/installation"),
        "00112233-4455-6677-8899-000000000000\n".replace(
            "000000000000",
            if name == "pc" {
                "000000000001"
            } else {
                "000000000002"
            },
        ),
    );
    pc.write(&format!("hosts/{name}/hardware.toml"), "");
}
#[test]
fn concurrent_hosts_keep_each_others_files_and_uncommitted_edits() {
    let shared = Shared::new();
    let address = shared.address();
    let cancel = Cancel::new();
    let a = Computer::empty("pc");
    setup(&a, "pc");
    let pc = host(&a, "pc");
    let first = pc.commit("Start pc", &[]).unwrap();
    pc.push(&address, &cancel).unwrap();
    let b = Computer::joining("laptop", &shared);
    setup(&b, "laptop");
    let laptop = host(&b, "laptop");
    laptop.commit("Start laptop", &[]).unwrap();
    laptop.push(&address, &cancel).unwrap();
    a.write("hosts/pc/home/document", "mine");
    let approved = pc.commit("Include one document", &[]).unwrap();
    a.write("hosts/pc/home/document", "still editing");
    assert!(matches!(
        pc.push_known(&address, &cancel, &[approved]).unwrap(),
        Pushed::Done { .. }
    ));
    assert_eq!(a.read("hosts/pc/home/document"), "still editing");
    assert_eq!(shared.git(&["show", "main:hosts/pc/home/document"]), "mine");
    assert_eq!(
        a.read("hosts/laptop/doma.toml"),
        b.read("hosts/laptop/doma.toml")
    );
    assert!(laptop.look(&address, &cancel).unwrap().is_empty());
    b.write("hosts/pc/home/document", "hand edit in sibling");
    b.write("hosts/laptop/secrets/keys.toml", "private");
    laptop.commit("My keys", &[]).unwrap();
    assert_eq!(b.git(&["show", "HEAD:hosts/pc/home/document"]), "mine");
    assert_eq!(laptop.versions(0).unwrap().len(), 2);
    assert_eq!(pc.versions(0).unwrap().len(), 2);
    assert_eq!(pc.file_versions("~/document").unwrap().len(), 1);
    assert!(!pc.diff(&[]).unwrap().contains("laptop"));
    pc.visit(&first).unwrap();
    pc.end_visit().unwrap();
    assert_eq!(a.read("hosts/pc/home/document"), "still editing");
    assert_eq!(
        a.read("hosts/laptop/doma.toml"),
        b.read("hosts/laptop/doma.toml")
    );
    assert!(!b.git(&["status", "--porcelain"]).contains("hosts/laptop"));
}

#[test]
fn a_replacement_is_not_a_sibling_even_on_the_same_disk() {
    let shared = Shared::new();
    let address = shared.address();
    let cancel = Cancel::new();
    let a = Computer::empty("pc");
    setup(&a, "pc");
    let pc = host(&a, "pc");
    pc.commit("Start", &[]).unwrap();
    pc.push(&address, &cancel).unwrap();
    let b = Computer::joining("pc", &shared);
    let replacement = host(&b, "pc");
    b.write(
        "hosts/pc/installation",
        "00112233-4455-6677-8899-000000000099\n",
    );
    b.write("hosts/pc/hardware.toml", "platform = \"x86_64-linux\"\n");
    assert!(replacement.undo(&[]).is_err());
    let edits = replacement.uncommitted().unwrap();
    assert!(edits.len() > 1);
    for edit in edits {
        assert!(replacement.commit("Partial", &[edit.id]).is_err());
    }
    replacement.commit("Replace", &[]).unwrap();
    assert_eq!(replacement.versions(0).unwrap().len(), 2);
    replacement.push(&address, &cancel).unwrap();
    assert!(!pc.look(&address, &cancel).unwrap().is_empty());
    assert!(matches!(pc.get_changes(&[], &NoKey), Err(Error::Replaced)));
}

#[test]
fn renaming_moves_only_the_selected_setup_and_checks_for_collisions() {
    let shared = Shared::new();
    let address = shared.address();
    let cancel = Cancel::new();
    let a = Computer::empty("pc");
    setup(&a, "pc");
    let pc = host(&a, "pc");
    pc.commit("Start", &[]).unwrap();
    pc.push(&address, &cancel).unwrap();
    let b = Computer::joining("other", &shared);
    setup(&b, "other");
    let other = host(&b, "other");
    other.commit("Another setup", &[]).unwrap();
    other.push(&address, &cancel).unwrap();
    setup(&a, "laptop");
    assert!(pc.rename_host("laptop", || panic!("no registry")).is_err());
    assert!(
        pc.rename_host("../escape", || panic!("no registry"))
            .is_err()
    );
    pc.rename_host("desk", || panic!("no registry")).unwrap();
    assert!(!a.has("hosts/pc/doma.toml"));
    assert!(a.has("hosts/desk/doma.toml"));
    assert!(a.has("hosts/laptop/doma.toml"));
    let desk = host(&a, "desk");
    assert!(desk.uncommitted().unwrap().is_empty());
    let versions = desk.versions(0).unwrap();
    assert_eq!(versions.len(), 2);
    desk.visit(&versions[1].id).unwrap();
    desk.end_visit().unwrap();
    assert!(matches!(
        desk.push(&address, &cancel).unwrap(),
        Pushed::Done { .. }
    ));
    assert!(a.has("hosts/other/doma.toml"));
    assert!(!a.has("hosts/pc/doma.toml"));
    assert_eq!(
        shared.git(&["ls-tree", "--name-only", "main:hosts"]),
        "desk\nother"
    );
}

#[test]
fn reusing_a_vacant_name_does_not_inherit_its_history() {
    let a = Computer::empty("pc");
    setup(&a, "pc");
    a.write("hosts/pc/home/notes", "former owner");
    let pc = host(&a, "pc");
    let old = pc.commit("Start", &[]).unwrap();
    pc.rename_host("office", || panic!("no keys")).unwrap();
    setup(&a, "pc");
    a.write(
        "hosts/pc/installation",
        "00112233-4455-6677-8899-000000000099\n",
    );
    let new = host(&a, "pc");
    assert!(matches!(new.versions(0), Err(Error::Replaced)));
    let first = new.commit("Different computer", &[]).unwrap();
    assert_eq!(new.versions(0).unwrap().len(), 1);
    assert_eq!(new.versions(0).unwrap()[0].id, first);
    assert!(new.file_versions("~/notes").unwrap().is_empty());
    assert!(new.read(&old, "home/notes").unwrap().is_none());
    assert!(new.setup_prefix(&old).is_err());
    assert!(new.visit(&old).is_err());
    let office = host(&a, "office");
    assert_eq!(office.versions(0).unwrap().len(), 2);
    assert_eq!(office.setup_prefix(&old).unwrap(), "hosts/pc/");
    assert_eq!(
        office.read(&old, "home/notes").unwrap().unwrap(),
        b"former owner"
    );
}

/// Two repositories with a profile at the root of each become one, and only the merge itself gives both computers a
/// folder. No other commit ever adds their `installation`.
fn moved_by_a_merge() -> Computer {
    let a = Computer::empty("pc");
    for name in ["pc", "laptop"] {
        a.git(&["checkout", "--quiet", "--orphan", name]);
        a.write("doma.toml", format!("name = \"{name}\"\n"));
        a.write("home/notes", format!("{name}, still alone"));
        a.git(&["add", "--all"]);
        a.git(&["commit", "--quiet", "--message", &format!("Only {name}")]);
    }
    a.git(&["checkout", "--quiet", "-B", "main"]);
    a.git(&["rm", "--quiet", "-r", "doma.toml", "home"]);
    for name in ["pc", "laptop"] {
        setup(&a, name);
        a.write(&format!("hosts/{name}/home/notes"), name);
    }
    merge(&a, ["pc", "laptop"], "Both in one");
    a
}

/// Makes the files in the folder a merge of these two, whatever each of them has.
fn merge(a: &Computer, [first, second]: [&str; 2], message: &str) {
    a.git(&["add", "--all"]);
    let tree = a.git(&["write-tree"]);
    let merged = a.git(&[
        "commit-tree",
        "-p",
        first,
        "-p",
        second,
        "-m",
        message,
        &tree,
    ]);
    a.git(&["reset", "--quiet", "--hard", &merged]);
}

/// Somebody else's commit on top of this one, with the same files.
fn aside(a: &Computer, from: &str) -> String {
    let files = format!("{from}^{{tree}}");
    a.git(&["commit-tree", "-p", from, "-m", "Aside", &files])
}

fn messages(repository: &Repository) -> Vec<String> {
    let versions = repository.versions(0).unwrap();
    versions.into_iter().map(|v| v.message).collect()
}

#[test]
fn a_computer_that_came_in_with_a_merge_has_a_history() {
    let a = moved_by_a_merge();
    let (pc, laptop) = (host(&a, "pc"), host(&a, "laptop"));
    let began = a.head();
    for computer in [&pc, &laptop] {
        assert_eq!(messages(computer), ["Both in one"]);
        assert!(computer.versions(0).unwrap()[0].current);
    }

    let before = a.read("hosts/laptop/doma.toml");
    a.write("hosts/laptop/doma.toml", format!("{before}# later\n"));
    a.write("hosts/laptop/home/notes", "later");
    laptop.commit("Write more", &[]).unwrap();
    assert_eq!(messages(&laptop), ["Write more", "Both in one"]);
    assert_eq!(messages(&pc), ["Both in one"]);
    assert_eq!(laptop.setup_prefix(&began).unwrap(), "hosts/laptop/");
    assert_eq!(
        laptop.read(&began, "home/notes").unwrap().unwrap(),
        b"laptop"
    );
    laptop.visit(&began).unwrap();
    assert_eq!(a.read("hosts/laptop/doma.toml"), before);
    laptop.end_visit().unwrap();
    assert!(a.read("hosts/laptop/doma.toml").ends_with("# later\n"));

    // One side has these computers already, and the other never had any. Nothing begins there.
    let stranger = aside(&a, "pc");
    merge(&a, ["main", &stranger], "Mine first");
    merge(&a, [&stranger, "main"], "Mine second");
    assert_eq!(messages(&laptop), ["Write more", "Both in one"]);
    laptop
        .rename_host("desk", || panic!("no registry"))
        .unwrap();
    let desk = host(&a, "desk");
    assert_eq!(
        messages(&desk),
        ["Rename this computer to desk", "Write more", "Both in one"]
    );
    assert_eq!(desk.read(&began, "home/notes").unwrap().unwrap(), b"laptop");
}

#[test]
fn a_merge_can_also_replace_or_rename_a_computer() {
    let a = moved_by_a_merge();
    let began = a.head();
    let stranger = aside(&a, "pc");
    a.write(
        "hosts/laptop/installation",
        "00112233-4455-6677-8899-000000000099\n",
    );
    merge(&a, ["main", &stranger], "Replace it");
    let laptop = host(&a, "laptop");
    assert_eq!(messages(&laptop), ["Replace it", "Both in one"]);
    assert_eq!(laptop.setup_prefix(&began).unwrap(), "hosts/laptop/");

    // Both sides may know the old name, or only one of them, and that can be either.
    let mut said = vec!["Replace it", "Both in one"];
    let mut old = "laptop";
    for name in ["desk", "office", "attic"] {
        a.git(&["mv", &format!("hosts/{old}"), &format!("hosts/{name}")]);
        let sibling = aside(&a, "main");
        let sides = match name {
            "desk" => ["main", &sibling],
            "office" => ["main", &stranger],
            _ => [stranger.as_str(), "main"],
        };
        merge(&a, sides, name);
        said.insert(0, name);
        old = name;
        let renamed = host(&a, name);
        assert_eq!(messages(&renamed), said);
        assert_eq!(renamed.setup_prefix(&began).unwrap(), "hosts/laptop/");
        assert_eq!(
            renamed.read(&began, "home/notes").unwrap().unwrap(),
            b"laptop"
        );
    }
}

#[test]
fn a_replacement_on_a_computer_with_a_slow_clock_keeps_the_history() {
    let a = Computer::empty("pc");
    setup(&a, "pc");
    let pc = host(&a, "pc");
    let began = pc.commit("Start", &[]).unwrap();
    let sibling = aside(&a, "main");
    a.write(
        "hosts/pc/installation",
        "00112233-4455-6677-8899-000000000099\n",
    );
    a.git(&["add", "--all"]);
    let tree = a.git(&["write-tree"]);
    let by = "Amber <amber@example.org> 1000000000 +0000";
    a.write(
        "commit",
        format!("tree {tree}\nparent {began}\nauthor {by}\ncommitter {by}\n\nReplace\n"),
    );
    let replaced = a.git(&["hash-object", "-t", "commit", "-w", "commit"]);
    a.remove("commit");
    merge(&a, [&replaced, &sibling], "Get changes");
    assert_eq!(messages(&pc), ["Replace", "Start"]);
    for version in [&replaced, &began] {
        assert_eq!(pc.setup_prefix(version).unwrap(), "hosts/pc/");
    }
}
