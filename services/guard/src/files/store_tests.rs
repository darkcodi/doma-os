use super::super::nix::{Info, Nix};
use super::*;
use std::os::unix::fs::symlink;
use std::sync::Arc;

/// A program and a library as small as they can be.
pub fn elf(is_program: bool) -> Vec<u8> {
    let mut file = vec![0; 200];
    file[..4].copy_from_slice(b"\x7fELF");
    file[16] = 3;
    file[32] = 64;
    file[54] = 56;
    file[56] = 1;
    file[64] = if is_program { 3 } else { 1 };
    file
}

#[derive(Default)]
pub struct World {
    pub info: BTreeMap<String, Info>,
    pub systems: BTreeMap<PathBuf, BTreeSet<String>>,
    pub apps: Vec<(String, Vec<String>)>,
    pub works_out: BTreeMap<String, BTreeSet<String>>,
    asked: usize,
    own_apps: Option<PathBuf>,
    pub is_silent: bool,
    /// It says where a folder is from, and then nothing more.
    pub forgets_systems: bool,
}

#[derive(Clone, Default)]
pub struct Made(pub Arc<Mutex<World>>);

impl Nix for Made {
    fn info(&self, folders: &[String], all: bool) -> std::io::Result<BTreeMap<String, Info>> {
        let mut world = self.0.lock().unwrap();
        world.asked += 1;
        if world.is_silent {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let mut found = BTreeMap::new();
        let mut open = folders.to_vec();
        while let Some(name) = open.pop() {
            if let Some(info) = world.info.get(&name)
                && found.insert(name, info.clone()).is_none()
                && all
            {
                open.extend(info.needs());
            }
        }
        Ok(found)
    }

    fn systems(&self) -> Vec<PathBuf> {
        self.0.lock().unwrap().systems.keys().cloned().collect()
    }

    fn sources(&self) -> Vec<PathBuf> {
        self.systems()
    }

    fn own_apps(&self) -> Option<PathBuf> {
        self.0.lock().unwrap().own_apps.clone()
    }

    fn everything_in(&self, systems: &[PathBuf]) -> std::io::Result<BTreeSet<String>> {
        let world = self.0.lock().unwrap();
        if world.forgets_systems {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let all = systems.iter().flat_map(|system| &world.systems[system]);
        Ok(all.cloned().collect())
    }

    fn apps(&self) -> Vec<(String, Vec<String>)> {
        self.0.lock().unwrap().apps.clone()
    }

    fn works_out(&self, app: &str) -> std::io::Result<BTreeSet<String>> {
        let world = self.0.lock().unwrap();
        Ok(world.works_out.get(app).cloned().unwrap_or_default())
    }
}

pub struct Computer {
    pub folder: tempfile::TempDir,
    pub nix: Made,
}

/// Where a folder is from.
pub enum From {
    Cache,
    Built,
    Added,
}

impl Default for Computer {
    fn default() -> Computer {
        Computer {
            folder: tempfile::tempdir().unwrap(),
            nix: Made::default(),
        }
    }
}

impl Computer {
    pub fn new() -> Computer {
        Computer::default()
    }

    pub fn name(short: &str) -> String {
        let mut hash = String::new();
        for byte in short
            .bytes()
            .cycle()
            .filter(u8::is_ascii_alphanumeric)
            .take(32)
        {
            hash.push(byte.into());
        }
        format!("{hash}-{short}")
    }

    pub fn has(&self, short: &str, from: From, files: &[&str], needs: &[&str]) -> String {
        let name = Self::name(short);
        let root = self.folder.path().join("store").join(&name);
        fs::create_dir_all(&root).unwrap();
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let text = match file.contains(".so") {
                true => elf(false),
                false if file.ends_with(".sh") => b"#!/bin/sh\n".to_vec(),
                false => elf(true),
            };
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o555)).unwrap();
        }
        let references: Vec<String> = needs
            .iter()
            .map(|short| format!("/nix/store/{}", Self::name(short)))
            .collect();
        let info = serde_json::json!({
            "ca": matches!(from, From::Added).then_some("fixed:sha256:x"),
            "ultimate": matches!(from, From::Built),
            "references": references,
            "signatures": ["cache.nixos.org-1:wrong"],
        });
        self.nix
            .0
            .lock()
            .unwrap()
            .info
            .insert(name.clone(), serde_json::from_value(info).unwrap());
        name
    }

    pub fn store(&self) -> Store {
        Store::new(
            self.folder.path().join("store"),
            self.folder.path().join("proven.json"),
            Box::new(self.nix.clone()),
        )
    }

    fn asked(&self) -> usize {
        std::mem::take(&mut self.nix.0.lock().unwrap().asked)
    }
}

