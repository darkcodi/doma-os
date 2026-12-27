//! The Nix store of a virtual screen, `store` beside its home folder: its systems, the sets of apps, and the apps in those.
//!
//! What is in there looks as on a real computer (docs/ARCHITECTURE.md), and its names have the same form. But nothing in it was
//! downloaded or built. An app is a desktop file and a program, and both open a window that stands in for it (see
//! [`crate::app`]).

use crate::app;
use crate::screen::Screen;
use doma_profile::NeedsSystem;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

/// How the list of apps that need the system begins on a screen, for whoever opens it.
const ABOUT_NEEDS: &str =
    "# Apps that are a part of the system. The same as in this build of Doma.\n";

#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
    screen: Screen,
}

/// What Nix would write into the plan for a set, `<store>/<hash>-doma-apps.drv`: everything that says what comes out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Plan {
    /// The name of the file that made it. The rest of its path is another one on every screen.
    maker: String,
    /// The apps in the set.
    pub apps: BTreeSet<String>,
    /// Those that the system has.
    pub in_system: BTreeSet<String>,
}

impl Store {
    pub fn of(screen: &Screen) -> io::Result<Store> {
        fs::create_dir_all(&screen.store)?;
        Ok(Store {
            folder: screen.store.clone(),
            screen: screen.clone(),
        })
    }

    /// Where something with this name is that was made from `from`: the same place every time.
    pub fn place(&self, from: &str, name: &str) -> PathBuf {
        // Nix's own alphabet. Whoever checks a path in the store takes no other letters.
        const LETTERS: &[u8; 32] = b"0123456789abcdfghijklmnpqrsvwxyz";
        let digest = Sha256::digest(format!("{from}\n{name}"));
        let hash = digest.iter().map(|byte| LETTERS[usize::from(byte % 32)]);
        let hash: String = hash.map(char::from).collect();
        self.folder.join(format!("{hash}-{name}"))
    }

    /// Puts a file into the store.
    fn file(&self, name: &str, text: &str) -> io::Result<PathBuf> {
        let path = self.place(text, name);
        if !path.exists() {
            write(&path, text, 0o444)?;
        }
        Ok(path)
    }

    /// The file that makes sets for every system with this `flake.lock`. As with a real one, only the version of nixpkgs in it
    /// matters.
    fn maker(&self, lock: Option<&str>) -> io::Result<PathBuf> {
        let nixpkgs = lock.map(|lock| {
            let parsed: Value = serde_json::from_str(lock).unwrap_or_default();
            match &parsed["nodes"]["nixpkgs"]["locked"] {
                Value::Null => lock.trim().to_owned(),
                locked => locked.to_string(),
            }
        });
        let nixpkgs = nixpkgs.unwrap_or_else(|| "that of the Doma build".into());
        let text = format!("# doma-fake nix makes the sets of apps. nixpkgs: {nixpkgs}\n");
        self.file("make-apps.nix", &text)
    }

    /// Gives a system everything that a real one has for its apps: Nix, the maker of its sets, and those apps that are a part
    /// of it.
    pub fn furnish(&self, system: &Path, lock: Option<&str>, apps: &[String]) -> io::Result<()> {
        let needs = NeedsSystem::own();
        let own = apps.iter().filter(|app| needs.has(app));
        for app in own {
            app::install(&system.join("sw"), app)?;
        }
        let nix = system.join("sw/bin/nix");
        write(&nix, &self.nix()?, 0o755)?;
        let doma = system.join("doma");
        fs::create_dir_all(&doma)?;
        put_link(&self.maker(lock)?, &doma.join("make-apps.nix"))?;
        let list = include_str!("../../profile/src/needs-system.txt");
        let list = self.file("needs-system.txt", &format!("{ABOUT_NEEDS}{list}"))?;
        put_link(&list, &doma.join("needs-system.txt"))
    }

    /// The file that a screen has for the program `nix`. Doma starts Nix with nearly nothing in its environment, so this brings
    /// what a stand-in needs to know where it is.
    fn nix(&self) -> io::Result<String> {
        let quoted =
            |path: &Path| format!("'{}'", path.display().to_string().replace('\'', r"'\''"));
        let screen = &self.screen;
        let program = std::env::current_exe()?;
        Ok(format!(
            "#!/bin/sh\nexport DOMA_SCREEN={} HOME={} DOMA_STATE={} DOMA_STORE={} DOMA_APPS={}\nexec {} nix \"$@\"\n",
            quoted(Path::new(&screen.name)),
            quoted(&screen.home),
            quoted(&screen.state),
            quoted(&screen.store),
            quoted(&screen.apps),
            quoted(&program),
        ))
    }

