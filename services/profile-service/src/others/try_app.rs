//! **Try** in Software (docs/DESIGN.md): an app runs in a temporary session. It can open the owner's files, and its own
//! settings are gone once it is closed.
//!
//! Apps keep their settings in hidden files of the home folder. So the app gets a home folder of its own, in which
//! everything visible is a link to the real one. What it writes into Documents is in Documents. What it writes into
//! `~/.config` or `~/.something` goes away with the folder. A new file that it saved right in the home folder is brought
//! over at the end, and never replaces one.

use super::calls::present;
use super::place::{Content, Home, Placed};
use super::{Here, nix};
use crate::jobs::{Handle, Order};
use crate::places::Places;
use crate::service::Service;
use crate::{Failure, Result};
use doma_activation_helper::flake::Machine;
use doma_profile::{Hardware, app_title};
use doma_snapshot::Snapshot;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};

/// Files that an app may read from the real home folder although they are hidden. They say where Documents is and which
/// fonts there are, and aren't settings of any app.
const SHARED: [&str; 2] = [".config/user-dirs.dirs", ".config/fontconfig"];

/// Runs an app once. Returns the ID of the job: `running` while it is downloaded, `waiting` while its window is open.
pub async fn start(service: &Arc<Service>, app: &str) -> Result<String> {
    // A name that can't be one doesn't become a job.
    let address = address(app)?;
    let title = app_title(app);
    let order = Order::new("try-app", format!("Getting {title}")).about(app);
    let service = Arc::clone(service);
    Ok(
        Arc::clone(&service.jobs).start(order, move |handle| async move {
            let program = fetch(&service, address, &handle).await?;
            run(&service, &title, program, &handle).await
        }),
    )
}

/// Where the flake of a computer has its packages.
const PACKAGES: &str = "nixosConfigurations.doma.pkgs.";

/// The address of a package that Nix is asked for. The name goes into it, so nothing else may be in there. Each address
/// is made once and kept, because Nix only takes those that live as long as this program.
fn address(app: &str) -> Result<&'static str> {
    static KNOWN: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let fine = |part: &str| {
        let mut letters = part.chars();
        letters
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && letters.all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
    };
    if app.len() > 200 || !app.split('.').all(fine) {
        return Err(Failure::refused(format!(
            "\"{}\" isn't the name of an app.",
            app.escape_debug()
        )));
    }
    let address = format!("{PACKAGES}{app}");
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(match known.get(address.as_str()) {
        Some(known) => known,
        None => {
            let address: &'static str = address.leak();
            known.insert(address);
            address
        }
    })
}

/// Downloads the app in the version that this computer would install.
async fn fetch(service: &Arc<Service>, address: &'static str, handle: &Handle) -> Result<Program> {
    let app = &address[PACKAGES.len()..];
    let nix = nix::nix(&service.places)?;
    let snapshot: Snapshot =
        super::calls::with_own(service, |service, here| present(service, here)).await?;
    // Only the platform matters for a single package.
    let machine = Machine {
        computer: "try".into(),
        hardware: Hardware {
            platform: format!("{}-linux", std::env::consts::ARCH),
            ..Hardware::default()
        },
    };
    let places = &service.places;
    let plan = nix::work_out(places, &nix, &snapshot, Some(&machine), address, handle).await;
    let plan =
        plan.map_err(
            |failure| match failure.text.contains("does not provide attribute") {
                true => Failure::not_found(format!("nixpkgs has no app named {app}.")),
                false => failure,
            },
        )?;
    let built = nix::build(&nix, &plan, None, handle).await?;
    service.apart(move |_| Program::of(&built, app)).await
}

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Program {
    path: PathBuf,
    arguments: Vec<String>,
}

impl Program {
    /// Finds the program of a package: the one that its desktop entry starts, or the only one there is.
    fn of(package: &Path, app: &str) -> Result<Program> {
        let programs = package.join("bin");
        let entries = package.join("share/applications");
        let mut found: Vec<PathBuf> = std::fs::read_dir(entries)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|end| end == "desktop"))
            .collect();
        found.sort();
        for entry in found {
            let text = std::fs::read_to_string(&entry).unwrap_or_default();
            if let Some(mut words) = exec(&text) {
                let program = programs.join(words.remove(0));
                if program.is_file() {
                    return Ok(Program {
                        path: program,
                        arguments: words,
                    });
                }
            }
        }
        let name = app.rsplit('.').next().unwrap_or(app);
        let mut all: Vec<PathBuf> = std::fs::read_dir(&programs)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                !path
                    .file_name()
                    .is_some_and(|name| name.as_encoded_bytes()[0] == b'.')
            })
            .collect();
        all.sort();
        let path = match all.iter().position(|path| path.ends_with(name)) {
            Some(at) => all.swap_remove(at),
            None if all.len() == 1 => all.remove(0),
            None => {
                return Err(Failure::refused(format!(
                    "{} has no window of its own to try. Install it to use it.",
                    app_title(app)
                )));
            }
        };
        Ok(Program {
            path,
            arguments: Vec::new(),
        })
    }
}

