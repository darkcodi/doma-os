//! What each app may do, between this computer and its profile. `crates/permissions/src/files.rs` says which copy counts when, and
//! `crates/history/src/answers.rs` what the file in the profile looks like.
//!
//! The permission service writes the answers of this computer, and this service writes the profile. [`settle`] compares both and brings
//! each side what it doesn't have: when the service starts, when an answer or the profile has changed, and before every look at what isn't
//! committed. Whatever fails is tried again the next time, and until then the answers here count as they are.

use crate::automatic::{self, Window};
use crate::error::{Failure, Result};
use crate::service::{Loaded, News, Now, Service, Writer};
use doma_history::{ANSWERS, ANSWERS_KEY, Answers, LARGEST_ANSWERS};
use doma_permissions::files::{
    ALL_APPS, ARRIVING, Arrival, Arriving, EVERYWHERE, Here, IN_PROFILE, read,
};
use doma_permissions::{App, Kept, Lines};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The file in the profile as this service has left it, and its path. Whoever has changed it since has done that while the service ran: the owner,
/// by hand or in one of Doma's windows.
#[derive(Default)]
pub struct Seen(Mutex<Option<(PathBuf, String)>>);

/// The answers in the profile. `None`: this computer has no place there.
fn place(service: &Service, loaded: &Loaded) -> Option<PathBuf> {
    place_of(service, loaded, ANSWERS)
}

/// The same for another file in the folder of this computer.
pub(crate) fn place_of(service: &Service, loaded: &Loaded, file: &str) -> Option<PathBuf> {
    let root = service.places.active();
    let own = root.join("hosts").join(&loaded.computer);
    let is_alone = doma_profile::host_of(&root).is_some() || loaded.profile.computers().is_empty();
    match own.is_dir() {
        true => Some(own.join(file)),
        false => is_alone.then(|| root.join(file)),
    }
}

/// `None`: it is a link, a folder, too large or no text. Nobody follows a link that came with a repository.
pub(crate) fn text(path: &Path) -> Result<Option<String>> {
    let open = std::fs::File::options()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path);
    let file = match open {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Some(String::new())),
        Err(error) if error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {
            return Ok(None);
        }
        file => file.map_err(Failure::io(path))?,
    };
    if !file.metadata().map_err(Failure::io(path))?.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    let most = LARGEST_ANSWERS as u64 + 1;
    file.take(most)
        .read_to_end(&mut bytes)
        .map_err(Failure::io(path))?;
    let bytes = Some(bytes).filter(|bytes| bytes.len() <= LARGEST_ANSWERS);
    Ok(bytes.and_then(|bytes| String::from_utf8(bytes).ok()))
}

/// Replaces a file in one step, and returns once that would survive a power cut.
pub(crate) fn write(path: &Path, text: &[u8], mode: u32) -> Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let write = || -> std::io::Result<()> {
        let file = tempfile::Builder::new()
            .prefix(".doma-")
            .tempfile_in(folder);
        let mut file = file?;
        file.write_all(text)?;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(mode))?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        std::fs::File::open(folder)?.sync_all()
    };
    write().map_err(Failure::io(path))
}

fn write_json(path: &Path, what: &impl Serialize) -> Result<()> {
    write(path, &serde_json::to_vec(what)?, 0o600)
}

/// What both sides know about one app.
struct Sides<'a> {
    /// When both last agreed. `None`: nobody knows, or not all of the profile can be read.
    before: Option<&'a Lines>,
    profile: &'a Lines,
    /// Whoever changed the profile has seen what it means.
    agreed: bool,
    /// Nobody has ever answered here, and the profile was here first.
    is_new_here: bool,
}

impl Sides<'_> {
    /// What counts from now on, on both sides.
    fn decide<T: Kept>(&self, here: &T) -> Lines {
        let ours = here.kept();
        let taken = match self.before {
            _ if self.is_new_here => here.take(&ours, self.profile, true),
            Some(before) => here.take(before, self.profile, self.agreed),
            None => {
                // What the profile doesn't mention may only be new here.
                let mut was = ours;
                was.retain(|name, _| self.profile.contains_key(name));
                here.take(&was, self.profile, false)
            }
        };
        taken.kept()
    }
}

/// What has to change here until `then` counts. The permission service may take what is on its way (`coming`) before it reads this. So a
/// line that is right now and wouldn't be after that leads back from there.
fn arrival(now: &Lines, coming: &Lines, then: &Lines) -> Option<Arrival> {
    let names: BTreeSet<&String> = [now, coming, then]
        .iter()
        .flat_map(|lines| lines.keys())
        .collect();
    let mut was = Lines::new();
    for name in names {
        let from = if now.get(name) == then.get(name) {
            coming
        } else {
            now
        };
        was.extend(from.get(name).map(|value| (name.clone(), value.clone())));
    }
    let then = then.clone();
    (was != then).then_some(Arrival { was, then })
}

