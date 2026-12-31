//! The look for known holes: which packages in the owner's projects are on the public list. `crates/known-holes` compares them. Here
//! is what the daily look, `doma holes` and the window **Known holes** share, and what the buttons of the balloon do.

use crate::balloon::{Balloon, Button, clean};
use crate::memory::Memory;
use crate::{address, closed, due, escape, state_folder, unescape};
use doma_known_holes::list::{ADDRESS, Copy};
use doma_known_holes::{Hole, Item, Kind, List, Look, group, look, words};
use doma_packages::{Kind as LockKind, Limits, LockFile, Project, projects, projects_in};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The name of this look, for the program, its memory and its addresses.
pub const LOOK: &str = "holes";
/// The window that **Show** opens, `apps/known-holes`.
const WINDOW: &str = "doma:known-holes/";
/// The note with the projects of the last look.
const PROJECTS: &str = "projects";
/// Whoever shows balloons or knows the profile answers within this time.
const SOON: Duration = Duration::from_secs(20);

/// Where everything is.
#[derive(Debug, Clone)]
pub struct Places {
    pub home: PathBuf,
    /// `~/.local/state/doma`
    pub state: PathBuf,
    /// Where the public list is.
    pub list: String,
    /// Says where nobody looks, because the files in there are protected.
    pub closed: fn(&Path) -> Vec<PathBuf>,
}

impl Places {
    pub fn from_environment() -> Result<Places, String> {
        let state = state_folder(|name| std::env::var_os(name));
        Ok(Places {
            home: std::env::home_dir().ok_or("There is no home folder.")?,
            state: state.ok_or("There is no home folder.")?,
            // For tests, and for whoever has a copy of the list on a server of their own.
            list: std::env::var("DOMA_KNOWN_HOLES").unwrap_or_else(|_| ADDRESS.into()),
            closed,
        })
    }

    pub fn copy(&self) -> Copy {
        Copy::new(self.state.join("lookout"))
    }

    fn memory(&self) -> Result<Memory, String> {
        let memory = Memory::open(&self.state, LOOK);
        memory.map_err(|e| format!("what was said before can't be read: {e}"))
    }

    /// Where nothing can be kept, as in a sandbox, nothing is ignored.
    pub fn is_ignored(&self) -> impl Fn(&Hole) -> bool + use<> {
        let ignored = match self.memory() {
            Ok(memory) => memory.ignored().clone(),
            Err(why) => {
                tracing::debug!("{why}");
                Default::default()
            }
        };
        move |hole: &Hole| ignored.contains_key(&hole.id())
    }

    /// From now on, nobody hears about these any more, or does again.
    pub fn ignore(&self, ids: impl IntoIterator<Item = String>, on: bool) -> Result<(), String> {
        let mut memory = self.memory()?;
        for id in ids {
            match on {
                true => memory.ignore(id),
                false => memory.stop_ignoring(&id),
            }
        }
        memory
            .save()
            .map_err(|e| format!("this can't be kept: {e}"))
    }
}

/// What came out of comparing.
#[derive(Debug, Default)]
pub struct Found {
    pub look: Look,
    /// What nobody ignores, also what is only worth knowing.
    pub items: Vec<Item>,
    pub ignored: Vec<Item>,
    /// There may be more projects than Doma looked at.
    pub is_cut_off: bool,
}

impl Found {
    fn new(look: Look, is_ignored: impl Fn(&Hole) -> bool) -> Found {
        let (ignored, others): (Vec<Hole>, Vec<Hole>) = look
            .holes
            .iter()
            .cloned()
            .partition(|hole| is_ignored(hole));
        Found {
            items: group(&others),
            ignored: group(&ignored),
            look,
            is_cut_off: false,
        }
    }

    pub fn holes(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| item.kind() == Kind::Hole)
    }
}

/// Goes through all projects of the owner, which can take seconds.
pub fn everywhere(places: &Places, list: &List) -> Result<Found, String> {
    let limits = Limits {
        skip: (places.closed)(&places.home).into_iter().collect(),
        ..Limits::default()
    };
    let all = projects(&places.home, &limits);
    let mut found = Found::new(look(&all.projects, list), places.is_ignored());
    found.is_cut_off = all.is_cut_off;
    // For the window. It also knows then what an agent has repaired since.
    let mut memory = places.memory()?;
    memory.set_note(PROJECTS, Known::all(&all.projects));
    let saved = memory.save();
    saved.map_err(|e| format!("the projects can't be kept: {e}"))?;
    Ok(found)
}