/// The words of `Exec=` in a desktop entry that is shown in menus, without the places for files.
fn exec(entry: &str) -> Option<Vec<String>> {
    let main = entry.split("\n[").next()?;
    let value = |key: &str| {
        let mut lines = main.lines();
        lines.find_map(|line| line.strip_prefix(key)?.trim_start().strip_prefix('='))
    };
    if value("NoDisplay").is_some_and(|value| value.trim() == "true") {
        return None;
    }
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut started) = (false, false);
    let mut letters = value("Exec")?.trim().chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => (quoted, started) = (!quoted, true),
            '\\' if quoted => word.extend(letters.next()),
            ' ' if !quoted => {
                if started || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                started = false;
            }
            letter => word.push(letter),
        }
    }
    if started || !word.is_empty() {
        words.push(word);
    }
    // `%U` stands for files to open, and there are none.
    words.retain(|word| !(word.len() == 2 && word.starts_with('%')));
    let words: Vec<String> = words.iter().map(|word| word.replace("%%", "%")).collect();
    (!words.is_empty()).then_some(words)
}

/// A home folder for one session, in which everything visible is the owner's own.
struct TemporaryHome {
    folder: tempfile::TempDir,
}

impl TemporaryHome {
    fn make(here: Here) -> Result<TemporaryHome> {
        let state = &here.places.state;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(state)
            .map_err(Failure::io(state))?;
        let folder = tempfile::Builder::new()
            .prefix(".try-")
            .tempdir_in(state)
            .map_err(Failure::io(state))?;
        let home = &here.places.home;
        for entry in std::fs::read_dir(home).map_err(Failure::io(home))? {
            let name = entry.map_err(Failure::io(home))?.file_name();
            if !name.as_encoded_bytes().starts_with(b".") {
                let link = folder.path().join(&name);
                symlink(home.join(&name), &link).map_err(Failure::io(&link))?;
            }
        }
        for shared in SHARED {
            let (from, to) = (home.join(shared), folder.path().join(shared));
            if let (true, Some(parent)) = (from.exists(), to.parent()) {
                std::fs::create_dir_all(parent).map_err(Failure::io(parent))?;
                symlink(&from, &to).map_err(Failure::io(&to))?;
            }
        }
        Ok(TemporaryHome { folder })
    }

    /// Brings over what the app saved right in the home folder. Returns the names of those files.
    fn bring_home(&self, places: &Places, title: &str) -> Result<Vec<String>> {
        let home = Home::open(&places.home)?;
        let mut new = Vec::new();
        for entry in walkdir::WalkDir::new(self.folder.path())
            .min_depth(1)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() != 1 || !entry.file_name().as_encoded_bytes().starts_with(b".")
            })
            .flatten()
        {
            let is_ours = entry.depth() == 1
                && std::fs::read_link(entry.path())
                    .is_ok_and(|target| target == places.home.join(entry.file_name()));
            let Ok(inside) = entry.path().strip_prefix(self.folder.path()) else {
                continue;
            };
            let Some(path) = inside.to_str().map(|path| format!("~/{path}")) else {
                continue;
            };
            let kind = entry.file_type();
            let target;
            let content = if kind.is_file() {
                Content::File(entry.path())
            } else if kind.is_symlink() && !is_ours {
                target = std::fs::read_link(entry.path()).map_err(Failure::io(entry.path()))?;
                Content::Link(&target)
            } else {
                continue;
            };
            match home.put(&path, content, &format!("from {title}"))? {
                Placed::There => new.push(path),
                Placed::Beside(path) => new.push(path),
                Placed::Same | Placed::InTheWay => {}
            }
        }
        Ok(new)
    }
}