/// Makes both say the same. Returns whether the profile has changed.
pub fn settle(writer: &Writer) -> Result<bool> {
    compare(writer, false)
}

/// The same after Doma itself has changed the profile for the owner. Only then does a file that is gone say that there are no answers.
pub fn settle_after_a_click(writer: &Writer) -> Result<bool> {
    compare(writer, true)
}

fn compare(writer: &Writer, by_doma: bool) -> Result<bool> {
    let service = writer.service;
    let mut seen = service
        .answers
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    // It is only known again once everything here has worked. What changes until then, nobody has agreed to.
    let last = seen.take();
    // An older Doma has put a version there with the answers of that day.
    if service.visiting()?.is_some() {
        return Ok(false);
    }
    let Now::Good(loaded) = service.now() else {
        return Ok(false);
    };
    let Some(path) = place(service, &loaded) else {
        return Ok(false);
    };
    // Held open until the end, so that everything below goes into this very folder, and never through a link.
    let own = service.places.own()?.make("permissions")?;
    let folder = own.way();
    // Both at once, or an answer in between would look like one that has to go.
    let (now, here) = Here::read_both(&folder).map_err(Failure::io(&folder))?;
    let old_text = text(&path)?.filter(|text| by_doma || !text.trim().is_empty());
    let is_missing = old_text.is_none();
    let now_text = old_text.unwrap_or_default();
    let agreed = last.is_some_and(|(place, text)| place == path && text != now_text);
    let mut profile = Answers::read(&now_text);
    profile.is_torn |= is_missing;

    let known = folder.join(IN_PROFILE);
    let before: Option<BTreeMap<String, Lines>> = read(&known);
    let never = before.is_none() && !known.exists();
    // Not one that has only been updated: there, nobody has seen what the profile says about other apps.
    let is_new_here = never && here.apps.is_empty() && here.everywhere.is_none();
    let none = Lines::new();

    let ids = here.apps.keys().chain(profile.apps.keys());
    let mut ids: BTreeSet<&str> = ids.map(String::as_str).collect();
    ids.extend(before.iter().flatten().map(|(id, _)| id.as_str()));
    ids.insert(ALL_APPS);
    let mut counts = Answers::default();
    let mut arriving = Arriving::default();
    for id in ids {
        let is_unsure = profile.is_unsure(id);
        let both = before.as_ref().filter(|_| !is_unsure);
        let sides = Sides {
            before: both.map(|all| all.get(id).unwrap_or(&none)),
            profile: profile.apps.get(id).unwrap_or(&none),
            agreed,
            is_new_here: is_new_here && !is_unsure,
        };
        let (now, coming, then) = if id == ALL_APPS {
            // Until the permission service has made a new one of it, nobody knows what it said.
            if here.everywhere.is_none() && folder.join(EVERYWHERE).exists() {
                keep(&mut counts, &profile, id);
                continue;
            }
            let coming = here.everywhere.clone().unwrap_or_default();
            let mut all = coming.clone();
            if is_new_here && is_unsure && !now_text.is_empty() {
                // It may have said so, and turning them on again is a click.
                (all.camera_off, all.microphone_off) = (true, true);
            }
            let then = sides.decide(&all);
            let now = now.everywhere.clone().unwrap_or_default();
            (now.kept(), coming.kept(), then)
        } else {
            let app = match here.apps.get(id) {
                Some(None) => {
                    keep(&mut counts, &profile, id);
                    continue;
                }
                app => app.cloned().flatten().unwrap_or_else(|| App::new(id)),
            };
            let now = now.apps.get(id).cloned().flatten();
            let now = now.map(|app| app.kept()).unwrap_or_default();
            (now, app.kept(), sides.decide(&app))
        };
        if let Some(arrival) = arrival(&now, &coming, &then) {
            arriving.0.insert(id.into(), arrival);
        }
        if !then.is_empty() {
            counts.apps.insert(id.into(), then);
        }
    }

    // In this order, each step can be done again after a crash.
    if !arriving.0.is_empty() {
        write_json(&folder.join(ARRIVING), &arriving)?;
        tell(service);
    }
    let text = counts.write(&now_text);
    let has_changed = text != now_text;
    if has_changed {
        let bus = service.session_bus().ok().and_then(|bus| bus.unique_name());
        let window = Window {
            sender: bus.map(|name| name.to_string()).unwrap_or_default(),
            page: "permissions".into(),
        };
        let click = automatic::begin(service, Some(window));
        match text.is_empty() {
            true => std::fs::remove_file(&path).map_err(Failure::io(&path))?,
            false => write(&path, text.as_bytes(), 0o644)?,
        }
        if let Some(click) = click {
            let ids = counts.apps.keys().chain(profile.apps.keys());
            let ids = ids.filter(|id| counts.apps.get(*id) != profile.apps.get(*id));
            click.finish(
                service,
                &loaded,
                ids.map(|id| format!("{ANSWERS_KEY}{id}")).collect(),
            );
        }
    }
    if before.as_ref() != Some(&counts.apps) && !(never && counts.apps.is_empty()) {
        write_json(&known, &counts.apps)?;
    }
    if has_changed || agreed {
        service.tell(News::Status);
    }
    *seen = Some((path, text));
    Ok(has_changed)
}

