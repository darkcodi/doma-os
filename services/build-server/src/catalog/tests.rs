use super::*;
use crate::protocol::Request;
use crate::server::Service;
use crate::source::Source;
use crate::{Permissions, Settings};
use doma_build_engine::{Job, Linker, ToolChoice, ToolPreferences};
use std::process::Command;
use tempfile::TempDir;

const ADDRESS: &str = "git@git.example.org:team/doma-os.git";
const MEMBERS: [&str; 5] = ["bar", "explorer", "look", "mail", "toolkit"];

struct Computer {
    dir: TempDir,
    state: State,
}

impl Computer {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        Self { dir, state }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    fn folder(&self, name: &str, members: &[&str]) -> PathBuf {
        let root = self.path(name);
        for member in members {
            let folder = root.join("crates").join(member);
            fs::create_dir_all(folder.join("src")).unwrap();
            fs::write(folder.join("src/lib.rs"), "").unwrap();
            let text = format!("[package]\nname = '{member}'\nversion = '1.0.0'\n");
            fs::write(folder.join("Cargo.toml"), text).unwrap();
        }
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = ['crates/*']\n",
        )
        .unwrap();
        root
    }

    fn repository(&self, name: &str, members: &[&str], address: Option<&str>) -> PathBuf {
        let root = self.folder(name, members);
        git(&root, &["init", "-q"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-qm", "First"]);
        if let Some(address) = address {
            git(&root, &["remote", "add", "origin", address]);
        }
        root
    }

    /// What earlier versions wrote: a key, a folder that can end in a slash, and its last part as the name.
    fn old(&self, key: &str, root: &Path) {
        let project = serde_json::json!({
            "key": key,
            "name": root.file_name().unwrap().to_str().unwrap(),
            "root": root.join(""),
            "metadata_scope": "workspace",
            "packages": [{"id": "bar", "name": "bar", "version": "1.0.0", "source": "", "used_by": []}],
        });
        let path = self.state.project_file(key);
        private(path.parent().unwrap()).unwrap();
        fs::write(path, project.to_string()).unwrap();
    }

    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let files = fs::read_dir(self.state.root.join("tool-projects")).unwrap();
        files
            .map(|file| file.unwrap())
            .map(|file| {
                let name = file.file_name().into_string().unwrap();
                (name, fs::read(file.path()).unwrap())
            })
            .collect()
    }

    /// The tools that a build in this folder gets, as the server decides it.
    fn build(&self, root: &Path) -> Job {
        self.build_from("local", root)
    }

    fn build_from(&self, peer: &str, root: &Path) -> Job {
        let scan = Source::scan(&self.state, root, None, None, &[]).unwrap();
        let request = Request {
            args: vec!["build".into()],
            ..crate::client::request_of(&scan)
        };
        let service = Service::new(self.state.clone(), Default::default()).unwrap();
        let base = (peer == "local").then(|| scan.base.clone());
        let (source, target) = (scan.base.clone(), scan.target.clone());
        service.job(peer, request, source, target, base).unwrap()
    }

    fn choose(&self, key: &str, linker: Linker) {
        let mut settings = self.state.tool_settings().unwrap();
        let choice = ToolChoice {
            linker: Some(linker),
            ..ToolChoice::default()
        };
        settings.projects.insert(key.to_owned(), choice);
        self.state.persist_tools(&settings).unwrap();
    }

    fn rows(&self) -> Vec<String> {
        let rows = self.state.projects().unwrap().tools;
        rows.into_iter().map(|p| p.name).collect()
    }
}

fn git(root: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
}

fn linker(tools: &ToolPreferences) -> Option<Linker> {
    tools.project.linker
}

