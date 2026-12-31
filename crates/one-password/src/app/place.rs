//! Where the app of 1Password is, for `doma-keys-link`: whether it is there, whether it is open, and the connection to it.

use doma_guard::Who;
use doma_keys::link::Found;
use std::fs;
use std::io::ErrorKind;
use std::os::fd::OwnedFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::{Path, PathBuf};

/// Where the app listens for programs. It is no file, and the spelling is theirs. It is there once the switch in its settings is on, also while
/// the app is locked.
pub const SOCKET: &str = "1PASSWORD_SDK_INTERGATIONS";
/// Its program, and what its process is called.
const PROGRAM: &str = "1password";
/// The file that runs, in its package. In front of it is a starter with the same name.
const FILE: &str = "share/1password/1password";
const FLATHUB: &str = "com.onepassword.OnePassword";

/// Tests have others. **None of them may ever look at the real app,** because it would ask the owner.
#[derive(Debug, Clone)]
pub struct Places {
    pub socket: String,
    /// The folders with the programs of apps.
    pub programs: Vec<PathBuf>,
    /// The folders of an app from Flathub.
    pub flathub: Vec<PathBuf>,
    pub proc: PathBuf,
}

impl Places {
    /// **On a virtual screen, it never finds the real one,** but only a made-up one that `DOMA_1PASSWORD` names.
    pub fn of_this_computer() -> Places {
        let named = |name| std::env::var_os(name).map(PathBuf::from);
        if named("DOMA_SCREEN").or(named("DOMA_KEYS")).is_some() {
            let socket = std::env::var("DOMA_1PASSWORD").ok();
            return Places {
                socket: socket.unwrap_or_else(|| "doma-screen-without-1password".into()),
                programs: Vec::new(),
                flathub: Vec::new(),
                proc: "/nowhere".into(),
            };
        }
        let user = named("USER").unwrap_or_default();
        let home = named("HOME").unwrap_or_default();
        Places {
            socket: SOCKET.into(),
            programs: vec![
                "/run/current-system/sw/bin".into(),
                Path::new("/etc/profiles/per-user").join(user).join("bin"),
            ],
            flathub: vec![
                home.join(".local/share/doma/flathub/app").join(FLATHUB),
                home.join(".local/share/flatpak/app").join(FLATHUB),
                Path::new("/var/lib/flatpak/app").join(FLATHUB),
            ],
            proc: "/proc".into(),
        }
    }

    /// A new connection, or why there is none.
    pub fn find(&self) -> (Found, Option<OwnedFd>) {
        let address = SocketAddr::from_abstract_name(&self.socket);
        match address.and_then(|address| UnixStream::connect_addr(&address)) {
            Ok(stream) => (Found::Connection, Some(stream.into())),
            Err(why) if why.kind() == ErrorKind::ConnectionRefused => (self.why_not(), None),
            Err(why) => {
                tracing::warn!("1Password can't be reached: {why}");
                (Found::Other, None)
            }
        }
    }

    fn why_not(&self) -> Found {
        let is_installed = self.programs.iter().any(|at| at.join(PROGRAM).exists());
        let from_flathub = self.flathub.iter().any(|at| at.exists());
        match self.is_open() {
            Open::Here => Found::SwitchedOff,
            Open::InARoom => Found::InARoom,
            Open::No if is_installed => Found::NotOpen,
            Open::No if from_flathub => Found::InARoom,
            Open::No => Found::NotInstalled,
        }
    }