/// Goes through this folder alone.
pub fn inside(places: &Places, folder: &Path, list: &List) -> Found {
    let all = projects_in(folder, &Limits::default());
    let mut found = Found::new(look(&all.projects, list), places.is_ignored());
    found.is_cut_off = all.is_cut_off;
    found
}

/// The same for the projects of the last look, which takes no time: only their lock files are read again.
pub fn again(places: &Places, list: &List) -> Result<Found, String> {
    let memory = places.memory()?;
    let known = memory.note(PROJECTS).cloned().unwrap_or_default();
    drop(memory);
    let known: Vec<Known> = serde_json::from_value(known).unwrap_or_default();
    let closed = (places.closed)(&places.home);
    let is_open = |known: &Known| !closed.iter().any(|place| known.folder.starts_with(place));
    let known = known.into_iter().filter(is_open);
    let projects: Vec<Project> = known.map(Known::project).collect();
    Ok(Found::new(look(&projects, list), places.is_ignored()))
}

/// A project in the notes.
#[derive(Debug, Serialize, Deserialize)]
struct Known {
    folder: PathBuf,
    locks: Vec<PathBuf>,
}

impl Known {
    fn all(projects: &[Project]) -> serde_json::Value {
        let folders: HashSet<_> = projects.iter().map(|project| &project.folder).collect();
        let is_known = |project: &&Project| {
            let main = project.worktree_of.as_ref();
            // JSON has no word for other names.
            let paths = project.locks.iter().map(|lock| &lock.path);
            let mut paths = paths.chain([&project.folder]);
            !project.locks.is_empty()
                && !main.is_some_and(|main| folders.contains(main))
                && paths.all(|path| path.to_str().is_some())
        };
        let known = |project: &Project| Known {
            folder: project.folder.clone(),
            locks: project.locks.iter().map(|lock| lock.path.clone()).collect(),
        };
        let known: Vec<_> = projects.iter().filter(is_known).map(known).collect();
        serde_json::to_value(known).unwrap_or_default()
    }

    fn project(self) -> Project {
        let lock = |path: PathBuf| {
            let kind = LockKind::of(path.file_name()?.to_str()?)?;
            // One that is gone holds nothing any more.
            path.exists().then_some(LockFile { path, kind })
        };
        Project {
            folder: self.folder,
            is_repository: false,
            worktree_of: None,
            locks: self.locks.into_iter().filter_map(lock).collect(),
        }
    }
}