    /// Works out what a maker makes of all apps of a profile, and writes that down. Returns where.
    pub fn plan(&self, maker: &Path, apps: &[String]) -> io::Result<PathBuf> {
        let needs = NeedsSystem::own();
        let apps = apps.iter().cloned();
        let (in_system, apps) = apps.partition(|app| needs.has(app));
        let maker = maker.file_name().unwrap_or_default();
        let plan = Plan {
            maker: maker.to_string_lossy().into_owned(),
            apps,
            in_system,
        };
        self.file("doma-apps.drv", &serde_json::to_string(&plan)?)
    }

    pub fn read(&self, plan: &Path) -> io::Result<Plan> {
        Ok(serde_json::from_slice(&fs::read(plan)?)?)
    }

    /// Where an app is that belongs to the nixpkgs of a plan. It is on the disk if there is something.
    pub fn app(&self, plan: &Plan, app: &str) -> PathBuf {
        let last = app.rsplit('.').next().filter(|last| app::is_plain(last));
        let last = last.unwrap_or("app");
        self.place(&format!("{}\n{app}", plan.maker), &format!("{last}-1.0"))
    }

    /// Puts an app of a plan on the disk.
    pub fn get(&self, plan: &Plan, app: &str) -> io::Result<PathBuf> {
        self.whole(self.app(plan, app), |folder| app::install(folder, app))
    }

    /// Puts a set together. Its apps come along if they aren't there.
    pub fn build(&self, plan: &Plan) -> io::Result<PathBuf> {
        let mut parts = String::new();
        let mut packages = Vec::new();
        for app in &plan.apps {
            let package = self.get(plan, app)?;
            parts.push_str(&format!("{}\n", package.display()));
            packages.push(package);
        }
        let named = json!({"apps": plan.apps, "in-system": plan.in_system}).to_string();
        let from = format!("{}\n{named}", plan.maker);
        self.whole(self.place(&from, "doma-apps"), |set| {
            let doma = set.join("doma");
            fs::create_dir_all(&doma)?;
            fs::write(doma.join("apps.json"), &named)?;
            fs::write(doma.join("parts"), &parts)?;
            for package in &packages {
                for folder in [app::PROGRAMS, app::DESKTOP_FILES] {
                    fs::create_dir_all(set.join(folder))?;
                    for file in fs::read_dir(package.join(folder))?.flatten() {
                        put_link(&file.path(), &set.join(folder).join(file.file_name()))?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Fills a folder of the store, unless somebody else has. Nobody ever sees half of it.
    fn whole(
        &self,
        path: PathBuf,
        fill: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<PathBuf> {
        if path.exists() {
            return Ok(path);
        }
        let draft = tempfile::Builder::new()
            .prefix(".draft-")
            .tempdir_in(&self.folder)?;
        fill(draft.path())?;
        fs::set_permissions(draft.path(), PermissionsExt::from_mode(0o755))?;
        match fs::rename(draft.path(), &path) {
            // Another one was faster, with the same.
            Err(_) if path.exists() => Ok(path),
            Err(error) => Err(error),
            Ok(()) => {
                // It isn't there any more.
                let _ = draft.keep();
                Ok(path)
            }
        }
    }

    /// Makes what the installer leaves on a computer, unless there is a system already: one with the apps of the profile, and
    /// the set of the others inside of it. Returns the system.
    ///
    /// This has to be there before the profile service looks for the first time. Otherwise it would get all apps anew.
    pub fn installed(&self) -> io::Result<PathBuf> {
        let link = self.screen.beside("system");
        if let Ok(system) = fs::read_link(&link) {
            return Ok(system);
        }
        let system = self
            .folder
            .join(format!("{}-nixos-system-installed", "0".repeat(32)));
        let apps = app::of_profile(&self.screen);
        let lock = fs::read_to_string(app::profile(&self.screen).join("flake.lock")).ok();
        self.furnish(&system, lock.as_deref(), &apps)?;
        let maker = fs::canonicalize(system.join("doma/make-apps.nix"))?;
        let set = self.build(&self.read(&self.plan(&maker, &apps)?)?)?;
        put_link(&set, &system.join("doma/apps"))?;
        fs::create_dir_all(&self.screen.apps)?;
        put_link(&set, &self.screen.apps.join("profile"))?;
        put_link(&system, &link)?;
        Ok(system)
    }
}

/// Makes a link in one step, also if there is another one.
pub fn put_link(to: &Path, link: &Path) -> io::Result<()> {
    let mut new = link.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    let _ = fs::remove_file(&new);
    symlink(to, &new)?;
    fs::rename(&new, link)
}

/// Writes a file in one step, with its rights. Its folder is made if it isn't there.
pub fn write(path: &Path, text: &str, mode: u32) -> io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(folder)?;
    let draft = tempfile::NamedTempFile::new_in(folder)?;
    fs::write(draft.path(), text)?;
    fs::set_permissions(draft.path(), PermissionsExt::from_mode(mode))?;
    // An open file couldn't be run.
    draft.into_temp_path().persist(path)?;
    Ok(())
}
