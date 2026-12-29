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