fn wanted(programs: &[&str]) -> Wanted {
    Wanted {
        programs: programs
            .iter()
            .map(|program| Program::from(*program))
            .collect(),
        own: BTreeSet::from([("doma-room".into(), "bin/doma-room".into())]),
    }
}

/// `openssh-10.6p2/bin/ssh`
fn short(paths: impl IntoIterator<Item = PathBuf>) -> Vec<String> {
    let of = |path: PathBuf| {
        let text = path
            .to_str()
            .unwrap()
            .split_once("/store/")
            .unwrap()
            .1
            .to_owned();
        text[33..].to_owned()
    };
    paths.into_iter().map(of).collect()
}

#[test]
fn only_real_programs_are_found() {
    let computer = Computer::new();
    computer.has("glibc-2.42", From::Cache, &["lib/libc.so.6"], &[]);
    computer.has(
        "openssl-3.6.1",
        From::Cache,
        &["lib/libcrypto.so.3"],
        &["glibc-2.42"],
    );
    computer.has(
        "openssl-3.5.0",
        From::Cache,
        &["lib/libcrypto.so.3"],
        &["glibc-2.42"],
    );
    computer.has("openssl-3.9.9", From::Added, &["lib/libcrypto.so.3"], &[]);
    let files = ["bin/ssh", "bin/ssh-add", "bin/ssh-keygen", "bin/scp"];
    computer.has(
        "openssh-10.6p2",
        From::Cache,
        &files,
        &["openssl-3.6.1", "glibc-2.42"],
    );
    // Two that somebody else has made. One of them says so with a wrong signature.
    computer.has("openssh-10.6p3", From::Added, &files, &[]);
    computer.has("openssh-10.6p4", From::Built, &files, &[]);
    // This one was built here, but root has installed the system that it is in.
    let own = computer.has(
        "doma-room-0.3.0",
        From::Built,
        &["bin/doma-room"],
        &["glibc-2.42"],
    );
    computer
        .nix
        .0
        .lock()
        .unwrap()
        .systems
        .insert("/nix/store/x-system".into(), BTreeSet::from([own]));
    let store = computer.store();
    let wanted = wanted(&[
        "openssh*:bin/ssh",
        "openssh*:bin/ssh-keygen",
        "bash:bin/bash",
    ]);
    let found = store.search(&wanted, None);
    let programs = found.programs.values().flatten().cloned();
    assert_eq!(
        short(programs),
        ["openssh-10.6p2/bin/ssh", "openssh-10.6p2/bin/ssh-keygen"]
    );
    assert_eq!(short(found.own.clone()), ["doma-room-0.3.0/bin/doma-room"]);
    let mut code = short(found.code.clone());
    code.sort();
    // The other openssl is as real as the first one, and the third one isn't.
    assert_eq!(
        code,
        [
            "doma-room-0.3.0",
            "glibc-2.42",
            "openssh-10.6p2",
            "openssl-3.5.0",
            "openssl-3.6.1"
        ]
    );

    // It is written down, so nobody asks again.
    computer.asked();
    let again = computer.store();
    let quick = again.search(&wanted, Some(&[]));
    assert_eq!(
        (quick.programs.clone(), quick.own, quick.code),
        (found.programs, found.own, found.code)
    );
    assert_eq!(computer.asked(), 0);
    // A folder that was made anew has to be proven anew.
    let place = computer
        .folder
        .path()
        .join("store")
        .join(Computer::name("openssh-10.6p2"));
    fs::rename(&place, computer.folder.path().join("old")).unwrap();
    computer.has("openssh-10.6p2", From::Added, &files, &[]);
    assert!(
        computer
            .store()
            .search(&wanted, Some(&[]))
            .programs
            .is_empty()
    );
    assert!(computer.store().search(&wanted, None).programs.is_empty());
}