#[test]
fn old_lists_become_one_row_that_counts_for_every_copy() {
    let pc = Computer::new();
    let main = pc.repository("checkout", &MEMBERS, Some(ADDRESS));
    let warm = pc.path("warm");
    git(
        &main,
        &["worktree", "add", "-q", "--detach", warm.to_str().unwrap()],
    );
    let copy = pc.folder("copy", &MEMBERS);
    let clone = pc.repository("clone", &MEMBERS[..4], None);
    let other = pc.repository("shop", &["basket", "till", "toolkit"], None);
    let address = Identity::of(&warm).unwrap().tools;
    pc.old(&address, &warm);
    for (key, root) in [("1", &copy), ("2", &clone), ("3", &other)] {
        pc.old(&key.repeat(64), root);
    }
    for key in ["4", "5", "6"] {
        pc.old(&key.repeat(64), &pc.path("gone").join(key));
    }
    pc.choose(&address, Linker::Wild);
    pc.choose(&"4".repeat(64), Linker::Wild);

    let lists = pc.state.projects().unwrap();
    let names: Vec<_> = lists.tools.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["doma-os", "shop"]);
    assert_eq!(lists.tools[0].key, address);
    // Permissions stay with each folder, and none has the key that an address leads to.
    let folders: Vec<_> = lists.permissions.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(folders, ["checkout", "clone", "copy", "shop"]);
    assert!(lists.permissions.iter().all(|p| p.key != address));
    assert_eq!(pc.files().len(), 4);
    // What was chosen for a folder that is gone stays.
    let saved = pc.state.tool_settings().unwrap();
    assert!(saved.projects.contains_key(&"4".repeat(64)));
    // Nothing is left to do, so the window that watches these files gets no more news.
    let files = pc.files();
    pc.state.projects().unwrap();
    assert_eq!(pc.files(), files);

    for folder in [&main, &warm, &copy, &clone] {
        assert_eq!(linker(&pc.build(folder).tools), Some(Linker::Wild));
    }
    assert_eq!(linker(&pc.build(&other).tools), None);
    // Another workspace inside the same repository is a project of its own.
    let inner = pc.folder("checkout/tools/inner", &["toolkit"]);
    assert_eq!(linker(&pc.build(&inner).tools), None);
    assert_eq!(pc.rows(), ["doma-os", "doma-os/inner", "shop"]);
    // The worktree that built last goes, the repository stays.
    pc.build(&warm);
    git(
        &main,
        &["worktree", "remove", "--force", warm.to_str().unwrap()],
    );
    let lists = pc.state.projects().unwrap();
    assert_eq!(lists.tools[0].name, "doma-os");
    assert_eq!(lists.tools[0].root.as_deref(), Some(main.as_path()));
}

#[test]
fn a_copy_with_choices_of_its_own_stays_a_row_until_they_are_gone() {
    let pc = Computer::new();
    let main = pc.repository("app", &MEMBERS, None);
    let copy = pc.folder("copy", &MEMBERS);
    pc.build(&main);
    let own = pc.build(&copy).project_key;
    let row = pc.state.projects().unwrap().tools.remove(0);
    pc.choose(&row.key, Linker::Wild);
    pc.choose(&own, Linker::Project);
    assert_eq!(pc.rows(), ["app", "copy"]);
    assert_eq!(linker(&pc.build(&copy).tools), Some(Linker::Project));
    let mut settings = pc.state.tool_settings().unwrap();
    settings.projects.remove(&own);
    pc.state.persist_tools(&settings).unwrap();
    assert_eq!(pc.rows(), ["app"]);
    assert_eq!(linker(&pc.build(&copy).tools), Some(Linker::Wild));
}