    /// Whether this user has it open. A process can call itself what it likes, but that only changes a sentence.
    fn is_open(&self) -> Open {
        let network = |process: &Path| fs::read_link(process.join("ns/net")).ok();
        let own = self.proc.join("self");
        let user = fs::metadata(&own).map(|own| own.uid()).ok();
        let all = fs::read_dir(&self.proc).into_iter().flatten().flatten();
        let mut open = Open::No;
        for process in all.map(|entry| entry.path()) {
            let is_it = fs::read(process.join("comm"))
                .is_ok_and(|name| name.trim_ascii() == PROGRAM.as_bytes());
            // One that nobody may look at belongs to root by its files.
            if !is_it
                || fs::metadata(&process).is_ok_and(|it| it.uid() != 0 && Some(it.uid()) != user)
            {
                continue;
            }
            // Its place to listen counts only in its own network, and an isolated app has another one.
            match (network(&process), network(&own)) {
                (Some(theirs), Some(own)) if theirs != own => open = Open::InARoom,
                _ => return Open::Here,
            }
        }
        open
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Here,
    InARoom,
    No,
}

/// Whether the process that listens is the app of 1Password that root has installed, or otherwise what it is called. For
/// [`doma_keys::link::Link::connect`], with what the guard says about it.
///
/// An app that is open during an update goes on with the version before, so each system of this computer counts. **Not every file in the Nix store
/// does,** because everybody can put one there.
///
/// It can't say what somebody has loaded into the real app. Whoever starts it like that has what it has, and gets nothing more from Doma.
pub fn is_1password(who: &Who) -> Result<(), String> {
    let own = doma_who::of_systems();
    let users = fs::read_dir("/etc/profiles/per-user").into_iter().flatten();
    let users = users.flatten().map(|user| user.path().join("bin"));
    is_one_of(who, own.into_iter().chain(users))
}

fn is_one_of(who: &Who, mut programs: impl Iterator<Item = PathBuf>) -> Result<(), String> {
    let Some(first) = who.programs.first() else {
        return Err("Another program".into());
    };
    let file = Path::new(&first.file);
    let is_in_it = |programs: PathBuf| {
        let starter = programs.join(PROGRAM).canonicalize().ok()?;
        let package = starter.parent()?.parent()?;
        Some(file == package.join(FILE))
    };
    if file.is_absolute() && programs.any(|programs| is_in_it(programs) == Some(true)) {
        return Ok(());
    }
    let name = file.file_name().unwrap_or(first.name.as_ref());
    let name = doma_guard::clean(&name.to_string_lossy(), 60);
    Err(match name.is_empty() {
        true => "Another program".into(),
        // It calls itself like the real one.
        false if name.eq_ignore_ascii_case(PROGRAM) => "Another program with this name".into(),
        false => name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    struct Computer {
        folder: tempfile::TempDir,
        places: Places,
    }

    fn computer(name: &str) -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        fs::create_dir_all(at("proc/self/ns")).unwrap();
        symlink("net:[1]", at("proc/self/ns/net")).unwrap();
        let places = Places {
            socket: format!("doma-test-{name}-{}", std::process::id()),
            programs: vec![at("bin")],
            flathub: vec![at("flathub")],
            proc: at("proc"),
        };
        Computer { folder, places }
    }

    impl Computer {
        fn runs(&self, pid: u32, name: &str, network: &str) {
            let process = self.folder.path().join(format!("proc/{pid}"));
            fs::create_dir_all(process.join("ns")).unwrap();
            fs::write(process.join("comm"), format!("{name}\n")).unwrap();
            symlink(network, process.join("ns/net")).unwrap();
        }
    }

    #[test]
    fn it_says_why_there_is_no_connection() {
        let it = computer("why");
        let found = || it.places.find().0;
        assert_eq!(found(), Found::NotInstalled);
        it.runs(7, "firefox", "net:[1]");
        assert_eq!(found(), Found::NotInstalled);
        fs::create_dir(it.folder.path().join("flathub")).unwrap();
        assert_eq!(found(), Found::InARoom);
        fs::create_dir(it.folder.path().join("bin")).unwrap();
        fs::write(it.folder.path().join("bin/1password"), "").unwrap();
        assert_eq!(found(), Found::NotOpen);
        it.runs(8, "1password", "net:[2]");
        assert_eq!(found(), Found::InARoom);
        it.runs(9, "1password", "net:[1]");
        assert_eq!(found(), Found::SwitchedOff);
        // Once it listens, nothing else counts.
        let address = SocketAddr::from_abstract_name(&it.places.socket).unwrap();
        let _app = UnixListener::bind_addr(&address).unwrap();
        let (found, file) = it.places.find();
        assert_eq!((found, file.is_some()), (Found::Connection, true));
    }

    #[test]
    fn only_the_file_that_root_has_installed_is_the_app() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for package in ["store/a-1password", "store/b-1password", "store/evil"] {
            fs::create_dir_all(root.join(package).join("bin")).unwrap();
            fs::create_dir_all(root.join(package).join("share/1password")).unwrap();
            fs::write(root.join(package).join("bin/1password"), "").unwrap();
            fs::write(root.join(package).join(FILE), "").unwrap();
        }
        for (system, package) in [("now", "a-1password"), ("before", "b-1password")] {
            fs::create_dir(root.join(system)).unwrap();
            let starter = root.join("store").join(package).join("bin/1password");
            symlink(starter, root.join(system).join("1password")).unwrap();
        }
        let is_it = |file: &str| {
            let program = doma_guard::Program {
                name: "1password".into(),
                file: match file {
                    "" => String::new(),
                    file => root.join(file).to_string_lossy().into_owned(),
                },
                ..doma_guard::Program::default()
            };
            let who = Who {
                programs: vec![program],
                ..Who::default()
            };
            let systems = ["now", "before", "gone"].map(|system| root.join(system));
            is_one_of(&who, systems.into_iter())
        };
        assert_eq!(is_it("store/a-1password/share/1password/1password"), Ok(()));
        assert_eq!(is_it("store/b-1password/share/1password/1password"), Ok(()));
        let same_name = Err("Another program with this name".to_owned());
        assert_eq!(is_it("store/evil/share/1password/1password"), same_name);
        assert_eq!(
            is_it("store/a-1password/share/1password/../../evil"),
            Err("evil".into())
        );
        assert_eq!(is_it("home/ev\u{202e}il\n"), Err("ev?il ".trim().into()));
        assert_eq!(is_it(""), same_name);
        assert_eq!(
            is_one_of(&Who::default(), std::iter::empty()),
            Err("Another program".into())
        );
    }
}