#[test]
fn an_app_that_is_built_here_is_worked_out() {
    let computer = Computer::new();
    let real = computer.has(
        "1password-8.12",
        From::Built,
        &["share/1password/1password"],
        &[],
    );
    let false_one = computer.has(
        "1password-8.13",
        From::Built,
        &["share/1password/1password"],
        &[],
    );
    let store = computer.store();
    let wanted = wanted(&["1password*:share/1password/1password"]);
    // The owner's list says so, which proves nothing.
    computer.nix.0.lock().unwrap().apps = vec![
        ("vim".into(), vec!["x".into()]),
        ("1password".into(), vec![false_one]),
    ];
    assert!(store.search(&wanted, None).programs.is_empty());
    computer
        .nix
        .0
        .lock()
        .unwrap()
        .works_out
        .insert("1password".into(), BTreeSet::from([real]));
    assert!(
        store.search(&wanted, None).programs.is_empty(),
        "nothing has changed as far as it knows"
    );
    store.look_again();
    let found = store.search(&wanted, None);
    assert_eq!(
        short(found.programs.into_values().flatten()),
        ["1password-8.12/share/1password/1password"]
    );
}

#[test]
fn all_programs_of_a_package() {
    let computer = Computer::new();
    let files = [
        "bin/libreoffice.sh",
        "lib/libreoffice/program/soffice.bin",
        "lib/libreoffice/program/libsal.so",
        "lib/libreoffice/program/python",
    ];
    computer.has(
        "libreoffice-25.8-wrapped",
        From::Cache,
        &files[..1],
        &["libreoffice-25.8"],
    );
    let name = computer.has("libreoffice-25.8", From::Cache, &files, &[]);
    symlink(
        "/bin/sh",
        computer
            .folder
            .path()
            .join("store")
            .join(name)
            .join("bin/link"),
    )
    .unwrap();
    computer.has("libreoffice-fresh-26.2", From::Cache, &files, &[]);
    let found = computer.store().search(&wanted(&["libreoffice:*"]), None);
    // `python` does what others say, and nobody starts a library.
    assert_eq!(
        short(found.programs.into_values().flatten()),
        ["libreoffice-25.8/lib/libreoffice/program/soffice.bin"]
    );
    computer.has(
        "firefox-162.0",
        From::Cache,
        &[
            "lib/firefox/firefox",
            "lib/firefox/deep/firefox",
            "bin/firefox",
        ],
        &[],
    );
    let found = computer
        .store()
        .search(&wanted(&["firefox*:lib/firefox*/firefox*"]), None);
    assert_eq!(
        short(found.programs.into_values().flatten()),
        ["firefox-162.0/lib/firefox/firefox"]
    );
}

#[test]
fn what_is_new_in_the_store() {
    let computer = Computer::new();
    computer.has("openssh-10.6p2", From::Cache, &["bin/ssh"], &[]);
    let store = computer.store();
    let wanted = wanted(&["openssh*:bin/ssh"]);
    store.search(&wanted, None);
    assert_eq!(store.packages(), BTreeSet::from(["openssh".into()]));
    let new = computer.has("openssh-10.7p1", From::Cache, &["bin/ssh"], &[]);
    let info = computer.nix.0.lock().unwrap().info.remove(&new).unwrap();
    // Nix hasn't finished it.
    let found = |new: &[String]| {
        short(
            store
                .search(&wanted, Some(new))
                .programs
                .into_values()
                .flatten(),
        )
    };
    assert_eq!(
        found(std::slice::from_ref(&new)),
        ["openssh-10.6p2/bin/ssh"]
    );
    computer
        .nix
        .0
        .lock()
        .unwrap()
        .info
        .insert(new.clone(), info);
    assert_eq!(
        found(&[new]),
        ["openssh-10.6p2/bin/ssh", "openssh-10.7p1/bin/ssh"]
    );
}

