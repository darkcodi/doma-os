use super::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

/// A home folder and a system, with one entry for each kind of app.
struct Disk(tempfile::TempDir);

impl Disk {
    fn new() -> Disk {
        Disk(tempfile::tempdir().unwrap())
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.path().canonicalize().unwrap().join(path)
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn link(&self, path: &str, to: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(to, path).unwrap();
    }

    /// `own`, `downloads` and `flathub` are the folders that a session has. `{}` in the command is the folder of all of this.
    fn entry(&self, place: &str, id: &str, exec: &str) {
        let place = match place {
            "own" => "home/.local/share",
            "downloads" => "home/.local/share/doma/downloads",
            "flathub" => "home/.local/share/doma/flathub",
            place => place,
        };
        let exec = exec.replace("{}", self.at("").to_str().unwrap().trim_end_matches('/'));
        self.write(
            &format!("{place}/applications/{id}.desktop"),
            &format!(
                "[Desktop Entry]\nType=Application\nName=An app\nComment=Does things\nExec={exec}\n"
            ),
        );
    }

    fn finder(&self) -> Finder {
        let places = Places::from_environment(|name| match name {
            "XDG_DATA_HOME" => Some(self.at("home/.local/share").into()),
            "XDG_DATA_DIRS" => std::env::join_paths([
                self.at("home/.local/share/doma/downloads"),
                self.at("home/.local/share/doma/flathub"),
                self.at("system"),
            ])
            .ok(),
            "PATH" => Some(self.at("bin").into()),
            _ => None,
        });
        Finder {
            places,
            proc: self.at("proc"),
        }
    }

    /// Without what stands before it.
    fn finds(&self, id: &str) -> Result<String, Unknown> {
        let path = self.finder().look(id, None).path?;
        let path = path.strip_prefix(self.at("")).unwrap();
        Ok(path.to_str().unwrap().to_owned())
    }

    /// What the kernel says about a process.
    fn process(&self, number: u32, program: &Path, group: &str) {
        self.write(&format!("proc/{number}/cgroup"), &format!("0::{group}\n"));
        symlink(program, self.at(&format!("proc/{number}/exe"))).unwrap();
    }
}

#[test]
fn an_entry_leads_to_the_file_behind_all_links() {
    let disk = Disk::new();
    // `bin` of a system, and that of Doma's package, have only links. Each program is in a folder of its own.
    disk.write("store/brush-2.1/bin/brush", "");
    disk.link("store/system/bin/brush", "../../brush-2.1/bin/brush");
    disk.link("bin/brush", "../store/system/bin/brush");
    disk.write("store/doma-paint-0.2.5/bin/doma-paint", "");
    disk.link("bin/doma-paint", "../store/doma-paint-0.2.5/bin/doma-paint");
    disk.entry("system", "brush", "env A=b LANG=C \"brush\" --new %F");
    // One that opens in Terminal is like any other.
    disk.entry("system", "htop", "brush\nTerminal=true");
    disk.write("home/My tools/a=b/run", "");
    disk.entry("own", "mine", "\"{}/home/My tools/a=b/run\" %U");
    assert_eq!(disk.finds("brush"), Ok("store/brush-2.1/bin/brush".into()));
    assert_eq!(disk.finds("htop"), Ok("store/brush-2.1/bin/brush".into()));
    assert_eq!(disk.finds("mine"), Ok("home/My tools/a=b/run".into()));
    let paint = "store/doma-paint-0.2.5/bin/doma-paint";
    assert_eq!(disk.finds("paint"), Ok(paint.into()));
    let entry = disk.finder().look("brush", None).entry.unwrap();
    assert_eq!(
        (entry.about.as_str(), entry.came),
        ("Does things", Came::Usual)
    );
}

#[test]
fn an_entry_that_leads_nowhere_says_so() {
    let disk = Disk::new();
    disk.link("bin/around", "about");
    disk.link("bin/about", "around");
    disk.link("bin/gone", "../nothing");
    fs::create_dir_all(disk.at("bin/folder")).unwrap();
    for (id, exec, why) in [
        ("none", "", Unknown::NoCommand),
        ("quote", "\"brush", Unknown::NoCommand),
        ("env", "env -S \"a b\"", Unknown::NoCommand),
        ("circle", "around", Unknown::Missing),
        ("gone", "gone", Unknown::Missing),
        ("folder", "folder", Unknown::Missing),
        ("odd", "\u{202e}hsurb", Unknown::Missing),
        ("near", "./brush", Unknown::Missing),
        ("long", &"x".repeat(5000), Unknown::Missing),
        // Only Doma writes entries with such a name, and only in its own folders.
        ("download.brush.0123", "sh", Unknown::Missing),
        ("flathub.org.x.Y", "sh", Unknown::Missing),
    ] {
        disk.entry("own", id, exec);
        assert_eq!(disk.finds(id), Err(why), "{id}");
    }
    assert_eq!(disk.finds("nothing"), Err(Unknown::NoEntry));
    let catalog = disk.finder().places.read();
    assert!(!catalog.has_program("gone") && !catalog.has_program("paint"));
}

#[test]
fn an_app_from_flathub_has_its_program_in_its_own_files() {
    let disk = Disk::new();
    let all = "home/.local/share/doma/flathub";
    let version = format!("{all}/app/org.x.Y/x86_64/stable/0123");
    disk.link(&format!("{all}/app/org.x.Y/current"), "x86_64/stable");
    disk.link(&format!("{all}/app/org.x.Y/x86_64/stable/active"), "0123");
    disk.write(
        &format!("{version}/metadata"),
        "[Application]\nname=org.x.Y\nruntime=org.x.Platform/x86_64/1\ncommand=y\n[Context]\ncommand=other\n",
    );
    // As the app sees it, everything of its own is in `/app`.
    disk.write(&format!("{version}/files/lib/y/y-bin"), "");
    disk.link(&format!("{version}/files/bin/y"), "/app/lib/y/y-bin");
    disk.entry(
        "flathub",
        "flathub.org.x.Y",
        "{}/flatpak run --user org.x.Y %U",
    );
    let found = Ok(format!("{version}/files/lib/y/y-bin"));
    assert_eq!(disk.finds("flathub.org.x.Y"), found);

    // Some start a program of the runtime.
    let runtime = format!("{all}/runtime/org.x.Platform/x86_64/1");
    disk.link(&format!("{runtime}/active"), "4567");
    disk.write(&format!("{runtime}/4567/files/bin/gjs"), "");
    let exec = "{}/flatpak run --command=gjs org.x.Y";
    disk.entry("flathub", "flathub.org.x.Y", exec);
    let found = Ok(format!("{runtime}/4567/files/bin/gjs"));
    assert_eq!(disk.finds("flathub.org.x.Y"), found);

    let exec = "{}/flatpak run --command=../../../../secret org.x.Y";
    disk.entry("flathub", "flathub.org.x.Y", exec);
    assert_eq!(disk.finds("flathub.org.x.Y"), Err(Unknown::Missing));
    disk.entry("flathub", "flathub.org.x.Gone", "flatpak run org.x.Gone");
    assert_eq!(disk.finds("flathub.org.x.Gone"), Err(Unknown::Missing));
}

#[test]
fn a_download_has_its_program_where_it_was_unpacked() {
    let disk = Disk::new();
    let all = "home/.local/share/doma/downloads";
    let files = |id: &str, path: &str| format!("{all}/{id}/files/{path}");
    disk.write("linux/usr/bin/java", "");
    disk.link(&format!("{all}/.system"), "../../../../../linux");
    // A package lies there as if `files` were `/`.
    disk.write(&files("free.01", "opt/Free/free"), "");
    disk.link(&files("free.01", "usr/bin/free"), "/opt/Free/free");
    let exec = "doma-room open download.free.01 %U\nX-Doma-Exec=/usr/bin/env LD_LIBRARY_PATH=/usr/lib /usr/bin/free %U";
    disk.entry("downloads", "download.free.01", exec);
    let found = Ok(files("free.01", "opt/Free/free"));
    assert_eq!(disk.finds("download.free.01"), found);

    fs::create_dir_all(disk.at(&files("jar.02", "usr/share"))).unwrap();
    disk.entry("downloads", "download.jar.02", "java -jar /usr/share/a.jar");
    assert_eq!(
        disk.finds("download.jar.02"),
        Ok("linux/usr/bin/java".into())
    );

    // An AppImage starts where it is.
    disk.write(&files("image.03", "usr/bin/image"), "");
    disk.link(&files("image.03", "AppRun"), "usr/bin/image");
    let run = files("image.03", "AppRun");
    let exec = format!("/usr/bin/env APPDIR={{}} \"APPIMAGE={{}}/An app\" {{}}/{run}");
    disk.entry("downloads", "download.image.03", &exec);
    let found = Ok(files("image.03", "usr/bin/image"));
    assert_eq!(disk.finds("download.image.03"), found);

    // What a stranger's links lead to outside of its files isn't its program.
    disk.write("secret", "");
    let secret = disk.at("secret");
    disk.link(&files("bad.04", "a"), secret.to_str().unwrap());
    disk.link(&files("bad.04", "b"), "../../../../../../../../../secret");
    disk.link(&files("bad.04", "c"), "d/d/d");
    disk.link(&files("bad.04", "d"), "c");
    disk.link(&files("bad.04", "e"), "e/e");
    for name in ["a", "b", "c", "d", "e", "", "../a"] {
        disk.entry("downloads", "download.bad.04", &format!("/{name}"));
        assert_eq!(
            disk.finds("download.bad.04"),
            Err(Unknown::Missing),
            "{name}"
        );
    }
}

#[test]
fn a_window_has_the_program_of_its_process() {
    let disk = Disk::new();
    let brush = disk.write("bin/brush", "");
    let other = disk.write("home/other", "");
    disk.entry("system", "brush", "brush");
    let finder = disk.finder();
    let scope = |app: &str| format!("/user.slice/app.slice/app-doma-{app}-4711.scope/x");
    // The session manager has opened this one, whatever starts in it later.
    disk.process(1, &other, &scope("brush"));
    assert!(finder.is_surely("brush", 1));
    assert_eq!(finder.look("brush", Some(1)).path, Ok(brush.clone()));
    // The owner has started it in Terminal.
    disk.process(2, &brush, "/user.slice/app.slice/doma-tab-1.scope");
    assert!(!finder.is_surely("brush", 2));
    assert!(finder.look("brush", Some(2)).entry.is_some());
    // These only say that they are the same app.
    disk.process(3, &other, "/user.slice/app.slice/doma-tab-1.scope");
    disk.process(4, &other, &scope("else"));
    for liar in [3, 4] {
        let look = finder.look("brush", Some(liar));
        assert_eq!((look.path, look.entry), (Ok(other.clone()), None));
        assert_eq!(finder.look("", Some(liar)).path, Ok(other.clone()));
    }
    // All windows of X11 apps come from the same program, and its path would be wrong for every one.
    let satellite = disk.write("store/x/bin/xwayland-satellite", "");
    disk.process(5, &satellite, "/user.slice/session-2.scope");
    assert_eq!(finder.look("brush", Some(5)).path, Ok(brush));
    assert_eq!(finder.look("else", Some(5)).path, Err(Unknown::NoEntry));
}

#[test]
fn a_part_of_doma_is_known_by_its_program() {
    let disk = Disk::new();
    let own = disk.write("bin/doma-explorer", "");
    let false_one = disk.write("home/doma-explorer", "");
    let finder = disk.finder();
    disk.process(1, &own, "/");
    disk.process(2, &false_one, "/");
    // Another build of it, from before an update.
    let old = Path::new("/nix/store/0123-doma-explorer-0.1/bin/doma-explorer");
    disk.process(3, old, "/");
    assert!(finder.is_surely("explorer", 1) && finder.is_surely("explorer", 3));
    assert!(!finder.is_surely("explorer", 2) && !finder.is_surely("paint", 1));
    let look = finder.look("explorer", Some(2));
    assert_eq!((look.path, look.entry), (Ok(false_one), None));
}

/// With processes that really run.
#[test]
fn the_kernel_says_what_runs() {
    let proc = Path::new("/proc");
    let own = std::env::current_exe().unwrap().canonicalize().unwrap();
    assert_eq!(of_process(proc, std::process::id()), Ok(own));

    let disk = Disk::new();
    let sleep = Finder::new(Places::from_environment(|name| std::env::var_os(name)));
    let sleep = sleep.places.program("sleep").unwrap();
    // All small programs can be one file that goes by its name.
    let copy = disk.at("sleep");
    fs::copy(sleep, &copy).unwrap();
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Command::new(&copy).arg("60").spawn().unwrap();
    let found = of_process(proc, child.id());
    fs::remove_file(&copy).unwrap();
    let deleted = of_process(proc, child.id());
    // Another file in its place is another program.
    fs::write(&copy, "").unwrap();
    let replaced = of_process(proc, child.id());
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(found, Ok(copy));
    assert_eq!(deleted, Err(Unknown::Deleted));
    assert_eq!(replaced, Err(Unknown::Deleted));
    assert_eq!(of_process(proc, child.id()), Err(Unknown::Ended));
    assert_eq!(of_process(proc, u32::MAX), Err(Unknown::Ended));
    if !rustix::process::getuid().is_root() {
        assert_eq!(of_process(proc, 1), Err(Unknown::OfSomebodyElse));
    }
}
