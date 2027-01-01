//! Only a successful click in one of Doma's own windows starts a quiet period.
//! Changes seen by the file watcher, including edits to included files, never do.

use crate::service::{Loaded, News, Now};
use crate::{Result, Service, builds, changes};
use doma_history::Edit;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

const QUIET: Duration = Duration::from_secs(30);
const COOLDOWN: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, Eq, PartialEq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Window {
    pub sender: String,
    pub page: String,
}

#[derive(Default)]
pub struct Automatic {
    state: Mutex<State>,
    pub(crate) changed: Notify,
    #[cfg(test)]
    idle: Notify,
}

#[derive(Default)]
struct State {
    waiting: BTreeMap<String, Waiting>,
    closed_since_save: bool,
    watching: BTreeSet<String>,
    outgoing: Outgoing,
    send: bool,
    leaving: bool,
    pushing: bool,
    next_push: Option<Instant>,
}

struct Waiting {
    edit: Edit,
    window: Window,
    due: Instant,
    closed: bool,
}

/// Another text after each sign-in.
pub(crate) fn this_session() -> String {
    hex::encode(session())
}

/// Tokio instants cannot be shared between processes. CLOCK_MONOTONIC has
/// the same origin in both services and ignores changes to the wall clock.
fn monotonic() -> Duration {
    use rustix::time::{ClockId, clock_gettime};
    let at = clock_gettime(ClockId::Monotonic);
    Duration::new(at.tv_sec as u64, at.tv_nsec as u32)
}

fn session() -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(crate::places::boot());
    for key in ["XDG_SESSION_ID", "DBUS_SESSION_BUS_ADDRESS"] {
        hash.update([0]);
        hash.update(std::env::var_os(key).unwrap_or_default().as_encoded_bytes());
    }
    hash.finalize().into()
}

#[derive(Serialize, Deserialize)]
struct SavedClicks {
    session: [u8; 32],
    waiting: Vec<(Edit, Window, Duration, bool)>,
}

/// Only the IDs made with this option on, for this repository. Never infer
/// permission from a dirty folder, a previous installation or a Git log.
#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct Outgoing {
    destination: [u8; 32],
    pub versions: Vec<String>,
    #[serde(default)]
    not_before: Option<([u8; 32], Duration)>,
}

impl Outgoing {
    pub fn for_address(&self, address: &str) -> bool {
        self.destination == <[u8; 32]>::from(Sha256::digest(address))
    }

    fn save(&self, service: &Service) {
        let path = service.places.state.join("automatic-push.json");
        if let Err(error) = serde_json::to_vec(self)
            .map_err(crate::Failure::from)
            .and_then(|bytes| service.places.write_own(&path, &bytes))
        {
            tracing::warn!("The list of versions waiting to be pushed couldn't be saved: {error}");
        }
    }
}

pub(crate) struct Click {
    window: Window,
    before: Vec<Edit>,
}

/// Called on the writer thread, with the same writer held through finish().
pub(crate) fn begin(service: &Service, window: Option<Window>) -> Option<Click> {
    let window = window?;
    if !service.loaded().ok()?.setup.changes.auto_commit || service.visiting().ok()?.is_some() {
        return None;
    }
    Some(Click {
        window,
        before: service.repository().ok()?.edits().ok()?,
    })
}

impl Click {
    pub fn finish(self, service: &Service, loaded: &Loaded, keys: Vec<String>) {
        self.finish_with(service, loaded, |key| keys.iter().any(|one| one == key));
    }

    /// `is_one` says by its key whether a change belongs to the click.
    pub fn finish_with(self, service: &Service, loaded: &Loaded, is_one: impl Fn(&str) -> bool) {
        let auto = &service.automatic;
        if !loaded.setup.changes.auto_commit {
            auto.clear(service);
            return;
        }
        let Ok(after) = service.repository().and_then(|repo| Ok(repo.edits()?)) else {
            return;
        };
        let mut state = auto.state();
        let now = Instant::now();
        let mut added = false;
        for edit in after.iter().filter(|edit| is_one(&edit.key)) {
            if edit.takes_file_from(&self.before)
                || edit.key.starts_with("files.")
                || edit.key.starts_with("secrets.")
                || edit.key.starts_with("wifi.")
                || edit.key == "git.private"
            {
                continue;
            }
            if let Some(before) = self.before.iter().find(|e| e.id == edit.id)
                && (before == edit
                    || !state
                        .waiting
                        .get(&edit.id)
                        .is_some_and(|w| w.edit == *before))
            {
                continue;
            }
            state.waiting.insert(
                edit.id.clone(),
                Waiting {
                    window: self.window.clone(),
                    due: now + QUIET,
                    closed: false,
                    edit: edit.clone(),
                },
            );
            added = true;
        }
        state.waiting.retain(|_, item| after.contains(&item.edit));
        if added {
            for item in state
                .waiting
                .values_mut()
                .filter(|w| w.window == self.window && !w.closed)
            {
                item.due = now + QUIET;
            }
        }
        drop(state);
        auto.save_clicks(service);
        auto.changed.notify_one();
    }
}