/// Firefox loads the driver of the graphics card only once it runs, and it opens its profile meanwhile.
#[test]
fn what_a_program_can_load_later() {
    let computer = Computer::new();
    computer.has("firefox-162.0", From::Cache, &["lib/firefox/firefox"], &[]);
    computer.has("mesa-26.2", From::Built, &["lib/dri.so"], &[]);
    computer.has("fcitx-5.1", From::Cache, &["lib/qt.so"], &[]);
    computer.has("my-library-1", From::Built, &["lib/mine.so"], &[]);
    let system = computer.has("system-1", From::Built, &[], &["mesa-26.2"]);
    let own = computer.has(
        "doma-apps",
        From::Built,
        &[],
        &["fcitx-5.1", "my-library-1"],
    );
    {
        let mut nix = computer.nix.0.lock().unwrap();
        let all = BTreeSet::from([system.clone(), Computer::name("mesa-26.2")]);
        nix.systems
            .insert(Path::new("/nix/store").join(system), all);
        nix.own_apps = Some(Path::new("/nix/store").join(own));
    }
    let wanted = wanted(&["firefox*:lib/firefox*/firefox*"]);
    let store = computer.store();
    let first = store.search_first(&wanted);
    assert_eq!(short(first.code), ["firefox-162.0"]);
    let mut code = short(store.search(&wanted, None).code);
    code.sort();
    assert_eq!(
        code,
        ["fcitx-5.1", "firefox-162.0", "mesa-26.2", "system-1"]
    );
    let again = short(computer.store().search(&wanted, Some(&[])).code);
    assert_eq!(again.len(), 4);
    // What is new of these is nothing that a program of the list needs.
    assert_eq!(store.packages(), BTreeSet::from(["firefox".into()]));
}

/// An answer that never came is no no. It would count until there is a new system, and keep the owner out until then.
#[test]
fn nix_says_half_of_it() {
    let computer = Computer::new();
    let own = computer.has("doma-room-0.3.0", From::Built, &["bin/doma-room"], &[]);
    let folders = BTreeSet::from([own.clone()]);
    {
        let mut nix = computer.nix.0.lock().unwrap();
        nix.systems
            .insert("/nix/store/x-system".into(), folders.clone());
        nix.forgets_systems = true;
    }
    let store = computer.store();
    let proven = store.prove(&folders);
    assert!(proven.real.is_empty() && proven.is_unsure);
    computer.nix.0.lock().unwrap().forgets_systems = false;
    assert_eq!(store.prove(&folders).real, folders);
    // This one is a no.
    let other = computer.has("doma-room-0.3.1", From::Built, &["bin/doma-room"], &[]);
    let proven = store.prove(&BTreeSet::from([other]));
    assert_eq!(proven, Proven::default());
}

const ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Paint\nExec=paint %U\n";

fn installed_app(from: From) -> (Computer, PathBuf, PathBuf) {
    let computer = Computer::new();
    let package = computer.has("paint-2.0", from, &[], &[]);
    let set = computer.has("doma-apps", From::Built, &[], &[]);
    let root = computer.folder.path().join("store");
    let package = root.join(package);
    let set = root.join(set);
    for folder in ["bin", "share/applications"] {
        fs::create_dir_all(package.join(folder)).unwrap();
        fs::create_dir_all(set.join(folder)).unwrap();
    }
    let desktop = "share/applications/org.example.Paint.desktop";
    fs::write(package.join(desktop), ENTRY).unwrap();
    let mut image = elf(true);
    image[4..6].copy_from_slice(&[2, 1]);
    fs::write(package.join("bin/paint"), image).unwrap();
    for (file, mode) in [(desktop, 0o444), ("bin/paint", 0o555)] {
        fs::set_permissions(package.join(file), fs::Permissions::from_mode(mode)).unwrap();
        symlink(package.join(file), set.join(file)).unwrap();
    }
    computer.nix.0.lock().unwrap().own_apps = Some(set.clone());
    (computer, package, set)
}

#[test]
fn only_the_installed_desktop_and_its_own_program_count() {
    let (computer, package, set) = installed_app(From::Cache);
    let store = computer.store();
    let app = "org.example.Paint";
    let program = package.join("bin/paint");
    let (id, path, hash) = store.installed(app).unwrap();
    assert_eq!(id, app);
    assert_eq!(Path::new(&path), program);
    assert_eq!(
        hash,
        doma_launch_proof::launch::digest(fs::File::open(&program).unwrap()).unwrap()
    );
    for other in [
        "paint",
        "org.example.paint",
        "org.example.Paint.desktop",
        "../org.example.Paint",
        "download.paint",
        "flathub.paint",
    ] {
        assert!(store.installed(other).is_none(), "{other}");
    }
    let other = computer.has("paint-1.0", From::Cache, &["bin/paint"], &[]);
    let old = store.folder.join(other);
    fs::remove_file(set.join("bin/paint")).unwrap();
    symlink(old.join("bin/paint"), set.join("bin/paint")).unwrap();
    assert!(store.installed(app).is_none());
    let alias = "share/applications/alias.desktop";
    symlink(
        package.join("share/applications/org.example.Paint.desktop"),
        set.join(alias),
    )
    .unwrap();
    assert!(store.installed("alias").is_none());
}

