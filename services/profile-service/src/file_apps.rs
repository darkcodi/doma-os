//! Apps from downloaded files: looking at one, installing it, and getting those that the profile names by their address and checksum.
//! [`doma_downloads`] unpacks them.
//!
//! As in [`crate::flathub`], whoever changes the profile only changes what is *wanted*, and [`settle`] does the rest. **An app that the
//! owner has installed from a file without putting it into the profile is none of its business.** Those that are have a
//! [`Download::address`].

mod source;

pub use source::STAND_IN;

use crate::builds;
use crate::caller::Caller;
use crate::downloads::{self, USUAL_LINUX, downloads as folder, get_part, silence, why};
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::service::{Loaded, News, Now, Service};
use doma_bus::types::{FileInstalled, FileLook, FileOptions, Pending, PendingState};
use doma_downloads::{Download, Install, Progress, SCRATCH, Spot};
use doma_profile::{Change, Computers, Difference, FileApp, differences};
use serde_json::{Value, json};
use source::Source;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::time::Instant;

const KEY: &str = "software.files.";
/// Before the key of an app, in its ID.
const ID: &str = "download.";
/// More downloads at the same time only make each of them slower. But one server that is slow must not hold up the others.
const SIDE_BY_SIDE: usize = 4;

type Wanted = BTreeMap<String, FileApp>;
type There = BTreeMap<String, Download>;

/// What is going on with these apps.
pub struct State {
    now: Mutex<Inside>,
    /// Who changes an app and its line in the profile together. Nobody downloads meanwhile, so it never takes long.
    turn: tokio::sync::Mutex<()>,
    downloads: tokio::sync::Semaphore,
}

impl Default for State {
    fn default() -> State {
        State {
            now: Mutex::default(),
            turn: tokio::sync::Mutex::default(),
            downloads: tokio::sync::Semaphore::new(SIDE_BY_SIDE),
        }
    }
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
    /// What it gets. `None` takes the app out.
    to: Option<FileApp>,
}

/// Why nobody works on an app.
#[derive(Debug, Clone, PartialEq)]
enum Stuck {
    Stopped,
    /// Until there is one that costs nothing.
    ForNetwork,
    /// Nobody has answered. It is tried again once the network has changed.
    Unreachable(String),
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
            if let Some(app) = key.strip_prefix(KEY) {
                now.stuck.remove(app);
            }
        }
    }
}

// What is wanted, and what is there.

fn there(service: &Service) -> There {
    let all = folder(service).from_files().into_iter();
    all.filter_map(|one| Some((one.id.strip_prefix(ID)?.to_owned(), one)))
        .collect()
}

/// `None` while nobody can read the profile. Then everything stays.
fn look(service: &Service) -> Option<(Wanted, There)> {
    let Now::Good(loaded) = service.now() else {
        return None;
    };
    Some((loaded.setup.software.files.clone(), there(service)))
}

/// Whether nothing has to happen. An owner who has chosen another version only for this computer keeps it until the profile names a
/// new one.
fn is_settled(wanted: Option<&FileApp>, there: Option<&Download>) -> bool {
    match (wanted, there) {
        (Some(wanted), Some(there)) => {
            there.sha256 == wanted.sha256 || there.instead_of.as_ref() == Some(&wanted.sha256)
        }
        (Some(_), None) => false,
        (None, there) => there.is_none_or(|there| there.address.is_none()),
    }
}

/// The apps with which something has to happen.
fn open(wanted: &Wanted, there: &There) -> BTreeSet<String> {
    let all = wanted.keys().chain(there.keys());
    all.filter(|app| !is_settled(wanted.get(*app), there.get(*app)))
        .cloned()
        .collect()
}

/// As the profile would have it.
fn in_the_profile(download: &Download, address: &str) -> FileApp {
    FileApp {
        title: download.title.clone(),
        version: Some(download.version.clone()).filter(|version| !version.trim().is_empty()),
        address: address.into(),
        sha256: download.sha256.clone(),
    }
}