/// Leaves what the profile says about an app as it is.
fn keep(counts: &mut Answers, profile: &Answers, id: &str) {
    match profile.apps.get(id) {
        Some(lines) if !profile.is_unsure(id) => _ = counts.apps.insert(id.into(), lines.clone()),
        _ => _ = counts.unsure.insert(id.into()),
    }
}

/// Tells the permission service that answers wait for it. If it doesn't run, it finds them when it starts, before anybody can ask it.
fn tell(service: &Service) {
    let (Ok(bus), Ok(runtime)) = (service.session_bus(), tokio::runtime::Handle::try_current())
    else {
        return;
    };
    let bus = bus.clone();
    runtime.spawn(async move {
        let told = async {
            let names = zbus::fdo::DBusProxy::new(&bus).await?;
            let name = zbus::names::BusName::try_from(doma_bus::PERMISSIONS.bus)?;
            if names.name_has_owner(name).await? {
                doma_bus::PermissionsProxy::new(&bus)
                    .await?
                    .arrived()
                    .await?;
            }
            zbus::Result::Ok(())
        };
        if let Err(error) = told.await {
            tracing::warn!("The permission service takes the new answers later: {error}");
        }
    });
}

/// Something may be different on one of the sides.
pub fn look(service: &Service) -> Result<bool> {
    settle(&service.write()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::Places;
    use crate::{changes, own};
    use doma_bus::types::JobState;
    use doma_permissions::files::{BEGUN, TAKING, file_name};
    use std::sync::Arc;
    use std::time::Duration;

    /// A computer whose permission service only ever does what its files say.
    struct Studio {
        folder: tempfile::TempDir,
        service: Arc<Service>,
        news: tokio::sync::mpsc::UnboundedReceiver<News>,
    }

    fn places(root: &Path) -> Places {
        let at = |name: &str| root.join(name);
        Places {
            home: at("home"),
            profile: at("profile"),
            state: at("state"),
            system: at("system"),
            about: at("system.json"),
            greeter: at("greeter"),
            firefox: None,
            programs: at("bin"),
            apps: at("apps"),
            profiles: at("profiles"),
            firmware: at("efivars"),
        }
    }

    fn lines(all: &[(&str, &str)]) -> Lines {
        let all = all.iter();
        all.map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    impl Studio {
        fn new() -> Studio {
            let folder = tempfile::tempdir().unwrap();
            let (service, news) = Service::new(places(folder.path()));
            own::create(&service, "Studio", "laptop").unwrap();
            let author = doma_bus::types::GitAuthor {
                name: "Mira".into(),
                email: "mira@example.org".into(),
            };
            service.repository().unwrap().set_author(&author).unwrap();
            let studio = Studio {
                folder,
                service,
                news,
            };
            std::fs::create_dir_all(studio.state("")).unwrap();
            studio
        }

        /// With everything at the root, as older profiles have it.
        fn older() -> Studio {
            let folder = tempfile::tempdir().unwrap();
            for (file, text) in [
                (
                    "profile/doma.toml",
                    "schema = 1\nname = \"Studio\"\nbuild = \"1.0\"\n",
                ),
                ("state/local.toml", "computer = \"laptop\"\n"),
                ("state/permissions/.begun.json", "{}"),
            ] {
                let file = folder.path().join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            let (service, news) = Service::new(places(folder.path()));
            service.reload().unwrap();
            Studio {
                folder,
                service,
                news,
            }
        }

        /// The service crashes, or an update replaces it.
        fn restarts(&mut self) {
            (self.service, self.news) = Service::new(places(self.folder.path()));
            self.service.reload().unwrap();
        }

        fn state(&self, file: &str) -> PathBuf {
            self.folder.path().join("state/permissions").join(file)
        }

        fn file(&self) -> PathBuf {
            place(&self.service, &self.service.loaded().unwrap()).unwrap()
        }

        fn profile(&self) -> String {
            std::fs::read_to_string(self.file()).unwrap_or_default()
        }

        /// The permission service writes an answer.
        fn answers(&self, id: &str, all: &[(&str, &str)]) {
            let app = App::new(id).with_lines(&lines(all)).unwrap();
            std::fs::write(
                self.state(&file_name(id)),
                serde_json::to_vec(&app).unwrap(),
            )
            .unwrap();
        }

        /// The permission service takes what arrives.
        fn takes(&self) {
            let here = Here::read(&self.state("")).unwrap();
            for (id, app) in here.apps {
                let app = serde_json::to_vec(&app.unwrap()).unwrap();
                std::fs::write(self.state(&file_name(&id)), app).unwrap();
            }
            _ = std::fs::remove_file(self.state(ARRIVING));
        }

        fn counts(&self, id: &str) -> Lines {
            let here = Here::read(&self.state("")).unwrap();
            here.apps
                .get(id)
                .cloned()
                .flatten()
                .map(|app| app.kept())
                .unwrap_or_default()
        }

        fn settle(&self) -> Result<bool> {
            look(&self.service)
        }

        fn uncommitted(&self) -> Vec<String> {
            let all = self.service.repository().unwrap().uncommitted().unwrap();
            all.into_iter().map(|one| one.difference.text).collect()
        }
    }

    const YES: &[(&str, &str)] = &[("folder ~/Secret", "read"), ("internet", "ask")];
    const NO: &[(&str, &str)] = &[("folder ~/Secret", "no"), ("internet", "ask")];

    #[test]
    fn an_answer_reaches_the_profile_and_its_version_names_only_the_app() {
        let studio = Studio::new();
        studio.answers("blender", YES);
        assert!(studio.settle().unwrap());
        assert!(
            studio
                .profile()
                .contains("app.blender.folder.\"~/Secret\" = \"read\"\n")
        );
        assert!(!studio.settle().unwrap(), "nothing is new");
        assert_eq!(
            studio.uncommitted(),
            ["What Blender may do: ~/Secret Read, Internet Ask me"]
        );
        // Not every use of an app is an answer.
        let mut app: App = read(&studio.state("blender.json")).unwrap();
        app.last_opened = Some(1);
        std::fs::write(
            studio.state("blender.json"),
            serde_json::to_vec(&app).unwrap(),
        )
        .unwrap();
        assert!(!studio.settle().unwrap());
        studio.answers("gimp", NO);
        studio.settle().unwrap();
        assert_eq!(studio.uncommitted().len(), 2);
        let repository = studio.service.repository().unwrap();
        repository.commit("", &[]).unwrap();
        let version = repository.versions(1).unwrap().remove(0);
        assert_eq!(version.message, "What Blender may do and 1 more");
    }

    #[test]
    fn discarding_gives_the_answer_from_before_back() {
        let studio = Studio::new();
        studio.answers("blender", NO);
        studio.answers("gimp", NO);
        studio.settle().unwrap();
        let repository = studio.service.repository().unwrap();
        repository.commit("", &[]).unwrap();
        studio.answers("blender", YES);
        studio.answers("gimp", YES);
        studio.settle().unwrap();
        let all = repository.uncommitted().unwrap();
        let one = all
            .iter()
            .find(|one| one.difference.key == "permissions.blender")
            .unwrap();
        assert!(one.difference.sensitive);
        repository.undo(std::slice::from_ref(&one.id)).unwrap();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(NO));
        assert_eq!(studio.counts("gimp"), lines(YES));
        assert_eq!(studio.uncommitted().len(), 1);
    }

    #[test]
    fn a_crash_after_any_step_loses_no_refusal() {
        // Which files are as they were before, because the crash came first.
        for lost in 0..4 {
            let mut studio = Studio::new();
            studio.answers("blender", YES);
            studio.settle().unwrap();
            let (profile, agreed) = (
                studio.profile(),
                std::fs::read(studio.state(IN_PROFILE)).unwrap(),
            );
            studio.answers("blender", NO);
            studio.settle().unwrap();
            if lost & 1 != 0 {
                std::fs::write(studio.file(), &profile).unwrap();
            }
            if lost & 2 != 0 {
                std::fs::write(studio.state(IN_PROFILE), &agreed).unwrap();
            }
            studio.restarts();
            studio.settle().unwrap();
            assert_eq!(studio.counts("blender"), lines(NO), "{lost}");
            assert!(studio.profile().contains("\"no\""), "{lost}");
        }
    }

    #[test]
    fn a_disk_that_takes_nothing_changes_nothing_here() {
        let studio = Studio::new();
        studio.answers("blender", YES);
        studio.settle().unwrap();
        studio.answers("blender", NO);
        let folder = studio.file().parent().unwrap().to_owned();
        let may_write = |may: bool| {
            let mode = if may { 0o755 } else { 0o555 };
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        may_write(false);
        let failed = studio.settle();
        may_write(true);
        assert!(failed.is_err());
        assert_eq!(studio.counts("blender"), lines(NO));
        assert!(studio.settle().unwrap() && studio.profile().contains("\"no\""));
    }

    #[test]
    fn what_a_repository_brings_counts_once_somebody_has_seen_it() {
        let mut studio = Studio::new();
        studio.answers("blender", NO);
        studio.settle().unwrap();
        let more = studio.profile().replace("\"no\"", "\"read\"");
        // While the service runs: by hand, or with **Get changes**.
        std::fs::write(studio.file(), &more).unwrap();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(YES));
        // It is on its way until the permission service has it, also after a crash.
        studio.restarts();
        studio.settle().unwrap();
        studio.takes();
        assert_eq!(
            (studio.counts("blender"), studio.profile()),
            (lines(YES), more.clone())
        );
        // An older Doma went back in History. When the service starts, nobody has agreed to that.
        studio.answers("blender", NO);
        studio.settle().unwrap();
        std::fs::write(studio.file(), &more).unwrap();
        studio.restarts();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(NO));
        assert!(studio.profile().contains("\"no\""));
        // What allows less always counts.
        let less = studio.profile().replace("\"ask\"", "\"no\"");
        std::fs::write(studio.file(), less).unwrap();
        studio.restarts();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender")["internet"], "no");
    }

    #[test]
    fn an_older_doma_in_between_brings_no_right_back() {
        let mut studio = Studio::new();
        studio.answers("blender", YES);
        studio.settle().unwrap();
        // It writes its own files, and leaves out what it doesn't know.
        let refused = r#"{"app":"blender","levels":{"internet":"ask"},"files":[{"path":"~/Secret","may":"no","is-folder":true}]}"#;
        std::fs::write(studio.state("blender.json"), refused).unwrap();
        studio.restarts();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(NO));
        assert!(!studio.profile().contains("\"read\""));
    }

    #[test]
    fn going_back_in_history_leaves_the_answers() {
        let studio = Studio::new();
        studio.answers("blender", YES);
        studio.settle().unwrap();
        let repository = studio.service.repository().unwrap();
        let first = repository.commit("", &[]).unwrap();
        studio.answers("blender", NO);
        studio.settle().unwrap();
        repository.commit("", &[]).unwrap();
        repository.visit(&first).unwrap();
        studio.service.forget_visit();
        assert!(studio.profile().contains("\"no\""));
        studio.settle().unwrap();
        repository.end_visit().unwrap();
        studio.service.forget_visit();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(NO));
        assert!(studio.profile().contains("\"no\""));
    }

    #[test]
    fn a_restored_profile_cannot_select_the_owners_home() {
        let studio = Studio::new();
        let old = "app.firefox.everything = \"yes\"\napp.firefox.microphone = \"no\"\napp.firefox.folder.\"~/Private\" = \"empty-folder\"\n";
        std::fs::write(studio.file(), old).unwrap();
        studio.settle().unwrap();
        studio.takes();
        let migrated = studio.counts("firefox");
        assert_eq!(migrated["internet"], "yes");
        assert_eq!(migrated["microphone"], "no");
        assert_eq!(migrated["folder ~/Private"], "empty-folder");
        assert!(!migrated.contains_key("everything"));
        assert!(!studio.profile().contains("everything"));
        let here = Here::read(&studio.state("")).unwrap();
        assert!(!here.apps["firefox"].as_ref().unwrap().everything);
        studio.settle().unwrap();
        assert_eq!(studio.counts("firefox"), migrated);
    }

    #[test]
    fn answers_from_before_move_once_and_a_new_computer_takes_them() {
        let studio = Studio::new();
        studio.answers("blender", NO);
        std::fs::write(studio.state(BEGUN), r#"{"apps-from-before":["firefox"]}"#).unwrap();
        let old = r#"{"app":"firefox","decided":true,"everything":true,"last-opened":5}"#;
        std::fs::write(studio.state("firefox.json"), old).unwrap();
        std::fs::write(studio.state(EVERYWHERE), r#"{"camera-off":true}"#).unwrap();
        studio.settle().unwrap();
        let profile = studio.profile();
        assert!(profile.contains("all-apps.camera = \"off\"") && !profile.contains("firefox"));
        // Set up again, with nothing but the repository. One line there can't be read.
        std::fs::remove_dir_all(studio.folder.path().join("state/permissions")).unwrap();
        let broken =
            format!("{profile}app.gimp.folder.\"~/a\" = \"read\"\napp.gimp.folder.\"~ = \"no\"\n");
        std::fs::write(studio.file(), &broken).unwrap();
        let mut studio = studio;
        studio.restarts();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(NO));
        assert!(studio.counts("gimp").is_empty());
        assert!(
            Here::read(&studio.state(""))
                .unwrap()
                .everywhere
                .unwrap()
                .camera_off
        );
        assert!(
            studio.profile().contains("all-apps.camera = \"off\"")
                && !studio.profile().contains("gimp")
        );
        // A link leads nowhere, and what is known here takes its place.
        std::fs::remove_file(studio.file()).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", studio.file()).unwrap();
        studio.settle().unwrap();
        assert!(studio.file().symlink_metadata().unwrap().is_file());
        assert_eq!(studio.counts("blender"), lines(NO));
    }

    #[test]
    fn a_broken_file_here_allows_nothing_and_takes_nothing_from_the_profile() {
        let studio = Studio::new();
        studio.answers("blender", YES);
        studio.answers("gimp", YES);
        studio.settle().unwrap();
        let before = studio.profile();
        std::fs::write(studio.state("blender.json"), "{").unwrap();
        studio.settle().unwrap();
        assert_eq!(studio.profile(), before);
        assert_eq!(
            (studio.counts("blender"), studio.counts("gimp")),
            (Lines::new(), lines(YES))
        );
    }

    #[test]
    fn a_right_that_was_taken_back_before_it_arrived_stays_away() {
        let studio = Studio::new();
        studio.answers("blender", NO);
        studio.settle().unwrap();
        let no = studio.profile();
        std::fs::write(studio.file(), no.replace("\"no\"", "\"read\"")).unwrap();
        studio.settle().unwrap();
        // No app in a room runs, so nobody has taken it when the owner thinks again.
        std::fs::write(studio.file(), &no).unwrap();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(NO));
        studio.settle().unwrap();
        studio.takes();
        assert_eq!(
            (studio.counts("blender"), studio.profile()),
            (lines(NO), no)
        );
    }

    #[test]
    fn a_no_after_a_disk_that_was_full_for_a_moment_stays() {
        let studio = Studio::new();
        studio.answers("blender", NO);
        studio.settle().unwrap();
        studio.answers("blender", YES);
        let may_write = |mode| {
            std::fs::set_permissions(studio.state(""), std::fs::Permissions::from_mode(mode))
                .unwrap();
        };
        // The profile has it, and the note about that can't be written.
        may_write(0o555);
        let failed = studio.settle();
        may_write(0o755);
        assert!(failed.is_err() && studio.profile().contains("\"read\""));
        studio.answers("blender", NO);
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(NO));
        assert!(studio.profile().contains("\"no\""));
    }

    #[test]
    fn an_answer_in_the_middle_of_a_look_survives() {
        let studio = Studio::new();
        // So many that reading them takes a moment.
        for app in 0..100 {
            studio.answers(&format!("app{app}"), NO);
        }
        studio.answers("blender", YES);
        studio.settle().unwrap();
        let is_over = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            // The owner goes back and forth. Nobody has changed the profile, so there is never anything to bring here.
            scope.spawn(|| {
                let (path, new) = (studio.state(&file_name("blender")), studio.state(".new"));
                while !is_over.load(std::sync::atomic::Ordering::Relaxed) {
                    for all in [NO, YES] {
                        let app = App::new("blender").with_lines(&lines(all)).unwrap();
                        // Without waiting for the disk, so that one is always about to come.
                        std::fs::write(&new, serde_json::to_vec(&app).unwrap()).unwrap();
                        std::fs::rename(&new, &path).unwrap();
                    }
                }
            });
            for _ in 0..60 {
                studio.settle().unwrap();
                let arrives = studio.state(ARRIVING).exists();
                if arrives {
                    is_over.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                assert!(!arrives, "an answer from before is on its way back");
            }
            is_over.store(true, std::sync::atomic::Ordering::Relaxed);
        });
    }

    #[test]
    fn what_the_permission_service_takes_right_now_is_no_answer() {
        let studio = Studio::new();
        studio.answers("blender", NO);
        studio.settle().unwrap();
        let more = studio.profile().replace("\"no\"", "\"read\"");
        std::fs::write(studio.file(), &more).unwrap();
        studio.settle().unwrap();
        std::fs::rename(studio.state(ARRIVING), studio.state(TAKING)).unwrap();
        assert!(!studio.settle().unwrap(), "the profile isn't changed back");
        assert_eq!(studio.profile(), more);
        assert!(!studio.state(ARRIVING).exists());
    }

    #[test]
    fn after_an_update_nobody_has_agreed_to_what_was_there_already() {
        let studio = Studio::new();
        studio.answers("blender", NO);
        let theirs = "app.blender.folder.\"~/Secret\" = \"read\"\napp.evil.everything = \"yes\"\napp.gimp.camera = \"no\"\n";
        std::fs::write(studio.file(), theirs).unwrap();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender"), lines(NO));
        assert!(studio.counts("evil").is_empty() && !studio.profile().contains("evil"));
        assert_eq!(studio.counts("gimp")["camera"], "no");
    }

    #[test]
    fn whoever_deletes_a_copy_brings_no_right_back() {
        let mut studio = Studio::new();
        let everywhere = r#"{"camera-off":true,"closed-folders":["~/Secret"]}"#;
        studio.answers("blender", NO);
        std::fs::write(studio.state(EVERYWHERE), everywhere).unwrap();
        studio.settle().unwrap();
        let all = studio.profile();
        let is_whole = |studio: &Studio, what: &str| {
            assert_eq!(studio.counts("blender"), lines(NO), "{what}");
            let here = Here::read(&studio.state("")).unwrap().everywhere;
            let here = here.unwrap_or_default();
            assert!(here.camera_off && here.closes("~/Secret"), "{what}");
            assert_eq!(studio.profile(), all, "{what}");
        };
        std::fs::remove_file(studio.file()).unwrap();
        studio.settle().unwrap();
        is_whole(&studio, "the file in the profile, while the service runs");
        std::fs::remove_file(studio.file()).unwrap();
        studio.restarts();
        studio.settle().unwrap();
        is_whole(&studio, "the file in the profile, before it starts");
        for file in ["blender.json", EVERYWHERE, IN_PROFILE] {
            std::fs::remove_file(studio.state(file)).unwrap();
            studio.settle().unwrap();
            is_whole(&studio, file);
            studio.takes();
        }
        // While something is on its way, too: that comes, and nothing that was refused goes.
        let more = all.replace("\"ask\"", "\"yes\"") + "app.gimp.camera = \"yes\"\n";
        std::fs::write(studio.file(), &more).unwrap();
        studio.settle().unwrap();
        assert!(studio.state(ARRIVING).exists());
        std::fs::remove_file(studio.state("blender.json")).unwrap();
        for _ in 0..2 {
            studio.settle().unwrap();
            assert_eq!(studio.profile(), more);
            studio.takes();
        }
        assert_eq!(studio.counts("blender")["folder ~/Secret"], "no");
        assert_eq!(studio.counts("blender")["internet"], "yes");
        assert_eq!(studio.counts("gimp")["camera"], "yes");
    }

    #[test]
    fn discarding_the_only_answers_takes_them_away() {
        let studio = Studio::new();
        studio.answers("blender", YES);
        studio.settle().unwrap();
        let repository = studio.service.repository().unwrap();
        let id = repository.uncommitted().unwrap().remove(0).id;
        changes::take_back(&studio.service, &id, &own::Agreed::ToAll).unwrap();
        assert!(studio.counts("blender").is_empty());
        assert!(studio.uncommitted().is_empty(), "{}", studio.profile());
    }

    #[test]
    fn nothing_that_is_broken_gives_an_app_more_or_takes_a_refusal_away() {
        let mut studio = Studio::new();
        std::fs::write(studio.state(EVERYWHERE), r#"{"camera-off":true}"#).unwrap();
        for id in ["blender", "gimp"] {
            studio.answers(id, NO);
        }
        studio.settle().unwrap();
        let fine = studio.profile();
        for restarts in [false, true] {
            for (from, to) in [
                // An editor that has only written a part of it, a full disk, and letters that are gone or too many.
                (&*fine, ""),
                ("app.gimp.internet = \"ask\"\n", "app.gimp.inter"),
                ("all-apps.camera", "ll-apps.camera"),
                ("all-apps.camera", "\"all-apps.camera"),
                (
                    "app.blender.folder.\"~/Secret\" = \"no\"",
                    "app.blender.folder.\"~/Secret\" = \"read",
                ),
                (
                    "app.gimp.folder",
                    "app.gimp.internet = \"yes\"\n>>>>>>> theirs\napp.gimp.folder",
                ),
                (
                    "app.gimp.folder.\"~/Secret\" = \"no\"",
                    "app.gimp.everything = \"yes\"\napp.gimp.everything = \"yes\"",
                ),
            ] {
                let text = fine.replace(from, to);
                assert_ne!(text, fine);
                std::fs::write(studio.file(), &text).unwrap();
                if restarts {
                    studio.restarts();
                }
                studio.settle().unwrap();
                assert_eq!(studio.profile(), fine, "{text}");
                assert!(!studio.state(ARRIVING).exists(), "{text}");
            }
        }
    }

    #[test]
    fn answers_stay_when_their_place_is_another_one() {
        // A file for this computer alone comes into the profile. Then its answers are beside that.
        for others in ["", "app.blender.folder.\"~/Secret\" = \"read\"\n"] {
            let studio = Studio::older();
            studio.answers("blender", NO);
            studio.settle().unwrap();
            let old = studio.file();
            std::fs::create_dir_all(old.with_file_name("hosts/laptop")).unwrap();
            assert_ne!(studio.file(), old);
            if !others.is_empty() {
                std::fs::write(studio.file(), others).unwrap();
            }
            studio.settle().unwrap();
            assert_eq!(
                studio.counts("blender")["folder ~/Secret"],
                "no",
                "{others}"
            );
            assert!(studio.profile().contains("\"no\""));
        }
    }

    #[test]
    fn what_counts_until_an_app_is_closed_makes_no_old_right_last() {
        let mut studio = Studio::new();
        studio.answers("blender", &[("internet", "yes")]);
        studio.settle().unwrap();
        let old = studio.profile();
        studio.answers("blender", &[("internet", "ask")]);
        studio.settle().unwrap();
        // The owner allows it until Blender is closed. Then the power goes, and an older Doma has gone back in History.
        let mut app: App = read(&studio.state("blender.json")).unwrap();
        app.for_now.insert(
            doma_permissions::Kind::Internet,
            doma_permissions::Level::Yes,
        );
        write_json(&studio.state("blender.json"), &app).unwrap();
        std::fs::write(studio.file(), old).unwrap();
        studio.restarts();
        studio.settle().unwrap();
        assert_eq!(studio.counts("blender")["internet"], "ask");
    }

    #[tokio::test]
    async fn an_answer_is_committed_and_never_pushed_where_strangers_may_read() {
        let mut studio = Studio::new();
        let remote = studio.folder.path().join("remote.git");
        let mut made = std::process::Command::new("git");
        let made = made.args(["init", "-q", "--bare"]).arg(&remote);
        assert!(made.status().unwrap().success());
        let change = doma_profile::Change::Set {
            key: "git.private".into(),
            value: format!("file://{}", remote.display()).into(),
            computers: doma_profile::Computers::All,
        };
        own::change(&studio.service, &[change], &own::Agreed::ToAll).unwrap();
        let repository = studio.service.repository().unwrap();
        repository.commit("Address", &[]).unwrap();
        for id in ["blender", "gimp"] {
            studio.answers(id, NO);
            studio.settle().unwrap();
        }
        // Signing out doesn't wait for the 30 seconds.
        studio.service.automatic.signing_out();
        automatic::commit_ready(&studio.service).unwrap();
        assert!(
            studio.uncommitted().is_empty(),
            "{:?}",
            studio.uncommitted()
        );
        let version = repository.versions(1).unwrap().remove(0);
        assert_eq!(version.message, "What Blender may do and 1 more");
        let queued = studio.service.automatic.queued();
        assert_eq!(queued.versions, [version.id]);
        let job = changes::push_automatically(&studio.service, queued).unwrap();
        let end = async {
            while let Some(news) = studio.news.recv().await {
                match news {
                    News::Job(now) if now.id == job && now.state != JobState::Running => {
                        return now;
                    }
                    News::JobLater(id, _) => studio.service.jobs.later(&id),
                    _ => {}
                }
            }
            unreachable!("the service is still there")
        };
        let end = tokio::time::timeout(Duration::from_secs(20), end)
            .await
            .unwrap();
        assert_eq!(end.state, JobState::Failed);
        assert!(format!("{end:?}").contains("private"), "{end:?}");
        assert!(!remote.join("refs/heads/main").exists());
    }
}