/// Runs the app until its window is closed.
async fn run(
    service: &Arc<Service>,
    title: &str,
    program: Program,
    handle: &Handle,
) -> Result<Value> {
    handle.say(format!("Starting {title}"), None);
    let home = super::calls::with_own(service, |_, here| TemporaryHome::make(here)).await?;
    let environment = service
        .apart(|service| Ok(nix::session_environment(&service.places)))
        .await?;
    let mut command = nix::in_a_scope(&service.places, &program.path);
    command
        .args(&program.arguments)
        .envs(environment)
        .current_dir(home.folder.path())
        .env("HOME", home.folder.path())
        // They would lead back to the real settings.
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_STATE_HOME")
        .env_remove("XDG_CACHE_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // A group of its own, so that everything it starts ends with it.
    command.as_std_mut().process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| Failure::failed(format!("{title} can't be started: {error}")))?;
    let group = child
        .id()
        .and_then(|id| rustix::process::Pid::from_raw(id as i32));
    handle.wait(format!("Close {title} when you have seen enough"));
    let ended = tokio::select! {
        ended = child.wait() => Some(ended),
        () = handle.stop.set() => None,
    };
    if let Some(group) = group {
        // Nobody may be left. That is an error too, and a welcome one.
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::TERM);
    }
    let was_stopped = ended.is_none();
    let status = match ended {
        Some(ended) => ended,
        None => {
            let patience = std::time::Duration::from_secs(5);
            match tokio::time::timeout(patience, child.wait()).await {
                Ok(ended) => ended,
                Err(_) => {
                    if let Some(group) = group {
                        let kill = rustix::process::Signal::KILL;
                        let _ = rustix::process::kill_process_group(group, kill);
                    }
                    child.wait().await
                }
            }
        }
    };
    let title = title.to_owned();
    let name = title.clone();
    let files = service
        .apart(move |service| {
            let files = home.bring_home(&service.places, &name)?;
            let folder = home.folder.keep();
            nix::clear(&folder);
            Ok(files)
        })
        .await?;
    if was_stopped {
        return Err(Failure::cancelled());
    }
    let status = status.map_err(Failure::io(&program.path))?;
    if !status.success() && files.is_empty() {
        tracing::warn!("{title} ended with {status}");
    }
    Ok(json!({"new-files": files}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_names_of_packages_reach_nix() {
        for fine in ["blender", "kdePackages.kate", "_7zz", "gimp3-with-plugins"] {
            assert_eq!(address(fine).unwrap(), format!("{PACKAGES}{fine}"));
        }
        let first = address("blender").unwrap();
        assert!(
            std::ptr::eq(first, address("blender").unwrap()),
            "kept once"
        );
        for odd in [
            "", "a b", "a;b", "a..b", ".a", "a#b", "${x}", "../a", "a\"", "-x", "a.\n",
        ] {
            assert!(address(odd).is_err(), "{odd:?}");
        }
    }

    #[test]
    fn desktop_entries_say_what_to_start() {
        let words = |entry: &str| exec(entry).unwrap_or_default();
        assert_eq!(words("[Desktop Entry]\nExec=blender %f\n"), ["blender"]);
        assert_eq!(
            words(
                "[Desktop Entry]\nExec=gimp --name \"a \\\"b\\\" c\" 100%% %U\n\n[Desktop Action x]\nExec=no\n"
            ),
            ["gimp", "--name", "a \"b\" c", "100%"]
        );
        assert!(words("[Desktop Entry]\nNoDisplay=true\nExec=x\n").is_empty());
        assert!(words("[Desktop Action x]\n").is_empty());
    }

    #[test]
    fn a_package_has_one_program_to_try() {
        let package = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = package.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
        };
        let program = |app: &str| Program::of(package.path(), app).map(|program| program.path);
        assert_eq!(program("foot").unwrap_err().code, "refused");
        write("bin/.foot-wrapped", "");
        write("bin/footclient", "");
        assert!(
            program("foot").unwrap().ends_with("bin/footclient"),
            "the only one"
        );
        write("bin/foot", "");
        assert!(program("foot").unwrap().ends_with("bin/foot"));
        assert!(program("gui.foot").unwrap().ends_with("bin/foot"));
        write(
            "share/applications/client.desktop",
            "[Desktop Entry]\nExec=footclient --login\n",
        );
        let found = Program::of(package.path(), "foot").unwrap();
        assert!(found.path.ends_with("bin/footclient"));
        assert_eq!(found.arguments, ["--login"]);
    }
}