/// What is wanted and isn't there, or the other way around, in plain words.
pub fn not_active(service: &Service, loaded: &Loaded) -> Vec<Difference> {
    let wanted = &loaded.setup.software.files;
    let there = there(service);
    let mut as_it_is = wanted.clone();
    for app in open(wanted, &there) {
        let address = |one: &Download| {
            let named = wanted.get(&app).map(|wanted| wanted.address.clone());
            one.address.clone().or(named)
        };
        let has = there
            .get(&app)
            .and_then(|one| Some(in_the_profile(one, &address(one)?)));
        match has {
            Some(has) => as_it_is.insert(app, has),
            None => as_it_is.remove(&app),
        };
    }
    if as_it_is == *wanted {
        return Vec::new();
    }
    let mut setup = loaded.setup.clone();
    setup.software.files = as_it_is;
    differences(&setup, &loaded.setup)
}

/// The same, and how far each of them is.
pub fn pending(service: &Service, loaded: &Loaded) -> Vec<Pending> {
    let found = not_active(service, loaded).into_iter();
    let now = service.file_apps.now();
    found
        .map(|difference| {
            let app = difference.key.trim_start_matches(KEY);
            let (state, text) = match now.stuck.get(app) {
                Some(Stuck::Failed(text) | Stuck::Unreachable(text)) => {
                    (PendingState::Failed, Some(builds::split(text)))
                }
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
pub fn back(service: &Service, app: &str) -> Result<Change> {
    let computers = Computers::All;
    let key = format!("{KEY}{app}");
    let there = there(service).remove(app);
    let has = there.and_then(|one| Some(in_the_profile(&one, one.address.as_ref()?)));
    Ok(match has {
        Some(has) => Change::Set {
            key,
            value: serde_json::to_value(has)?,
            computers,
        },
        None => Change::Unset { key, computers },
    })
}

// Settling.

/// Compares what is wanted with what is there, and begins what is missing. Doesn't wait for that. [`crate::apps::follow`] calls it.
pub async fn settle(service: &Arc<Service>) -> Result<()> {
    let found = service.apart(|service| Ok(look(service))).await?;
    let without_a_click = !std::mem::replace(&mut service.file_apps.now().has_begun, true);
    let Some((wanted, there)) = found else {
        return Ok(());
    };
    let open = open(&wanted, &there);
    let metered = !open.is_empty() && without_a_click && service.is_metered().await;
    let mut begin = Vec::new();
    {
        let mut now = service.file_apps.now();
        now.stuck.retain(|app, _| open.contains(app));
        now.going.retain(|app, going| {
            let is_needed = going.to.as_ref() == wanted.get(app);
            if !is_needed {
                let _ = service.jobs.cancel(&going.job);
            }
            is_needed && service.jobs.goes_on(&going.job)
        });
        for app in open {
            if now.stuck.contains_key(&app) || now.going.contains_key(&app) {
                continue;
            }
            let to = wanted.get(&app).cloned();
            match metered && to.is_some() {
                true => drop(now.stuck.insert(app, Stuck::ForNetwork)),
                false => {
                    let title = to.as_ref().map(|to| to.title.clone());
                    let title = title.or(there.get(&app).map(|one| one.title.clone()));
                    begin.push((app, title.unwrap_or_default(), to));
                }
            }
        }
    }
    for (app, title, to) in begin {
        start(service, app, title, to);
    }
    if metered {
        service.tell(News::Status);
    }
    Ok(())
}

fn start(service: &Arc<Service>, app: String, title: String, to: Option<FileApp>) {
    let text = match to {
        Some(_) => format!("Getting {title} ready"),
        None => format!("Taking {title} out"),
    };
    let order = Order::new("apps", text).app(Some(app.clone()));
    let (worker, its_app, its_to) = (Arc::clone(service), app.clone(), to.clone());
    let mut now = service.file_apps.now();
    // Somebody else can have looked at the same moment.
    let is_going = |going: &Going| going.to == to && service.jobs.goes_on(&going.job);
    if now.going.get(&app).is_some_and(is_going) {
        return;
    }
    let job = service.jobs.start(order, |job| async move {
        let (service, app) = (worker, its_app);
        let done = match its_to {
            Some(to) => get(&service, &job, &app, to).await,
            None => take_out(&service, &job, &app, &title).await,
        };
        let mut now = service.file_apps.now();
        // Another one can have taken over, if the owner has changed the wish.
        if now.going.get(&app).is_some_and(|going| going.job == job.id) {
            now.going.remove(&app);
            if let Err(failure) = &done {
                tracing::info!("{app} stays as it is: {failure}");
                let text = failure.text.clone();
                let stuck = match &*failure.code {
                    _ if failure.is_cancelled() => Stuck::Stopped,
                    "not-reachable" => Stuck::Unreachable(text),
                    _ => Stuck::Failed(text),
                };
                now.stuck.insert(app, stuck);
            }
        }
        drop(now);
        service.tell(News::Status);
        service.apps.settle_again();
        done.map(|()| Value::Null)
    });
    now.going.insert(app, Going { job, to });
}

/// Downloads a file, and installs it once its checksum is the one in the profile.
async fn get(service: &Arc<Service>, job: &Handle, app: &str, to: FileApp) -> Result<()> {
    let sorry = |failure: Failure| match failure.is_cancelled() {
        true => failure,
        false => Failure {
            text: format!("{} can't be installed. {}", to.title, failure.text),
            ..failure
        },
    };
    let (its_job, its) = (job.clone(), to.clone());
    let downloading = async {
        let _place = service.file_apps.downloads.acquire().await;
        let fetching = service.apart(move |service| {
            let scratch = scratch(service)?;
            let file = scratch.path().join(file_name(&its.address));
            let text = format!("Downloading {}", its.title);
            let source = Source::of(&service.places, &its.address)?;
            its_job.say(&*text, None);
            let tell = |percent| its_job.say(&*text, percent);
            source.fetch(&file, &its.sha256, &tell, &its_job.stop)?;
            Ok((scratch, file))
        });
        fetching.await
    };
    let (_scratch, file) = job.unless_cancelled(downloading).await.map_err(sorry)?;
    let next = async { Ok(service.file_apps.turn.lock().await) };
    let _turn = job.unless_cancelled(next).await?;
    let link = folder(service).system();
    get_part(service, job, "usual-linux", &link, &USUAL_LINUX)
        .await
        .map_err(sorry)?;
    // The owner can have done something about it since.
    let (its_app, its) = (app.to_owned(), to.clone());
    let still = service.apart(move |service| {
        Ok(look(service).is_some_and(|(wanted, there)| {
            wanted.get(&its_app) == Some(&its) && !is_settled(Some(&its), there.get(&its_app))
        }))
    });
    if !still.await? {
        return Ok(());
    }
    let wish = Wish {
        name: to.title.clone(),
        file,
        app: Some(app.to_owned()),
        named: Some(to),
        instead_of: None,
    };
    install_file(service, job, wish).await.map(|_| ())
}

async fn take_out(service: &Arc<Service>, job: &Handle, app: &str, title: &str) -> Result<()> {
    let next = async { Ok(service.file_apps.turn.lock().await) };
    let _turn = job.unless_cancelled(next).await?;
    let (app, title) = (app.to_owned(), title.to_owned());
    let gone = service.apart(move |service| {
        if look(service).is_none_or(|(wanted, _)| wanted.contains_key(&app)) {
            return Ok(());
        }
        let taken = folder(service).take_out(&format!("{ID}{app}"), &runtime());
        taken.map_err(|e| why(&title, "removed", e))
    });
    gone.await
}

/// Whatever failed or was stopped is tried once more, whatever it costs. Returns the job of one of them, if anything is missing.
pub async fn try_again(service: &Arc<Service>) -> Result<Option<String>> {
    {
        let mut now = service.file_apps.now();
        now.stuck.clear();
        now.has_begun = true;
    }
    settle(service).await?;
    let now = service.file_apps.now();
    let job = now.going.values().next().map(|going| going.job.clone());
    Ok(job)
}

/// Another network is there, and it costs nothing.
pub fn network_is_free(service: &Service) {
    let waits = |stuck: &Stuck| matches!(stuck, Stuck::ForNetwork | Stuck::Unreachable(_));
    service.file_apps.now().stuck.retain(|_, one| !waits(one));
}

pub fn waits_for_network(service: &Service) -> bool {
    let waits = |stuck: &Stuck| matches!(stuck, Stuck::ForNetwork | Stuck::Unreachable(_));
    service.file_apps.now().stuck.values().any(waits)
}

// Files on this computer.

/// In the home folder, because `/tmp` can be in memory and an app can be large.
fn scratch(service: &Service) -> Result<tempfile::TempDir> {
    let cache = cache(service);
    std::fs::create_dir_all(&cache).map_err(Failure::io(&cache))?;
    let made = tempfile::Builder::new().prefix(SCRATCH).tempdir_in(&cache);
    made.map_err(Failure::io(&cache))
}

fn cache(service: &Service) -> PathBuf {
    service.places.home.join(".cache/doma")
}

/// Before anybody can ask for anything: what a service that was killed has left there.
pub fn sweep(service: &Service) {
    let all = std::fs::read_dir(cache(service)).into_iter().flatten();
    for entry in all.flatten() {
        if entry.file_name().to_string_lossy().starts_with(SCRATCH) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| format!("/run/user/{}", rustix::process::getuid().as_raw()).into())
}

/// The last part of an address, if it is a harmless name. Software shows it.
fn file_name(address: &str) -> String {
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    let name = path.split_once('/').map_or("", |(_, path)| path);
    let name = name.rsplit('/').next().unwrap_or_default();
    let is_plain = |c: &char| c.is_ascii_alphanumeric() || "._-+~".contains(*c);
    let name: String = name.chars().filter(is_plain).take(100).collect();
    match name.trim_start_matches(['.', '-']) {
        "" => "download".into(),
        name => name.into(),
    }
}

/// Which file to install, and as what.
struct Wish {
    /// For the sentences.
    name: String,
    file: PathBuf,
    /// The app whose place it takes, or that the profile names. Without its `download.`.
    app: Option<String>,
    /// The profile asks for it.
    named: Option<FileApp>,
    instead_of: Option<String>,
}

/// Unpacks a file and installs its app. If the job is cancelled, everything is as before.
async fn install_file(service: &Arc<Service>, job: &Handle, wish: Wish) -> Result<Download> {
    let heard = Arc::new(Mutex::new(Instant::now()));
    let (its_job, its_heard, name) = (job.clone(), Arc::clone(&heard), wish.name.clone());
    let installed = service.apart(move |service| {
        let text = format!("Unpacking {}", wish.name);
        its_job.say(&*text, None);
        let mut tell = says(&its_job, text, &its_heard);
        let id = wish.app.map(|app| format!("{ID}{app}"));
        let install = Install {
            file: &wish.file,
            spot: match (&id, &wish.named) {
                (Some(id), Some(_)) => Spot::Named(id),
                (Some(id), None) => Spot::Replace(id),
                (None, _) => Spot::New,
            },
            sha256: wish.named.as_ref().map(|named| &*named.sha256),
            address: wish.named.as_ref().map(|named| &*named.address),
            instead_of: wish.instead_of.as_deref(),
            runtime: &runtime(),
        };
        let program = downloads::helper()?;
        let done = folder(service).install(install, &program, &mut tell, &|| its_job.stop.is_set());
        done.map_err(|e| why(&wish.name, "installed", e))
    });
    // Not `unless_cancelled`: whoever unpacks says itself whether it was still in time.
    tokio::select! {
        installed = installed => {
            service.tell(News::Status);
            installed
        }
        () = silence(&heard) => {
            job.stop.stop();
            Err(Failure::unavailable(format!(
                "{name} can't be installed now, because the drive doesn't answer. Try again later."
            )))
        }
    }
}

fn says<'a>(
    job: &'a Handle,
    text: String,
    heard: &'a Mutex<Instant>,
) -> impl FnMut(Progress) + use<'a> {
    move |progress| {
        *heard.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        let done = progress.bytes_done.saturating_mul(100);
        let percent = done.checked_div(progress.bytes);
        job.say(&*text, percent.map(|percent| percent.min(100) as u8));
    }
}

/// The path and the name of a file that somebody asks about.
fn named(file: &str) -> Result<(PathBuf, String)> {
    let path = PathBuf::from(file);
    let name = path.file_name().map(|name| name.to_string_lossy());
    match name.map(|name| name.into_owned()) {
        Some(name) if path.is_absolute() => Ok((path, name)),
        _ => Err(Failure::refused(
            "A file has to be named with its whole path.",
        )),
    }
}

/// Says what is in a file, without running anything of it. The job ends with a [`FileLook`].
pub fn look_at(service: &Arc<Service>, file: &str) -> Result<String> {
    let (path, name) = named(file)?;
    let text = format!("Looking at {name}");
    let order = Order::new("file", &*text).about(format!("look {file}"));
    let worker = Arc::clone(service);
    Ok(service.jobs.start(order, |job| async move {
        let its_job = job.clone();
        let looked = worker.apart(move |service| {
            let scratch = scratch(service)?;
            let heard = Mutex::new(Instant::now());
            let mut tell = says(&its_job, text, &heard);
            let (folder, program) = (folder(service), downloads::helper()?);
            let stopped = || its_job.stop.is_set();
            let seen = folder.look(&path, scratch.path(), &program, &mut tell, &stopped);
            let seen = seen.map_err(|e| why(&name, "opened", e))?;
            let wanted = look(service).map(|(wanted, _)| wanted).unwrap_or_default();
            let installed = seen.installed.map(|there| FileInstalled {
                address: there
                    .id
                    .strip_prefix(ID)
                    .and_then(|app| wanted.get(app))
                    .map(|named| named.address.clone()),
                version: Some(there.version).filter(|version| !version.is_empty()),
                same: there.sha256 == seen.sha256,
                id: there.id,
            });
            Ok(serde_json::to_value(FileLook {
                title: seen.found.title,
                version: Some(seen.found.version).filter(|version| !version.is_empty()),
                file: name,
                size: seen.size,
                sha256: seen.sha256,
                // This can take some seconds, and nobody else waits for this thread.
                address: doma_downloads::origin::address_in(&service.places.home, &path),
                installed,
            })?)
        });
        job.unless_cancelled(looked).await
    }))
}

/// Whether the same file is at an address. The job ends with `{"same": true}`, or with a sentence about what is wrong.
pub fn check_address(service: &Arc<Service>, file: &str, address: &str) -> Result<String> {
    let (path, _) = named(file)?;
    let source = Source::in_a_hurry(&service.places, address)?;
    let order = Order::new("file", format!("Asking {}", source.host));
    let worker = Arc::clone(service);
    Ok(service.jobs.start(order, |job| async move {
        let stop = job.stop.clone();
        let compared = worker.apart(move |_| {
            let file = std::fs::File::open(&path).map_err(Failure::io(&path))?;
            source.compare(&file, &stop)?;
            Ok(json!({ "same": true }))
        });
        job.unless_cancelled(compared).await
    }))
}

/// Installs a file for somebody, and puts it into the profile if they know where other computers get it. The job ends with
/// `{"id": "download.…"}`.
pub async fn install(
    service: &Arc<Service>,
    caller: &Caller,
    file: &str,
    options: &str,
) -> Result<String> {
    let (path, name) = named(file)?;
    let options: FileOptions = serde_json::from_str(options)?;
    let app = match &options.replaces {
        None => None,
        Some(id) => Some(id.strip_prefix(ID).map(String::from).ok_or_else(|| {
            Failure::not_found("The app that this file should replace isn't from a file.")
        })?),
    };
    let mut wants = format!("install {name}");
    if let Some(address) = &options.address {
        if !doma_profile::is_file_address(address) {
            return Err(Failure::refused(
                "The address has to start with https://, without a name or password in it.",
            ));
        }
        // Before anything happens: without a profile there is nothing to put it into.
        service.loaded()?;
        wants += &format!(
            " and add it to your profile, from {}",
            source::host(address)
        );
    }
    caller.confirm(&service.places, &wants, Vec::new()).await?;
    let about = format!("install {file} {}", serde_json::to_string(&options)?);
    let order = Order::new("apps", format!("Unpacking {name}")).about(about);
    let (worker, agreed) = (Arc::clone(service), caller.agreed());
    Ok(service.jobs.start(order, |job| async move {
        let service = worker;
        let next = async { Ok(service.file_apps.turn.lock().await) };
        let _turn = job.unless_cancelled(next).await?;
        let link = folder(&service).system();
        get_part(&service, &job, "usual-linux", &link, &USUAL_LINUX).await?;
        // Until the profile has it, too, this version is the owner's own, and nothing brings the old one back.
        let its_app = app.clone();
        let named = service.apart(move |service| {
            let wanted = look(service).map(|(wanted, _)| wanted).unwrap_or_default();
            Ok(its_app.and_then(|app| Some(wanted.get(&app)?.sha256.clone())))
        });
        let wish = Wish {
            name,
            file: path,
            app,
            named: None,
            instead_of: named.await?,
        };
        let download = install_file(&service, &job, wish).await?;
        // From here on it is there, so nobody can cancel it any more.
        if let Some(address) = options.address {
            add_to_profile(&service, &agreed, &download, &address).await?;
        }
        service.apps.settle_again();
        Ok(json!({ "id": download.id }))
    }))
}

async fn add_to_profile(
    service: &Arc<Service>,
    agreed: &Caller,
    download: &Download,
    address: &str,
) -> Result<()> {
    let sorry = |failure: Failure| Failure {
        text: format!(
            "{} is installed, but it isn't in your profile. {}",
            download.title, failure.text
        ),
        ..failure
    };
    let key = format!("{KEY}{}", download.id.trim_start_matches(ID));
    let its_key = key.clone();
    let only_here = service.apart(move |service| {
        let loaded = service.loaded()?;
        let own = crate::own::of_this_computer(service, &loaded);
        Ok(own.contains(&its_key).then(|| loaded.computer.clone()))
    });
    let computers = match only_here.await.map_err(sorry)? {
        Some(computer) => Computers::Only(vec![computer]),
        None => Computers::All,
    };
    let change = Change::Set {
        key,
        value: serde_json::to_value(in_the_profile(download, address))?,
        computers,
    };
    let changes = serde_json::to_string(&[change])?;
    let applied = crate::own::apply(service, agreed, "", &changes).await;
    applied.map_err(sorry)?;
    let (id, title, address) = (
        download.id.clone(),
        download.title.clone(),
        address.to_owned(),
    );
    let noted = service.apart(move |service| {
        let noted = folder(service).is_from(&id, &address);
        noted.map_err(|e| why(&title, "changed", e))
    });
    noted.await
}

/// Takes an app away with everything it kept, and out of the profile.
pub async fn remove(service: &Arc<Service>, caller: &Caller, id: String) -> Result<()> {
    let _turn = service.file_apps.turn.lock().await;
    let key = id.strip_prefix(ID).map(|app| format!("{KEY}{app}"));
    let is_named = |loaded: &Loaded| {
        let app = id.strip_prefix(ID);
        app.is_some_and(|app| loaded.setup.software.files.contains_key(app))
    };
    if let Some(key) = key.filter(|_| service.loaded().is_ok_and(|loaded| is_named(&loaded))) {
        // First, or it would come back.
        let change = Change::Unset {
            key,
            computers: Computers::All,
        };
        let changes = serde_json::to_string(&[change])?;
        crate::own::apply(service, &caller.agreed(), "", &changes).await?;
    }
    service
        .apart(move |service| downloads::remove(service, &id))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wizard asks the one, and the profile goes by the other.
    #[test]
    fn both_rules_for_an_address_are_the_same() {
        let long = format!("https://a.example/{}", "x".repeat(2048));
        for address in [
            "https://a.example/a.deb?x=1#y",
            "https://a.example",
            "https://a.example:8443/a@b",
            "https://[::1]/a",
            "https://",
            "https:///a",
            "https://?a",
            "https://-a.example/",
            "https://me@a.example/",
            "https://me:word@a.example/",
            r"https://a.example\@b.example/",
            "https://a.example/a b",
            "https://a.example/a\u{7}",
            "HTTPS://a.example/",
            "http://a.example/",
            "file:///etc/passwd",
            "",
            &long,
        ] {
            assert_eq!(
                doma_profile::is_file_address(address),
                doma_downloads::origin::is_address(address),
                "{address}"
            );
        }
    }

    #[test]
    fn an_address_gives_a_file_a_harmless_name() {
        for (address, name) in [
            (
                "https://a.example/b/ZCode-4.2.4.deb?key=secret#x",
                "ZCode-4.2.4.deb",
            ),
            ("https://a.example", "download"),
            ("https://a.example/", "download"),
            ("https://a.example/..", "download"),
            ("https://a.example/a/%2e%2e%2fetc", "2e2e2fetc"),
            ("https://a.example/-rf", "rf"),
        ] {
            assert_eq!(file_name(address), name, "{address}");
            assert_eq!(source::host(address), "a.example");
        }
    }
}