#[test]
fn an_app_set_cannot_prove_a_package_or_select_another_command() {
    let app = "org.example.Paint";
    for from in [From::Built, From::Added] {
        let (computer, package, _) = installed_app(from);
        let name = package.file_name().unwrap().to_str().unwrap().to_owned();
        computer
            .nix
            .0
            .lock()
            .unwrap()
            .apps
            .push(("paint".into(), vec![name]));
        assert!(computer.store().installed(app).is_none());
    }
    let (computer, package, _) = installed_app(From::Cache);
    let store = computer.store();
    computer.nix.0.lock().unwrap().is_silent = true;
    assert!(store.installed(app).is_none());
    computer.nix.0.lock().unwrap().is_silent = false;
    let desktop = package.join("share/applications/org.example.Paint.desktop");
    for exec in [
        "sh -c paint",
        "paint --install",
        "paint %U %f",
        "paint\nExec=paint",
        "paint\n[Desktop Entry]\nExec=paint",
        "paint\nHidden=true",
        "paint\nTerminal=true",
        "paint\nTryExec=other",
        "paint\nPath=/tmp",
        "paint\nX-Doma-Exec=paint",
        "paint\nDBusActivatable=true",
        "../bin/paint",
        "/usr/bin/paint",
    ] {
        fs::remove_file(&desktop).unwrap();
        fs::write(&desktop, ENTRY.replace("paint %U", exec)).unwrap();
        fs::set_permissions(&desktop, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(store.installed(app).is_none(), "{exec}");
    }
    fs::remove_file(&desktop).unwrap();
    fs::write(
        &desktop,
        ENTRY.replace("paint %U", package.join("bin/paint").to_str().unwrap()),
    )
    .unwrap();
    fs::set_permissions(&desktop, fs::Permissions::from_mode(0o444)).unwrap();
    assert!(store.installed(app).is_some());
}

#[test]
fn a_managed_desktop_refuses_wrappers_aliases_and_libraries() {
    let (computer, package, set) = installed_app(From::Cache);
    let store = computer.store();
    let app = "org.example.Paint";
    let program = package.join("bin/paint");
    let mut wrapper = fs::read(&program).unwrap();
    wrapper.extend_from_slice(b"makeCWrapper '/other-program'");
    let mut library = elf(false);
    library[4..6].copy_from_slice(&[2, 1]);
    for image in [wrapper, b"#!/bin/sh\n".to_vec(), library] {
        fs::remove_file(&program).unwrap();
        fs::write(&program, image).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o555)).unwrap();
        assert!(store.installed(app).is_none());
    }
    fs::remove_file(&program).unwrap();
    symlink("/dev/null", &program).unwrap();
    assert!(store.installed(app).is_none());
    fs::rename(set.join("bin"), set.join("elsewhere")).unwrap();
    symlink("elsewhere", set.join("bin")).unwrap();
    assert!(store.installed(app).is_none());
}

/// The test selects an immutable set in place of the owner's current one.
/// Ask Nix offline about just the expected output. Never start the app.
#[test]
#[ignore = "needs a Nix store with a cached direct ELF and its app set"]
fn installed_desktop_in_a_read_only_store() {
    use super::super::nix::{Real, name};
    let set = PathBuf::from(std::env::var_os("DOMA_PROOF_SET").unwrap());
    let app = std::env::var("DOMA_PROOF_APP").unwrap();
    let program = PathBuf::from(std::env::var_os("DOMA_PROOF_PROGRAM").unwrap());
    let output = name(&program).unwrap();
    let nix = Real {
        owner: String::new(),
    };
    let info = nix.info(std::slice::from_ref(&output), false).unwrap();
    assert!(info[&output].is_from_a_cache());
    let made = Made::default();
    {
        let mut world = made.0.lock().unwrap();
        world.info = info;
        world.own_apps = Some(set);
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(
        "/nix/store".into(),
        dir.path().join("proof"),
        Box::new(made),
    );
    let (id, path, digest) = store.installed(&app).unwrap();
    assert_eq!(Path::new(&path), program);
    let image = doma_launch_proof::launch::Verified::open(&id, &program, &digest).unwrap();
    assert!(image.for_app(&app).is_ok());
    assert!(image.for_app("another.app").is_err());
    assert!(doma_launch_proof::launch::Verified::open(&id, &program, &"0".repeat(64)).is_err());
}