/// The daily look.
pub fn run(now: bool) -> Result<(), String> {
    let places = Places::from_environment()?;
    if !now && !due::is_due(&places.memory()?) {
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let runtime = runtime.map_err(|e| e.to_string())?;
    let bus =
        soon(&runtime, zbus::Connection::session()).ok_or("the session bus doesn't answer")?;
    let bus = bus.map_err(|e| format!("the session bus can't be reached: {e}"))?;
    if !now && !runtime.block_on(is_on(&bus)) {
        return Ok(());
    }
    daily(&places, |balloon| {
        soon(&runtime, balloon.show(&bus)).unwrap_or_else(|| Err("nobody answers".into()))
    })
}

/// What comes out of it, unless it takes too long.
fn soon<T>(runtime: &tokio::runtime::Runtime, work: impl Future<Output = T>) -> Option<T> {
    // The clock of a runtime can only be asked from inside.
    runtime.block_on(async { tokio::time::timeout(SOON, work).await.ok() })
}

/// Whether the profile has it switched on. Nobody has switched it off if nobody can say.
async fn is_on(bus: &zbus::Connection) -> bool {
    let setup = async { doma_bus::ProfileProxy::new(bus).await?.setup().await };
    let Ok(Ok(setup)) = tokio::time::timeout(SOON, setup).await else {
        return true;
    };
    is_on_in(&setup)
}

fn is_on_in(setup: &str) -> bool {
    let setup: serde_json::Value = serde_json::from_str(setup).unwrap_or_default();
    // The profile leaves out what is as it comes.
    setup["security"]["known-holes"].as_bool().unwrap_or(true)
}

/// Gets the list, compares, and says what is new.
pub fn daily(
    places: &Places,
    show: impl FnOnce(&Balloon) -> Result<(), String>,
) -> Result<(), String> {
    let copy = places.copy();
    let updated = copy.update(&agent(), &places.list);
    if let Err(why) = &updated {
        tracing::info!("no newer list of holes: {why}");
    }
    let list = match copy.read() {
        Ok(list) => list,
        // The first look has to wait for a network.
        Err(_) if updated.is_err() => return Ok(()),
        Err(why) => return Err(why),
    };
    let found = everywhere(places, &list)?;
    for unread in &found.look.unread {
        let lock = clean(&unread.lock.to_string_lossy(), 200);
        tracing::info!("{lock} can't be read, because {}", clean(&unread.why, 200));
    }

    let mut memory = places.memory()?;
    // Somebody may have clicked meanwhile.
    let is_new = |item: &&Item| {
        item.ids()
            .any(|id| !memory.was_said(&id) && !memory.is_ignored(&id))
    };
    let new: Vec<Item> = found.holes().filter(is_new).cloned().collect();
    if !new.is_empty() {
        // What nobody has seen is said tomorrow.
        show(&balloon(&new)).map_err(|why| format!("nobody shows a balloon: {why}"))?;
        for id in new.iter().flat_map(Item::ids) {
            memory.say(id);
        }
    }
    if !found.is_cut_off {
        let there: HashSet<String> = found.holes().flat_map(Item::ids).collect();
        memory.forget_said_but(|id| there.contains(id));
    }
    // Without a network it is worth another try at the next chance.
    if updated.is_ok() {
        memory.looked();
    }
    memory
        .save()
        .map_err(|e| format!("what was said can't be kept: {e}"))
}

pub fn agent() -> ureq::Agent {
    doma_download::agent()
}

/// Several at once are one balloon.
pub fn balloon(items: &[Item]) -> Balloon {
    let (title, text) = words::balloon(items, clean);
    let button = |text: &str, address: String| Button {
        text: text.into(),
        address,
    };
    let to = |what: &str, ids: &str| format!("{}{what}/{ids}", address(LOOK));
    let show = match items {
        [item] => format!("{WINDOW}{}", escape(&item.ids().next().unwrap_or_default())),
        _ => WINDOW.to_owned(),
    };
    let ids: Vec<String> = items.iter().flat_map(Item::ids).collect();
    let mut ids = escape(&ids.join("\0"));
    // The kernel takes no longer word for a program that starts. The window can do it then.
    if ids.len() > 60_000 {
        ids.clear();
    }
    let mut buttons = vec![
        button("Show", show.clone()),
        button("Copy for the agent", to("copy", &ids)),
    ];
    if items.len() == 1 && !ids.is_empty() {
        buttons.push(button("Ignore this one", to("ignore", &ids)));
    }
    Balloon {
        picture: "shield-warning",
        title,
        text,
        address: show,
        buttons,
    }
}

/// What the buttons lead to: `copy/` and `ignore/`, each with the holes that the balloon was about. `copy/` alone is about all.
pub fn open(what: &str) -> Result<(), String> {
    let places = Places {
        // The look has left them out already. Whoever has clicked pastes in a moment, so nobody else is asked first.
        closed: |_| Vec::new(),
        ..Places::from_environment()?
    };
    match what.split_once('/') {
        Some(("copy", ids)) => {
            let list = places.copy().read()?;
            let found = again(&places, &list)?;
            let text = for_agent(&found, &read(ids));
            // Whoever clicks sees nothing happen either way, and finds out when they paste.
            crate::copy::copy(text)
        }
        Some(("ignore", ids)) => places.ignore(read(ids), true),
        _ => Err(format!("nothing is at {what}")),
    }
}

fn read(ids: &str) -> Vec<String> {
    let ids = unescape(ids);
    let ids = ids.split('\0').filter(|id| !id.is_empty());
    ids.map(str::to_owned).collect()
}

/// About these holes, as far as they are still there. Without any, about all that nobody ignores.
fn for_agent(found: &Found, ids: &[String]) -> String {
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let holes = found.look.holes.iter();
    let named = holes.filter(|hole| wanted.contains(&*hole.id()));
    let items = match ids {
        [] => found.holes().cloned().collect(),
        _ => group(&named.cloned().collect::<Vec<_>>()),
    };
    match items[..] {
        [] => "This hole isn't in my projects any more, so there is nothing to repair.\n".into(),
        _ => words::agent(&items, clean),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::fs;

    /// A list with an entry for each of these: number, package, title, the version that fixes it.
    fn list(entries: &[(u32, &str, &str, &str)]) -> Vec<u8> {
        use flate2::{Compression, write::GzEncoder};
        let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (number, package, title, fixed) in entries {
            let text = serde_json::json!({
                "id": format!("RUSTSEC-2026-{number:04}"),
                "published": format!("2026-12-{number:02}T12:00:00Z"),
                "summary": title,
                "affected": [{
                    "package": { "ecosystem": "crates.io", "name": package },
                    "database_specific": { "informational": if *fixed == "none" { Some("unmaintained") } else { None } },
                    "ranges": [{ "type": "SEMVER", "events": [{ "introduced": "0" }, { "fixed": fixed }] }]
                }],
            });
            let text = text
                .to_string()
                .replace("{\"fixed\":\"none\"}", "{\"other\":0}");
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            let name = format!("list/{number}.json");
            archive
                .append_data(&mut header, name, text.as_bytes())
                .unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap()
    }

    /// Answers every call with what is in `current`, or as if nobody was there.
    fn server(current: std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/list", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") && lines.read_line(&mut request).unwrap() > 0 {
                }
                if let Some(body) = &*current.lock().unwrap() {
                    let length = body.len();
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {length}\r\n\r\n"
                    );
                    let _ = stream
                        .write_all(head.as_bytes())
                        .and_then(|()| stream.write_all(body));
                }
            }
        });
        address
    }

    struct Room {
        _folder: tempfile::TempDir,
        places: Places,
        list: std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>,
        shown: RefCell<Vec<Balloon>>,
    }

    impl Room {
        fn new() -> Room {
            let folder = tempfile::tempdir().unwrap();
            let list = std::sync::Arc::default();
            let places = Places {
                home: folder.path().join("home"),
                state: folder.path().join("state"),
                list: server(std::sync::Arc::clone(&list)),
                closed: |home| vec![home.join("closed")],
            };
            fs::create_dir(&places.home).unwrap();
            Room {
                _folder: folder,
                places,
                list,
                shown: RefCell::default(),
            }
        }

        fn has(&self, project: &str, packages: &[(&str, &str)]) {
            let one = |(name, version): &(&str, &str)| {
                format!(
                    "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n\
                     source = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
                )
            };
            let folder = self.places.home.join(project);
            fs::create_dir_all(&folder).unwrap();
            let text: String = packages.iter().map(one).collect();
            fs::write(folder.join("Cargo.lock"), text).unwrap();
        }

        /// The balloon of a daily look, if there is one.
        fn look(&self) -> Option<Balloon> {
            daily(&self.places, |balloon| {
                self.shown.borrow_mut().push(balloon.clone());
                Ok(())
            })
            .unwrap();
            self.shown.borrow_mut().pop()
        }

        fn is_due(&self) -> bool {
            due::is_due(&self.places.memory().unwrap())
        }

        fn click(&self, balloon: &Balloon, button: &str) -> Vec<String> {
            let button = balloon.buttons.iter().find(|one| one.text == button);
            let start = address(LOOK);
            let what = button
                .unwrap()
                .address
                .strip_prefix(&start)
                .unwrap()
                .to_owned();
            read(what.split_once('/').unwrap().1)
        }
    }

    const ZBUS: (u32, &str, &str, &str) =
        (29, "zbus", "One message can cut a program off", "6.10.0");
    const TIME: (u32, &str, &str, &str) = (3, "time", "Dates are read past their end", "0.2.0");

    #[test]
    fn a_hole_is_said_once_and_no_network_is_no_error() {
        let room = Room::new();
        room.has("Projects/shop", &[("zbus", "6.8.0"), ("old", "1.0.0")]);
        // Protected files, and the daily look isn't on their list.
        room.has("closed/secret", &[("zbus", "6.8.0")]);
        // Nobody is there, and there has never been a list.
        assert_eq!(room.look(), None);
        assert!(room.is_due());
        *room.list.lock().unwrap() = Some(list(&[ZBUS, (1, "old", "old is unmaintained", "none")]));
        let balloon = room.look().unwrap();
        assert_eq!(balloon.title, "A package you use has a known hole");
        assert_eq!(
            balloon.text,
            "zbus 6.8.0 in shop: one message can cut a program off. Fixed in 6.10.0."
        );
        let buttons: Vec<_> = balloon.buttons.iter().map(|b| &*b.text).collect();
        assert_eq!(buttons, ["Show", "Copy for the agent", "Ignore this one"]);
        assert!(!room.is_due());
        assert_eq!(room.look(), None);

        // The next one, while there is no network: the list from before counts, and nothing is said twice.
        room.has("mail", &[("zbus", "6.8.0"), ("time", "0.1.0")]);
        *room.list.lock().unwrap() = None;
        let balloon = room.look().unwrap();
        assert!(
            balloon.text.starts_with("zbus 6.8.0 in shop and mail")
                || balloon.text.starts_with("zbus 6.8.0 in mail and shop"),
            "{balloon:?}"
        );
        assert_eq!(room.look(), None);

        // Repaired, and broken again.
        room.has("mail", &[]);
        room.has("Projects/shop", &[("zbus", "6.10.0")]);
        assert_eq!(room.look(), None);
        room.has("Projects/shop", &[("zbus", "6.8.0")]);
        assert!(room.look().is_some());
    }

    #[test]
    fn many_at_once_are_one_balloon_and_an_ignored_one_stays_quiet() {
        let room = Room::new();
        *room.list.lock().unwrap() = Some(list(&[ZBUS, TIME]));
        room.has("shop", &[("zbus", "6.8.0"), ("time", "0.1.0")]);
        let balloon = room.look().unwrap();
        assert_eq!(balloon.title, "2 packages you use have known holes");
        assert_eq!(balloon.text, "zbus 6.8.0 in shop and time 0.1.0 in shop.");
        // Which one would that be?
        assert_eq!(balloon.buttons.len(), 2);

        room.has("mail", &[("time", "0.1.0")]);
        let balloon = room.look().unwrap();
        let ids = room.click(&balloon, "Ignore this one");
        assert_eq!(ids.len(), 2, "{ids:?}");
        room.places.ignore(ids, true).unwrap();
        assert_eq!(room.look(), None);
        // For another project it is new.
        room.has("notes", &[("time", "0.1.0")]);
        let balloon = room.look().unwrap();
        assert_eq!(
            balloon.text,
            "time 0.1.0 in notes: dates are read past their end. Fixed in 0.2.0."
        );

        let found = again(&room.places, &room.places.copy().read().unwrap()).unwrap();
        assert_eq!((found.items.len(), found.ignored.len()), (2, 1));
        let text = for_agent(&found, &room.click(&balloon, "Copy for the agent"));
        assert!(
            text.contains("cargo update time@0.1.0 --precise 0.2.0"),
            "{text}"
        );
        assert!(
            text.contains("/notes\n") && !text.contains("/mail"),
            "{text}"
        );
        assert!(for_agent(&found, &[]).contains("zbus"));
        // An agent was faster.
        room.has("notes", &[]);
        let found = again(&room.places, &room.places.copy().read().unwrap()).unwrap();
        let text = for_agent(&found, &room.click(&balloon, "Copy for the agent"));
        assert!(text.contains("nothing to repair"), "{text}");
    }

    #[test]
    fn what_nobody_saw_is_said_again() {
        let room = Room::new();
        *room.list.lock().unwrap() = Some(list(&[ZBUS]));
        room.has("shop", &[("zbus", "6.8.0")]);
        assert!(daily(&room.places, |_| Err("nobody is there".into())).is_err());
        assert!(room.look().is_some());
    }

    #[test]
    fn names_of_folders_cant_do_anything_in_a_balloon() {
        let room = Room::new();
        *room.list.lock().unwrap() = Some(list(&[(
            5,
            "zbus",
            "Click <a href='x'>here</a>\u{202e}",
            "7.0.0",
        )]));
        room.has("a\u{202e}b\n<b>c", &[("zbus", "6.8.0")]);
        let balloon = room.look().unwrap();
        assert_eq!(
            balloon.text,
            "zbus 6.8.0 in a?b <b>c: click <a href='x'>here</a>?. Fixed in 7.0.0."
        );
        // The whole name comes back with a click.
        assert!(room.click(&balloon, "Ignore this one")[0].ends_with("a\u{202e}b\n<b>c"));
        for button in &balloon.buttons {
            assert!(
                button.address.is_ascii() && !button.address.contains([' ', '<', '\n']),
                "{button:?}"
            );
        }
    }

    #[test]
    fn whoever_answers_soon_is_heard() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        assert_eq!(soon(&runtime.unwrap(), async { 7 }), Some(7));
    }

    #[test]
    fn the_profile_turns_it_off() {
        assert!(is_on_in("{}") && is_on_in("nonsense"));
        assert!(is_on_in(r#"{"security": {"known-holes": true}}"#));
        assert!(!is_on_in(r#"{"security": {"known-holes": false}}"#));
    }
}