impl Automatic {
    // Updates can replace the profile service before activation is complete.
    // Keep only exact edits. Never rediscover work by scanning at sign-in.
    fn save_clicks(&self, service: &Service) {
        let now = Instant::now();
        let at = monotonic();
        let clicks = SavedClicks {
            session: session(),
            waiting: self
                .state()
                .waiting
                .values()
                .map(|w| {
                    (
                        w.edit.clone(),
                        w.window.clone(),
                        at + w.due.saturating_duration_since(now),
                        w.closed,
                    )
                })
                .collect(),
        };
        let path = service.places.state.join("automatic-commits.json");
        if let Err(error) = serde_json::to_vec(&clicks)
            .map_err(crate::Failure::from)
            .and_then(|bytes| service.places.write_own(&path, &bytes))
        {
            tracing::warn!(
                "The list of changes waiting to be committed couldn't be saved: {error}"
            );
        }
    }

    fn clear(&self, service: &Service) {
        self.state().waiting.clear();
        self.save_clicks(service);
    }

    pub fn restore(&self, service: &Service) {
        let here = session();
        let at = monotonic();
        let now = Instant::now();
        let path = service.places.state.join("automatic-commits.json");
        if let Ok(bytes) = service.places.read_own(&path)
            && let Ok(clicks) = serde_json::from_slice::<SavedClicks>(&bytes)
        {
            let mut state = self.state();
            for (edit, window, due, closed) in clicks.waiting {
                state.waiting.insert(
                    edit.id.clone(),
                    Waiting {
                        edit,
                        due: now + due.saturating_sub(at).min(QUIET),
                        closed: closed || clicks.session != here,
                        window,
                    },
                );
            }
        }
        let path = service.places.state.join("automatic-push.json");
        if let Ok(bytes) = service.places.read_own(&path)
            && let Ok(outgoing) = serde_json::from_slice::<Outgoing>(&bytes)
        {
            let mut state = self.state();
            if let Some((previous, due)) = outgoing.not_before
                && previous == here
            {
                state.next_push = Some(now + due.saturating_sub(at).min(COOLDOWN));
            }
            state.outgoing = outgoing;
            drop(state);
            self.retry();
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn closed(&self, sender: &str, page: Option<&str>) {
        let mut state = self.state();
        if page.is_none() {
            state.watching.remove(sender);
        }
        let mut changed = false;
        for item in state.waiting.values_mut() {
            if !item.closed
                && item.window.sender == sender
                && page.is_none_or(|p| p == item.window.page)
            {
                item.closed = true;
                changed = true;
            }
        }
        state.closed_since_save |= changed;
        drop(state);
        self.changed.notify_one();
    }

    pub(crate) fn signing_out(&self) {
        self.state().leaving = true;
        self.retry();
    }

    pub(crate) fn retry(&self) {
        self.state().send = true;
        self.changed.notify_one();
    }

    pub(crate) fn committed(&self, service: &Service, loaded: &Loaded, version: &str) {
        let Some(address) = &loaded.setup.git.private else {
            return;
        };
        if !loaded.setup.changes.auto_push {
            return;
        }
        let mut state = self.state();
        if !state.outgoing.for_address(address) {
            state.outgoing = Outgoing {
                destination: Sha256::digest(address).into(),
                versions: Vec::new(),
                not_before: state.outgoing.not_before,
            };
        }
        state.outgoing.versions.push(version.into());
        state.outgoing.save(service);
        state.send = true;
        drop(state);
        self.changed.notify_one();
    }

    pub(crate) fn committed_by_hand(&self, service: &Service, ids: &[String]) {
        let mut state = self.state();
        let before = state.waiting.len();
        state
            .waiting
            .retain(|id, _| !ids.is_empty() && !ids.contains(id));
        if state.waiting.len() != before {
            drop(state);
            self.save_clicks(service);
        }
    }

    pub(crate) fn pushed(&self, service: &Service, address: &str, sent: &[String]) {
        let mut state = self.state();
        if state.outgoing.for_address(address) && !state.outgoing.versions.is_empty() {
            state.outgoing.versions.retain(|id| !sent.contains(id));
            state.outgoing.save(service);
        }
    }

    pub(crate) fn queued(&self) -> Outgoing {
        self.state().outgoing.clone()
    }

    pub(crate) fn push_ended(&self) {
        self.state().pushing = false;
        self.changed.notify_one();
    }

    fn start_push(&self, service: &Service) -> Option<Outgoing> {
        let mut state = self.state();
        state.take_push(Instant::now())?;
        state.outgoing.not_before = Some((session(), monotonic() + COOLDOWN));
        state.outgoing.save(service);
        Some(state.outgoing.clone())
    }
}

impl State {
    fn deadline(&self, now: Instant) -> Option<Instant> {
        let waiting = self
            .waiting
            .values()
            .filter(|w| !w.closed && w.due > now)
            .map(|w| w.due);
        waiting
            .chain(
                self.next_push
                    .filter(|at| self.send && !self.outgoing.versions.is_empty() && *at > now),
            )
            .min()
    }

    fn take_push(&mut self, now: Instant) -> Option<Outgoing> {
        if self.pushing
            || !self.send
            || self.outgoing.versions.is_empty()
            || (!self.leaving && self.next_push.is_some_and(|at| now < at))
        {
            return None;
        }
        self.next_push = Some(now + COOLDOWN);
        self.pushing = true;
        self.send = false;
        Some(self.outgoing.clone())
    }
}

/// Do no Git work until a deadline or a close. A slow install is woken by
/// its next status change, never by a periodic check.
pub(crate) fn commit_ready(service: &Arc<Service>) -> Result<()> {
    let writer = service.write()?;
    let auto = &service.automatic;
    if service.visiting()?.is_some() || !service.loaded()?.setup.changes.auto_commit {
        auto.clear(service);
        return Ok(());
    }
    let loaded = writer.loaded()?;
    if std::mem::take(&mut auto.state().closed_since_save) {
        auto.save_clicks(service);
    }
    let pending = builds::pending(service, &loaded)?;
    let edits: Vec<_> = {
        let state = auto.state();
        state
            .waiting
            .values()
            .filter(|w| w.closed || state.leaving || w.due <= Instant::now())
            .filter(|w| !pending.iter().any(|p| p.difference.key == w.edit.key))
            .map(|w| w.edit.clone())
            .collect()
    };
    if edits.is_empty() {
        return Ok(());
    }
    let repo = service.repository()?;
    if repo.author()?.problem().is_some() {
        return Ok(());
    }
    // A busy repository or a failed write leaves these exact clicks eligible.
    // There is no timer for a past deadline. The next event can try again.
    let version = match repo.commit_edits(&edits) {
        Ok(version) => Some(version),
        Err(doma_history::Error::NothingToCommit) => None,
        Err(error) => return Err(error.into()),
    };
    auto.state()
        .waiting
        .retain(|_, item| !edits.contains(&item.edit));
    auto.save_clicks(service);
    if let Some(version) = version {
        auto.committed(service, &loaded, &version);
        service.names_matter.notify_one();
        service.tell(News::Status);
    }
    Ok(())
}

async fn watch(service: Arc<Service>, sender: String) {
    let Ok(bus) = service.session_bus() else {
        return;
    };
    let gone = async {
        let dbus = zbus::fdo::DBusProxy::new(bus).await?;
        let mut changes = dbus
            .receive_name_owner_changed_with_args(&[(0, sender.as_str())])
            .await?;
        if let Ok(name) = sender.as_str().try_into()
            && dbus.name_has_owner(name).await?
        {
            changes.next().await;
        }
        zbus::Result::Ok(())
    };
    if gone.await.is_ok() {
        service.automatic.closed(&sender, None);
    }
}

pub async fn follow(service: Arc<Service>) {
    let auto = &service.automatic;
    loop {
        // A second window can become due while the first one is being
        // committed. In that case sleep_until must return immediately.
        let checked = Instant::now();
        let (ready, watch_for) = {
            let mut state = auto.state();
            let mut watch_for = BTreeSet::new();
            let mut ready = false;
            for item in state.waiting.values() {
                if item.closed || state.leaving || item.due <= checked {
                    ready = true;
                } else if !state.watching.contains(&item.window.sender) {
                    watch_for.insert(item.window.sender.clone());
                }
            }
            state.watching.extend(watch_for.iter().cloned());
            (ready, watch_for)
        };
        for sender in watch_for {
            tokio::spawn(watch(Arc::clone(&service), sender));
        }
        if ready && let Err(error) = service.apart(commit_ready).await {
            tracing::warn!("A change couldn't be committed: {error}");
        }
        if let Now::Good(loaded) = service.now() {
            if !loaded.setup.changes.auto_commit && !auto.state().waiting.is_empty() {
                let _ = service
                    .apart(|service| {
                        let _writing = service.write()?;
                        if !service.loaded()?.setup.changes.auto_commit {
                            service.automatic.clear(service);
                        }
                        Ok(())
                    })
                    .await;
            }
            if !loaded.setup.changes.auto_push {
                auto.state().send = false;
            }
            let waiting = {
                let state = auto.state();
                !state.pushing
                    && state.send
                    && !state.outgoing.versions.is_empty()
                    && (state.leaving || state.next_push.is_none_or(|t| t <= Instant::now()))
            };
            if waiting && !service.is_metered().await {
                let outgoing = service
                    .apart(|service| Ok(service.automatic.start_push(service)))
                    .await
                    .ok()
                    .flatten();
                if let Some(outgoing) = outgoing
                    && let Err(error) = changes::push_automatically(&service, outgoing)
                {
                    auto.push_ended();
                    tracing::warn!("A version couldn't be pushed: {error}");
                }
            }
        }
        let at = auto.state().deadline(checked);
        #[cfg(test)]
        auto.idle.notify_one();
        match at {
            Some(at) => tokio::select! {
                () = tokio::time::sleep_until(at) => {}
                () = auto.changed.notified() => {}
            },
            None => auto.changed.notified().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::own::{self, Agreed};
    use doma_profile::{Change, Computers};

    fn studio() -> (tempfile::TempDir, Arc<Service>) {
        use crate::places::Places;
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let places = Places {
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
        };
        let (service, _) = Service::new(places);
        own::create(&service, "Studio", "laptop").unwrap();
        (folder, service)
    }

    fn click(service: &Service, page: &str, key: &str, value: bool) {
        let window = Window {
            sender: ":1.5".into(),
            page: page.into(),
        };
        let change = Change::Set {
            key: key.into(),
            value: value.into(),
            computers: Computers::All,
        };
        own::change(service, &[change], &Agreed::Window(window)).unwrap();
    }

    #[tokio::test]
    async fn entering_the_author_wakes_the_worker_and_a_busy_branch_retries_on_news() {
        let (_folder, service) = studio();
        let repo = service.repository().unwrap();
        click(
            &service,
            "mouse",
            "mouse.left-handed",
            !service.setup().unwrap().mouse.left_handed,
        );
        let auto = &service.automatic;
        auto.closed(":1.5", Some("mouse"));
        // Consume the initial wake-up. The worker also looks once when it starts.
        auto.changed.notified().await;
        let worker = tokio::spawn(follow(Arc::clone(&service)));
        let idle = || tokio::time::timeout(Duration::from_secs(10), auto.idle.notified());
        idle().await.unwrap();
        assert_eq!(repo.edits().unwrap().len(), 1);
        let lock = service.places.profile.join(".git/refs/heads/main.lock");
        std::fs::write(&lock, "").unwrap();
        crate::bus::Interface {
            service: Arc::clone(&service),
        }
        .set_git_author("Mira".into(), "mira@example.org".into())
        .await
        .unwrap();
        idle().await.unwrap();
        assert_eq!(auto.state().waiting.len(), 1);
        assert!(auto.state().deadline(Instant::now()).is_none());
        let restored = Automatic::default();
        restored.restore(&service);
        assert!(restored.state().waiting.values().next().unwrap().closed);
        std::fs::remove_file(lock).unwrap();
        service.tell(News::Status);
        idle().await.unwrap();
        assert!(repo.edits().unwrap().is_empty());
        worker.abort();
        let _ = worker.await;
    }

    #[test]
    fn replacing_the_service_keeps_the_window_and_both_deadlines() {
        let (_folder, service) = studio();
        click(
            &service,
            "mouse",
            "mouse.left-handed",
            !service.setup().unwrap().mouse.left_handed,
        );
        let auto = &service.automatic;
        auto.state().outgoing.versions.push("first".into());
        auto.retry();
        let started = Instant::now();
        assert!(auto.start_push(&service).is_some());
        let restored = Automatic::default();
        restored.restore(&service);
        let mut state = restored.state();
        let item = state.waiting.values().next().unwrap();
        assert!(!item.closed);
        assert_eq!(item.window.page, "mouse");
        assert_eq!(item.window.sender, ":1.5");
        assert!(item.due > started + Duration::from_secs(25));
        assert!(
            state
                .take_push(started + Duration::from_secs(119))
                .is_none()
        );
        assert!(state.take_push(Instant::now() + COOLDOWN).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn window_close_only_commits_its_own_finished_clicks() {
        let (_folder, service) = studio();
        let repo = service.repository().unwrap();
        let change = |page, key, value| click(&service, page, key, value);
        let initial = service.setup().unwrap();
        builds::pending(&service, &service.loaded().unwrap()).unwrap();
        change("mouse", "mouse.left-handed", !initial.mouse.left_handed);
        change("keyboard", "keyboard.num-lock", !initial.keyboard.num_lock);
        change(
            "printing",
            "services.printing",
            !initial.services.get("printing").copied().unwrap_or(false),
        );
        let waiting = || {
            repo.edits()
                .unwrap()
                .into_iter()
                .map(|e| e.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(waiting().len(), 3);
        service.automatic.closed(":1.5", Some("mouse"));
        commit_ready(&service).unwrap();
        assert_eq!(waiting().len(), 3, "the owner hasn't entered an author");
        repo.set_author(&doma_bus::types::GitAuthor {
            name: "Mira".into(),
            email: "mira@example.org".into(),
        })
        .unwrap();
        commit_ready(&service).unwrap();
        assert!(!waiting().contains(&"mouse.left-handed".into()));
        assert_eq!(waiting().len(), 2);
        service.automatic.closed(":1.5", None);
        commit_ready(&service).unwrap();
        assert_eq!(waiting(), ["services.printing"], "activation still waits");
        change("mouse", "mouse.left-handed", initial.mouse.left_handed);
        change("mouse", "mouse.left-handed", !initial.mouse.left_handed);
        assert_eq!(
            service.automatic.state().waiting.len(),
            1,
            "undoing a click leaves no version"
        );
        change("mouse", "mouse.left-handed", initial.mouse.left_handed);
        tokio::time::advance(Duration::from_secs(29)).await;
        commit_ready(&service).unwrap();
        assert_eq!(waiting().len(), 2);
        tokio::time::advance(Duration::from_secs(1)).await;
        commit_ready(&service).unwrap();
        assert_eq!(waiting(), ["services.printing"]);
        let restored = Automatic::default();
        restored.restore(&service);
        assert_eq!(
            restored.state().waiting.len(),
            1,
            "an update can replace the profile service"
        );
        change("git", "changes.auto-commit", false);
        assert!(service.automatic.state().waiting.is_empty());
    }

    #[test]
    fn automatic_push_has_one_trailing_deadline_and_logout_goes_first() {
        let mut state = State::default();
        let now = Instant::now();
        assert!(state.deadline(now).is_none());
        state.outgoing.versions.push("first".into());
        state.send = true;
        assert!(state.take_push(now).is_some());
        state.pushing = false;
        assert!(state.deadline(now).is_none());
        state.outgoing.versions.push("second".into());
        state.send = true;
        assert!(state.take_push(now + Duration::from_secs(119)).is_none());
        assert_eq!(state.deadline(now), Some(now + COOLDOWN));
        assert_eq!(state.take_push(now + COOLDOWN).unwrap().versions.len(), 2);
        state.pushing = false;
        state.send = true;
        state.leaving = true;
        assert!(state.take_push(now + COOLDOWN).is_some());
        assert!(state.deadline(now + COOLDOWN).is_none());
    }
}
