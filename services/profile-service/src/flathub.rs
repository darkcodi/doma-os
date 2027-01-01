//! The apps from Flathub: getting those that the profile names, and taking the others out. [`doma_updates::flathub`] does the work
//! with the program `flatpak`.
//!
//! As in [`crate::apps`], whoever changes the profile only changes what is *wanted*, and [`settle`] does the rest. It is simpler
//! here, because these apps don't depend on the system or on each other.

use crate::builds;
use crate::caller::Caller;
use crate::downloads::{Part, get_part};
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::service::{Loaded, News, Now, Service};
use doma_bus::types::{Pending, PendingState};
use doma_profile::{Change, Computers, Difference, app_title, differences};
use doma_updates::flathub::{Error, Flathub, Newer, Newest, is_id, why};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const FLATPAK: Part = Part {
    text: "Getting the program for apps from Flathub. This happens only once",
};

type Versions = BTreeMap<String, String>;

/// What is going on with these apps.
#[derive(Default)]
pub struct State {
    now: Mutex<Inside>,
    /// `flatpak` changes one thing at a time.
    turn: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Inside {
    /// The first look has been. Before it, nobody has clicked for anything.
    has_begun: bool,
    going: BTreeMap<String, Going>,
    stuck: BTreeMap<String, Stuck>,
}

struct Going {
    job: String,
    /// The version that it gets. `None` takes the app out.
    to: Option<String>,
}

/// Why nobody works on an app.
#[derive(Debug, Clone, PartialEq)]
enum Stuck {
    Stopped,
    ForNetwork,
    Failed(String),
}

impl State {
    fn now(&self) -> MutexGuard<'_, Inside> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The owner has changed something about these settings. What went wrong before says nothing about the new wish.
    pub(crate) fn wish_changed(&self, keys: &[String]) {
        let mut now = self.now();
        for key in keys {
            if let Some(id) = key.strip_prefix("software.flathub.") {
                now.stuck.remove(id);
            }
        }
    }
}

fn flathub(service: &Service) -> Flathub {
    Flathub::new(&service.places.home)
}

/// Those that are wanted and those that are there. `None` while nobody can read the profile. Then everything stays.
fn look(service: &Service) -> Option<(Versions, Versions)> {
    let Now::Good(loaded) = service.now() else {
        return None;
    };
    Some((
        loaded.setup.software.flathub.clone(),
        flathub(service).there(),
    ))
}

/// The apps in which these differ.
fn open(wanted: &Versions, there: &Versions) -> BTreeSet<String> {
    let all = wanted.keys().chain(there.keys());
    all.filter(|id| wanted.get(*id) != there.get(*id))
        .cloned()
        .collect()
}

/// What is wanted and isn't there, or the other way around, in plain words.
pub fn not_active(service: &Service, loaded: &Loaded) -> Vec<Difference> {
    let there = flathub(service).there();
    if there == loaded.setup.software.flathub {
        return Vec::new();
    }
    let mut setup = loaded.setup.clone();
    setup.software.flathub = there;
    differences(&setup, &loaded.setup)
}

/// The same, and how far each of them is.
pub fn pending(service: &Service, loaded: &Loaded) -> Vec<Pending> {
    let now = service.flathub.now();
    let found = not_active(service, loaded).into_iter();
    found
        .map(|difference| {
            let id = difference.key.trim_start_matches("software.flathub.");
            let (state, text) = match now.stuck.get(id) {
                Some(Stuck::Failed(text)) => (PendingState::Failed, Some(builds::split(text))),
                Some(Stuck::Stopped | Stuck::ForNetwork) => (PendingState::Waiting, None),
                None => (PendingState::Building, None),
            };
            let (error, log) = text.unzip();
            Pending {
                difference,
                state,
                snapshot: None,
                error,
                log: log.flatten(),
            }
        })
        .collect()
}

/// Undoes such a change: back to the version that is there, or to none.
pub fn back(service: &Service, id: &str) -> Change {
    let key = format!("software.flathub.{id}");
    let computers = Computers::All;
    match flathub(service).there().remove(id) {
        Some(commit) => Change::Set {
            key,
            value: commit.into(),
            computers,
        },
        None => Change::Unset { key, computers },
    }
}

/// Compares what is wanted with what is there, and begins what is missing. Doesn't wait for that. [`crate::apps::follow`] calls it.
pub async fn settle(service: &Arc<Service>) -> Result<()> {
    let found = service.apart(|service| Ok(look(service))).await?;
    let without_a_click = !std::mem::replace(&mut service.flathub.now().has_begun, true);
    let Some((wanted, there)) = found else {
        return Ok(());
    };
    let open = open(&wanted, &there);
    let metered = !open.is_empty() && without_a_click && service.is_metered().await;
    let mut begin = Vec::new();
    {
        let mut now = service.flathub.now();
        now.stuck.retain(|id, _| open.contains(id));
        now.going.retain(|id, going| {
            let is_needed = going.to.as_ref() == wanted.get(id);
            if !is_needed {
                let _ = service.jobs.cancel(&going.job);
            }
            is_needed && service.jobs.goes_on(&going.job)
        });
        for id in open {
            if now.stuck.contains_key(&id) || now.going.contains_key(&id) {
                continue;
            }
            let to = wanted.get(&id).cloned();
            match metered && to.is_some() {
                true => drop(now.stuck.insert(id, Stuck::ForNetwork)),
                false => begin.push((id, to)),
            }
        }
    }
    for (id, to) in begin {
        start(service, id, to);
    }
    if metered {
        service.tell(News::Status);
    }
    Ok(())
}

fn start(service: &Arc<Service>, id: String, to: Option<String>) {
    let title = app_title(&id);
    let text = match to {
        Some(_) => format!("Getting {title} ready"),
        None => format!("Taking {title} out"),
    };
    let order = Order::new("apps", &*text).app(Some(id.clone()));
    let (worker, its_id, its_to) = (Arc::clone(service), id.clone(), to.clone());
    let mut now = service.flathub.now();
    // Somebody else can have looked at the same moment.
    let is_going = |going: &Going| going.to == to && service.jobs.goes_on(&going.job);
    if now.going.get(&id).is_some_and(is_going) {
        return;
    }
    let job = service.jobs.start(order, |job| async move {
        let (service, id, to) = (worker, its_id, its_to);
        let done = work(&service, &job, &id, to.as_deref(), &text).await;
        let mut now = service.flathub.now();
        // Another one can have taken over, if the owner has changed the wish.
        if now.going.get(&id).is_some_and(|going| going.job == job.id) {
            now.going.remove(&id);
            if let Err(failure) = &done {
                let stuck = match failure.is_cancelled() {
                    true => Stuck::Stopped,
                    false => Stuck::Failed(failure.text.clone()),
                };
                now.stuck.insert(id, stuck);
            }
        }
        drop(now);
        service.tell(News::Status);
        service.apps.settle_again();
        done.map(|()| Value::Null).map_err(|failure| Failure {
            text: builds::split(&failure.text).0,
            ..failure
        })
    });
    now.going.insert(id, Going { job, to });
}

async fn work(
    service: &Arc<Service>,
    job: &Handle,
    id: &str,
    to: Option<&str>,
    text: &str,
) -> Result<()> {
    let flathub = flathub(service);
    let next = async { Ok(service.flathub.turn.lock().await) };
    let _turn = job.unless_cancelled(next).await?;
    get_part(service, job, "flatpak", &flathub.tool(), &FLATPAK).await?;
    let Some(commit) = to else {
        // First, so that nobody opens it meanwhile.
        let entry = entry_folder(&flathub).join(format!("flathub.{id}.desktop"));
        let _ = std::fs::remove_file(entry);
        let gone = async { flathub.remove(id).await.map_err(in_words) };
        return job.unless_cancelled(gone).await;
    };
    job.say(text, None);
    let got = async {
        let got = flathub.get(id, commit, |percent| job.say(text, Some(percent)));
        got.await.map_err(in_words)
    };
    job.unless_cancelled(got).await?;
    let id = id.to_owned();
    service.apart(move |_| write_entry(&flathub, &id)).await
}

fn in_words(error: Error) -> Failure {
    let code = match error {
        Error::Offline(_) => "not-reachable",
        Error::Full(_) => "disk-full",
        Error::Missing(_) => "not-found",
        Error::Other(_) => "build-failed",
    };
    Failure::new(code, error.to_string())
}

fn entry_folder(flathub: &Flathub) -> PathBuf {
    flathub.folder().join("applications")
}

/// What the app's own entry says. Others that it brings along count for nothing.
fn shown(flathub: &Flathub, id: &str) -> doma_downloads::Shown {
    let export = flathub.place(id).join("export");
    let path = format!("share/applications/{id}.desktop");
    doma_downloads::shown(&export, &path).unwrap_or_default()
}

/// Once after each start: apps from before Doma knew about their links.
pub async fn add_links(service: &Arc<Service>) -> Result<()> {
    // Otherwise an app that goes meanwhile could get its entry back.
    let _turn = service.flathub.turn.lock().await;
    let done = service.apart(|service| add_links_to(&flathub(service)));
    let done = done.await?;
    if done > 0 {
        tracing::info!("{done} apps from Flathub can open their own links now.");
    }
    Ok(())
}

/// Writes the entries anew that don't name the links of their app. One that somebody has deleted stays away.
fn add_links_to(flathub: &Flathub) -> Result<usize> {
    let mut done = 0;
    for id in flathub.there().into_keys() {
        let entry = entry_folder(flathub).join(format!("flathub.{id}.desktop"));
        let Ok(text) = std::fs::read_to_string(entry) else {
            continue;
        };
        let has_links = text.lines().any(|line| line.starts_with("MimeType="));
        if !has_links && !shown(flathub, &id).links.is_empty() {
            write_entry(flathub, &id)?;
            done += 1;
        }
    }
    Ok(done)
}

/// Writes the entry for the Start menu. The app's own one only gives its words and what it wants on its command line.
fn write_entry(flathub: &Flathub, id: &str) -> Result<()> {
    let export = flathub.place(id).join("export");
    let shown = shown(flathub, id);
    let title = match &*shown.title {
        "" => app_title(id),
        title => title.to_owned(),
    };
    let icon = [
        "64x64", "128x128", "256x256", "512x512", "48x48", "scalable",
    ]
    .iter()
    .map(|size| {
        let end = if *size == "scalable" { "svg" } else { "png" };
        export.join(format!("share/icons/hicolor/{size}/apps/{id}.{end}"))
    })
    .find(|path| path.is_file());
    let icon = icon
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Its windows usually go by its ID, and the desktop has to know which app that is.
    let window = match &*shown.window {
        "" => id,
        window => window,
    };
    let entry = doma_downloads::desktop_file(
        &title,
        &shown.comment,
        &icon,
        &command(flathub, id, &shown.command),
        &[
            ("Categories", &shown.categories),
            ("MimeType", &shown.links),
            ("StartupWMClass", window),
        ],
    );
    let name = format!("flathub.{id}.desktop");
    let folder = entry_folder(flathub);
    doma_downloads::write_whole(&folder, &name, &entry).map_err(Failure::io(&folder))
}

/// Flatpak only puts the app and its runtime together. Everything that it could deny is allowed, because the room around it decides.
/// `its` is what the entry of Flatpak runs: `flatpak run --command=gimp --file-forwarding org.gimp.GIMP @@u %U @@`.
fn command(flathub: &Flathub, id: &str, its: &[String]) -> Vec<String> {
    let flatpak = flathub.tool().join("bin/flatpak");
    let mut command = vec![flatpak.to_string_lossy().into_owned(), "run".into()];
    let open = [
        "--user",
        "--filesystem=host",
        "--share=network",
        "--share=ipc",
        "--device=all",
        "--socket=session-bus",
        "--socket=wayland",
        "--socket=x11",
        "--socket=pulseaudio",
        // How `doma-room` opens links and starts programs from outside. `host` leaves `/run` out.
        "--filesystem=/run/doma-room:ro",
        "--env=PATH=/run/doma-room/outside/first:/app/bin:/usr/bin:/run/doma-room/outside/last",
        "--env=XDG_DATA_DIRS=/app/share:/usr/share:/usr/share/runtime/share:/run/host/user-share:/run/host/share:/run/doma-room/share",
    ];
    command.extend(open.map(String::from));
    let mut its = its.iter();
    let before = its.by_ref().take_while(|word| *word != id);
    command.extend(
        before
            .filter(|word| word.starts_with("--command="))
            .cloned(),
    );
    command.push(id.to_owned());
    // Between these, Flatpak would hand over files one by one. The room has done that already.
    command.extend(its.filter(|word| !word.starts_with("@@")).cloned());
    command
}

/// Whatever failed or was stopped is tried once more, whatever it costs. Returns the job of one of them, if anything is missing.
pub async fn try_again(service: &Arc<Service>) -> Result<Option<String>> {
    service.flathub.now().stuck.clear();
    service.flathub.now().has_begun = true;
    settle(service).await?;
    let now = service.flathub.now();
    let job = now.going.values().next().map(|going| going.job.clone());
    Ok(job)
}

/// Another network is there, and it costs nothing. Returns whether somebody has waited for that.
pub fn network_is_free(service: &Service) -> bool {
    let mut now = service.flathub.now();
    let before = now.stuck.len();
    now.stuck.retain(|_, stuck| *stuck != Stuck::ForNetwork);
    before != now.stuck.len()
}

pub fn waits_for_network(service: &Service) -> bool {
    let now = service.flathub.now();
    now.stuck.values().any(|stuck| *stuck == Stuck::ForNetwork)
}

/// Asks Flathub for the present version of an app, and puts it into the profile. That is what gets it.
pub async fn install(service: &Arc<Service>, caller: &Caller, id: &str) -> Result<String> {
    if !is_id(id) {
        return Err(Failure::not_found(format!(
            "Flathub has no app named \"{id}\"."
        )));
    }
    let title = app_title(id);
    caller
        .confirm(
            &service.places,
            &format!("install {title} from Flathub"),
            Vec::new(),
        )
        .await?;
    let order = Order::new("apps", format!("Asking Flathub for {title}"))
        .about(format!("flathub.{id}"))
        .app(Some(id.to_owned()));
    let (worker, id) = (Arc::clone(service), id.to_owned());
    let agreed = caller.agreed();
    Ok(service.jobs.start(order, |job| async move {
        let service = worker;
        let flathub = flathub(&service);
        get_part(&service, &job, "flatpak", &flathub.tool(), &FLATPAK).await?;
        let asked = async { flathub.latest(&id).await.map_err(in_words) };
        let commit = job.unless_cancelled(asked).await?;
        let change = Change::Set {
            key: format!("software.flathub.{id}"),
            value: commit.into(),
            computers: Computers::All,
        };
        let changes = serde_json::to_string(&[change])?;
        let applied = crate::own::apply(&service, &agreed, "", &changes).await?;
        Ok(json!(applied))
    }))
}

// Newer versions, for `others::updates`.

/// What the last look has found, as far as it is about the versions that the profile has now.
pub fn newest(service: &Service, loaded: &Loaded) -> Newest {
    Newest::load(&service.places.state).of(&loaded.setup.software.flathub)
}

/// How many that are.
pub fn count(service: &Service) -> Result<usize> {
    Ok(newest(service, &*service.loaded()?).list.len())
}

/// Asks Flathub for newer versions, and notes them down. If it doesn't answer, that is a part of what was found. Returns how many there
/// are, and whether there were none before.
pub async fn look_for_newer(service: &Arc<Service>, job: &Handle) -> Result<(usize, bool)> {
    let loaded = service.loaded()?;
    let pinned = &loaded.setup.software.flathub;
    let before = newest(service, &loaded);
    if pinned.is_empty() && before == Newest::default() {
        return Ok((0, false));
    }
    if !pinned.is_empty() {
        job.say("Asking Flathub for newer versions", Some(80));
    }
    let cache = crate::others::updates::folders(&service.places).cache;
    let had_none = before.list.is_empty();
    let flathub = flathub(service);
    let asked = async { Ok(flathub.look(pinned, &cache, before).await) };
    let found = job.unless_cancelled(asked).await?;
    let state = &service.places.state;
    found.save(state).map_err(Failure::io(state))?;
    let count = found.list.len();
    Ok((count, had_none && count > 0))
}

/// Downloads these versions beside those that are there, and changes nothing else. Returns the ones that have arrived, and why the first
/// of the others hasn't. The window says that of each.
pub async fn fetch(
    service: &Arc<Service>,
    job: &Handle,
    mut newest: Newest,
) -> Result<(Vec<Newer>, Option<Failure>)> {
    if newest.list.is_empty() {
        return Ok((Vec::new(), None));
    }
    let flathub = flathub(service);
    let next = async { Ok(service.flathub.turn.lock().await) };
    let _turn = job.unless_cancelled(next).await?;
    let (mut arrived, mut trouble) = (Vec::new(), None);
    if let Err(failure) = get_part(service, job, "flatpak", &flathub.tool(), &FLATPAK).await {
        if failure.is_cancelled() {
            return Err(failure);
        }
        // The other updates go on.
        return Ok((arrived, Some(failure)));
    }
    for newer in &mut newest.list {
        let text = format!("Downloading, {} from Flathub", newer.title);
        job.say(&*text, None);
        let got = async {
            let got = flathub.fetch(&newer.id, &newer.to, |percent| {
                job.say(&*text, Some(percent))
            });
            Ok(got.await)
        };
        newer.trouble = None;
        match job.unless_cancelled(got).await? {
            Ok(()) => arrived.push(newer.clone()),
            Err(error) => {
                tracing::warn!("{} stays as it is: {error}", newer.id);
                newer.trouble = Some(why(&error).into());
                trouble.get_or_insert_with(|| {
                    let failure = in_words(error);
                    Failure {
                        text: builds::split(&failure.text).0,
                        ..failure
                    }
                });
            }
        }
    }
    let state = &service.places.state;
    newest.save(state).map_err(Failure::io(state))?;
    Ok((arrived, trouble))
}

/// These versions as changes of the profile. What the owner has changed or removed since stays as it is.
pub fn changes(service: &Service, loaded: &Loaded, arrived: &[Newer]) -> Vec<Change> {
    let pinned = &loaded.setup.software.flathub;
    let own = crate::own::of_this_computer(service, loaded);
    let arrived = arrived
        .iter()
        .filter(|newer| pinned.get(&newer.id) == Some(&newer.from));
    arrived
        .map(|newer| {
            let key = format!("software.flathub.{}", newer.id);
            Change::Set {
                computers: match own.contains(&key) {
                    true => Computers::Only(vec![loaded.computer.clone()]),
                    // The other computers have the same line.
                    false => Computers::All,
                },
                value: newer.to.clone().into(),
                key,
            }
        })
        .collect()
}

/// Waits until these apps have the version that the profile names, or can't get it. Running ones go on with the version before until
/// they end: Flatpak keeps its files that long.
pub async fn arrive(service: &Arc<Service>, apps: &[Newer]) {
    if let Err(failure) = settle(service).await {
        tracing::warn!("Nobody knows which apps from Flathub are missing: {failure}");
        return;
    }
    let going: Vec<String> = {
        let now = service.flathub.now();
        let jobs = apps.iter().filter_map(|newer| now.going.get(&newer.id));
        jobs.map(|going| going.job.clone()).collect()
    };
    let is_over = |jobs: &crate::jobs::Jobs| !going.iter().any(|job| jobs.goes_on(job));
    service.jobs.until(is_over).await;
}

/// Clears away what no app needs any more, together with the other old versions.
pub async fn tidy(service: &Arc<Service>) {
    // Whoever is at it takes long, and clears away at the end.
    if let Ok(_turn) = service.flathub.turn.try_lock() {
        flathub(service).tidy().await;
    }
}

/// Fetches the list of all apps there, for Software. The job ends once the catalog is in the cache.
pub fn read_catalog(service: &Arc<Service>) -> String {
    let text = "Getting the list of apps from Flathub";
    let worker = Arc::clone(service);
    let order = Order::new("list", text).about("flathub");
    service.jobs.start(order, |job| async move {
        let service = worker;
        let flathub = flathub(&service);
        // Nobody has asked for it. A search only finds less without it.
        if service.is_metered().await {
            return Err(Failure::unavailable(
                "This network costs money, so the list of Flathub waits for another one.",
            ));
        }
        get_part(&service, &job, "flatpak", &flathub.tool(), &FLATPAK).await?;
        let cache = crate::others::updates::folders(&service.places).cache;
        let read = async {
            let read = flathub.read_catalog(&cache, |percent| job.say(text, Some(percent)));
            read.await.map_err(in_words)
        };
        job.unless_cancelled(read).await?;
        Ok(Value::Null)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpak_denies_nothing_and_keeps_what_the_app_wants() {
        let flathub = Flathub::new("/home/amber".as_ref());
        let its = "/usr/bin/flatpak run --branch=stable --command=gimp-3 --file-forwarding org.gimp.GIMP --new @@u %U @@";
        let its: Vec<String> = its.split(' ').map(String::from).collect();
        let command = command(&flathub, "org.gimp.GIMP", &its).join(" ");
        let start = "/home/amber/.local/share/doma/flathub/.flatpak/bin/flatpak run --user --filesystem=host ";
        assert!(command.starts_with(start), "{command}");
        assert!(
            command.ends_with(" --command=gimp-3 org.gimp.GIMP --new %U"),
            "{command}"
        );
    }

    #[test]
    fn an_app_from_before_gets_only_its_own_links_and_a_deleted_entry_stays_away() {
        let home = tempfile::tempdir().unwrap();
        let flathub = Flathub::new(home.path());
        let commit = "a".repeat(64);
        let app = |id: &str, files: &[(&str, &str)]| {
            let current = flathub.folder().join("app").join(id).join("current");
            let entries = current.join(&commit).join("export/share/applications");
            std::fs::create_dir_all(&entries).unwrap();
            std::os::unix::fs::symlink(&commit, current.join("active")).unwrap();
            for (name, kinds) in files {
                let run = format!("/usr/bin/flatpak run --command=chat --file-forwarding {id}");
                let text = format!(
                    "[Desktop Entry]\nName=Chat\nExec={run} -- @@u %u @@\nMimeType={kinds}\n"
                );
                std::fs::write(entries.join(name), text).unwrap();
            }
        };
        let kinds = "x-scheme-handler/chat;x-scheme-handler/https;image/png;";
        let helper = ("org.x.Chat.Helper.desktop", "x-scheme-handler/helper;");
        app("org.x.Chat", &[("org.x.Chat.desktop", kinds), helper]);
        app("org.x.Gone", &[("org.x.Gone.desktop", kinds)]);
        app("org.x.Plain", &[("org.x.Plain.desktop", "image/png;")]);
        let entry = |id: &str| entry_folder(&flathub).join(format!("flathub.{id}.desktop"));
        std::fs::create_dir_all(entry_folder(&flathub)).unwrap();
        for id in ["org.x.Chat", "org.x.Plain"] {
            std::fs::write(entry(id), "[Desktop Entry]\nName=Old\n").unwrap();
        }

        assert_eq!(add_links_to(&flathub).unwrap(), 1);
        let text = std::fs::read_to_string(entry("org.x.Chat")).unwrap();
        assert!(
            text.contains("\nMimeType=x-scheme-handler/chat;\n"),
            "{text}"
        );
        assert!(text.contains(" \"org.x.Chat\" \"--\" %u\n"), "{text}");
        let plain = std::fs::read_to_string(entry("org.x.Plain")).unwrap();
        assert!(plain.contains("Name=Old"), "{plain}");
        assert!(!entry("org.x.Gone").exists());
        assert_eq!(add_links_to(&flathub).unwrap(), 0);
    }
}