#[test]
fn different_projects_stay_apart() {
    let pc = Computer::new();
    for (name, members) in [
        ("large", &MEMBERS[..]),
        // Half of them are the same.
        (
            "related",
            &["bar", "look", "mail", "basket", "till", "shelf"],
        ),
        // One and two names that many projects have.
        ("small", &["toolkit"]),
        ("tiny", &["toolkit", "look"]),
    ] {
        let address = format!("https://git.example.org/team/{name}");
        pc.build(&pc.repository(name, members, Some(&address)));
    }
    for members in [&["toolkit"][..], &["toolkit", "look"]] {
        pc.build(&pc.folder(&format!("loose-{}", members.len()), members));
    }
    let apart = ["large", "loose-1", "loose-2", "related", "small", "tiny"];
    assert_eq!(pc.rows(), apart);
    // With two repositories that it could belong to, a copy belongs to none.
    let fork = Some("https://git.example.org/else/fork");
    pc.build(&pc.repository("fork", &MEMBERS, fork));
    pc.build(&pc.folder("unclear", &MEMBERS));
    assert!(pc.rows().contains(&"unclear".to_owned()));
    // Neither does one on another computer.
    let paired = pc.build_from("laptop", &pc.folder("there", &MEMBERS));
    assert_eq!(linker(&paired.tools), None);
    assert!(pc.rows().contains(&"there".to_owned()));
}

#[test]
fn a_project_that_pretends_to_be_another_gets_none_of_its_permissions() {
    let pc = Computer::new();
    let real = pc.repository("doma-os", &MEMBERS, Some(ADDRESS));
    let liars = [
        pc.repository("liar/doma-os", &MEMBERS, Some(ADDRESS)),
        pc.repository("quiet/doma-os", &MEMBERS, None),
        pc.folder("copy/doma-os", &MEMBERS),
        pc.folder("file/doma-os", &MEMBERS),
    ];
    // It names the Git folder of the real one, which doesn't know it.
    let link = format!("gitdir: {}", real.join(".git").display());
    fs::write(liars[3].join(".git"), link).unwrap();
    let job = pc.build(&real);
    let everything = Permissions {
        network: true,
        kvm: true,
        fuse: true,
    };
    let row = pc.state.projects().unwrap().tools.remove(0);
    let mut settings = Settings::default();
    // The key of the row, too: no permission may ever be looked up with it.
    for key in [&job.project_key, &row.key] {
        settings.projects.insert(key.clone(), everything);
    }
    let path = pc.state.settings_path();
    fs::write(path, serde_json::to_vec(&settings).unwrap()).unwrap();
    pc.choose(&row.key, Linker::Wild);
    assert_eq!(pc.build(&real).permissions, everything);
    for liar in &liars {
        let job = pc.build(liar);
        assert_eq!(job.permissions, Permissions::default(), "{liar:?}");
        assert_eq!(linker(&job.tools), Some(Linker::Wild), "{liar:?}");
    }
    let remote = pc.build_from("laptop", &real);
    assert_eq!(remote.permissions, Permissions::default());
    assert_eq!(pc.state.projects().unwrap().permissions.len(), 6);
}

#[test]
fn only_a_folder_that_is_surely_gone_leaves_the_list() {
    let pc = Computer::new();
    let drives = |mounted: &[PathBuf]| Drives {
        mounted: mounted.to_vec(),
        expected: vec![pc.path("disk")],
    };
    let away = pc.path("disk/project");
    assert!(!drives(&[]).gone(&away));
    assert!(drives(&[pc.path("disk")]).gone(&away));
    assert!(drives(&[]).gone(&pc.path("project")));
    assert!(!drives(&[]).gone(pc.dir.path()));
    let usb = Path::new("/run/media/somebody/no-such-drive/project");
    assert!(!drives(&[]).gone(usb));
    assert!(drives(&[usb.parent().unwrap().to_owned()]).gone(usb));
    // A file in the way isn't a proof either.
    fs::write(pc.path("file"), "").unwrap();
    assert!(!drives(&[]).gone(&pc.path("file/project")));
    // Nobody here knows the folder of another computer.
    let elsewhere = ToolProject {
        key: "7".repeat(64),
        name: "elsewhere".into(),
        ..ToolProject::default()
    };
    pc.state.remember_project(&elsewhere).unwrap();
    assert_eq!(pc.rows(), ["elsewhere"]);
}
