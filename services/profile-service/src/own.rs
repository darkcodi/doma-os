//! The settings of the owner's computers: reading them, changing them, and which computer has what.

use crate::apps;
use crate::caller::Caller;
use crate::error::{Failure, Result};
use crate::first_start::{TOOLS_MISSING, Wish};
use crate::held::Held;
use crate::layers::{self, Layered};
use crate::others;
use crate::others::place::{folder_in, open, way};
use crate::photo::{self, Photos};
use crate::places::{Places, set_local};
use crate::service::{Loaded, News, Service};
use doma_bus::types::{Applied, Computer};
use doma_guard::files::Closed;
use doma_history::Repository;
use doma_profile::{
    Activation, Change, Computers, Difference, Format, Hardware, Kind, PICTURE_KEY, Place, Problem,
    Profile, Schema, Scope, Setup, app_title, canonical_keys, check_computer_name, check_folder,
    differences,
};
use serde::Deserialize;
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The release that a new profile is made with, if this computer doesn't say which Doma it runs.
const RELEASE: &str = "1.0";

/// Makes the first profile. It has one computer, this one.
pub fn create(service: &Service, name: &str, computer: &str) -> Result<()> {
    check_computer_name(computer)?;
    let writer = service.write()?;
    let places = &service.places;
    let build = places.about().build.unwrap_or_else(|| RELEASE.into());
    if places.profile.join("doma.toml").symlink_metadata().is_ok()
        || places.local().exists() && doma_profile::host_of(&places.active()).is_some()
    {
        return Err(Failure::refused(
            "There is already a setup on this computer.",
        ));
    }
    let folder = doma_profile::host_folder(&places.profile, computer)?;
    if folder.symlink_metadata().is_ok() {
        return Err(Failure::refused("That name is already in use."));
    }
    let id = doma_profile::new_installation().map_err(Failure::io("installation"))?;
    let mut profile = Profile::create(&folder, name, &build)?;
    crate::places::write_whole(&folder.join("installation"), format!("{id}\n").as_bytes())?;
    if let Some(running) = crate::service::recorded(places)
        && let Ok(running) = serde_json::to_value(running)
    {
        take_over(&mut profile, &running);
    }
    set_local(places, "computer", Some(computer))?;
    set_local(places, "installation", Some(&id))?;
    // What this computer has inside is known from its installation, and so are the versions it runs.
    if let Some(hardware) = running_hardware(places) {
        write_hardware(&folder.join("hardware.toml"), &hardware)?;
    }
    if let Ok(lock) = std::fs::read(places.recorded("flake.lock")) {
        crate::places::write_whole(&places.active().join("flake.lock"), &lock)?;
    }
    service.forget_visit();
    writer.reload();
    service.loaded()?;
    // The first version is what everything later is compared with, and where History can always go back to. Without
    // Git, Doma still works, and says later what is missing.
    let first = || -> Result<()> {
        let repository: Arc<Repository> = service.repository()?;
        repository.commit("Start", &[])?;
        Ok(())
    };
    if let Err(failure) = first() {
        tracing::warn!("The new profile has no first version yet: {failure}");
    }
    Ok(())
}

/// Writes into a new profile what is running: whose computer it is, its language and time zone, and the apps and services that
/// came with it. Otherwise the next build would take all of that away, and the clock would be
/// another one at once. What only the session reads, such as the wallpaper, begins with what Doma comes with.
fn take_over(profile: &mut Profile, running: &Json) {
    let value = |setup: &Json, key: &str| {
        let value = key
            .split('.')
            .try_fold(setup, |value, name| value.get(name));
        value.filter(|value| !value.is_null()).cloned()
    };
    let fresh = profile.setup(None).ok();
    let fresh = fresh.and_then(|setup| serde_json::to_value(setup).ok());
    let fresh = fresh.unwrap_or_default();
    for entry in &Schema::current().profile {
        let Some(wanted) = value(running, &entry.key) else {
            continue;
        };
        // The clock and most apps count without a build, too.
        let is_of_the_computer = entry.activation >= Activation::Rebuild
            || entry.key.starts_with("system.")
            || entry.key == "software.apps";
        if !is_of_the_computer || value(&fresh, &entry.key).as_ref() == Some(&wanted) {
            continue;
        }
        let change = Change::Set {
            key: entry.key.clone(),
            value: wanted,
            computers: Computers::All,
        };
        // One that names a file, such as a certificate, has nothing to name here. The others are still worth having.
        if let Err(problem) = profile.apply(&change) {
            tracing::warn!("The new profile begins without {}: {problem}", entry.key);
        }
    }
    if let Err(problem) = profile.save() {
        tracing::warn!("The new profile doesn't say what this computer runs: {problem}");
    }
}

/// The hardware settings that the running system was built with.
pub fn running_hardware(places: &Places) -> Option<Hardware> {
    #[derive(Deserialize)]
    struct Recorded {
        hardware: Hardware,
    }
    let text = std::fs::read(places.recorded("hardware.json")).ok()?;
    let recorded: Recorded = serde_json::from_slice(&text).ok()?;
    Some(recorded.hardware)
}

/// Writes `hardware.toml`, without the lists that have nothing in them.
pub fn write_hardware(path: &Path, hardware: &Hardware) -> Result<()> {
    let text = toml::to_string(hardware)
        .map_err(|error| Failure::failed(format!("{}: {error}", path.display())))?;
    let lines = text.lines().filter(|line| !line.ends_with(" = []"));
    let text: String = lines.flat_map(|line| [line, "\n"]).collect();
    crate::places::write_whole(path, text.as_bytes())
}

/// Everything wrong with the files as they are now.
pub fn problems(service: &Service) -> Result<Vec<Problem>> {
    match Loaded::read(&service.places) {
        None => Err(Failure::no_profile()),
        Some(Ok(_)) => Ok(Vec::new()),
        Some(Err(problems)) => Ok(problems.0),
    }
}

// Changing something.

/// What came of a wish.
pub enum Outcome {
    Done(Applied),
    /// The owner has to agree to these sensitive settings first, or to these apps, which nobody asks about later. Nothing has
    /// changed.
    Ask(Vec<Difference>),
}

/// Who has agreed to what.
#[derive(Debug, Clone)]
pub enum Agreed {
    Window(crate::automatic::Window),
    /// The owner clicked, or the change comes from Doma itself.
    ToAll,
    /// Only to changes with these sensitive settings and apps.
    To(Vec<Difference>),
}

/// Changes the profile for a program on the bus. `changes` is a list of [`Change`].
pub async fn apply(
    service: &Arc<Service>,
    caller: &Caller,
    page: &str,
    changes: &str,
) -> Result<Applied> {
    let request = Request::Changes(serde_json::from_str(changes)?);
    apply_to(service, caller, page, request, None).await
}

pub(crate) enum Request {
    Changes(Vec<Change>),
    Choices(crate::preferences::Choices),
    /// Read both lists under the writer lock, including after a confirmation.
    Startup {
        entry: doma_profile::Startup,
        starts: bool,
    },
}

pub(crate) async fn apply_to(
    service: &Arc<Service>,
    caller: &Caller,
    page: &str,
    request: Request,
    target: Option<String>,
) -> Result<Applied> {
    let request = Arc::new(request);
    let mut agreed = match caller.is_trusted(&service.places).await {
        true => caller.window(page).map_or(Agreed::ToAll, Agreed::Window),
        false => Agreed::To(Vec::new()),
    };
    // Asked twice at most: if the profile changes while the prompt is open, the question may be another one.
    for _ in 0..3 {
        let (wish, to) = (Arc::clone(&request), agreed.clone());
        let target = target.clone();
        match service
            .apart(move |service| {
                let done = change_to(service, &wish, &to, target.as_deref());
                let Err(failure) = &done else { return done };
                let server = service.app_settings.get();
                let Some(server) = server.filter(|_| failure.code == TOOLS_MISSING) else {
                    return done;
                };
                // Nothing is saved yet. `first_start` does this again later.
                let wish = Wish::Change {
                    request: wish,
                    agreed: to,
                    target,
                };
                service.first_start.begin(server, wish)?;
                Ok(Outcome::Done(Applied {
                    changed: false,
                    activation: Activation::Immediate,
                    files: Vec::new(),
                }))
            })
            .await?
        {
            Outcome::Done(applied) => return Ok(applied),
            Outcome::Ask(asks) => {
                let wants = match asks.iter().any(|one| one.sensitive) {
                    true => "change sensitive settings".into(),
                    false => apps::in_the_question(&asks),
                };
                caller
                    .confirm(&service.places, &wants, asks.clone())
                    .await?;
                agreed = Agreed::To(asks);
            }
        }
    }
    Err(Failure::new(
        "changed",
        "Your profile keeps changing while Doma asks you. Nothing was saved. Try again.",
    ))
}

/// Makes all of these changes, or none of them.
pub fn change(service: &Service, changes: &[Change], agreed: &Agreed) -> Result<Outcome> {
    let writer = service.write()?;
    let before = writer.loaded()?;
    change_with(&writer, &before, changes, agreed)
}

pub(crate) fn change_to(
    service: &Service,
    request: &Request,
    agreed: &Agreed,
    target: Option<&str>,
) -> Result<Outcome> {
    let writer = service.write()?;
    if target.is_some() {
        // A checkout may have beaten the file watcher to the writer lock.
        writer.reload();
    }
    let before = writer.loaded()?;
    if target.is_some_and(|target| target != crate::preferences::target(service, &before)) {
        return Err(Failure::new("changed", "The selected setup has changed."));
    }
    let edits;
    let changes = match request {
        Request::Changes(changes) => changes,
        Request::Choices(choices) => {
            edits = vec![choices.change(&before.setup)?];
            &edits
        }
        Request::Startup { entry, starts } => {
            edits = crate::preferences::set_startup(service, &before, entry, *starts)?;
            &edits
        }
    };
    change_with(&writer, &before, changes, agreed)
}

pub(crate) fn change_with(
    writer: &crate::service::Writer<'_>,
    before: &Loaded,
    changes: &[Change],
    agreed: &Agreed,
) -> Result<Outcome> {
    let service = writer.service;
    let places = &service.places;
    let active = doma_profile::local_profile(&places.profile, &places.local())?;
    if active != before.profile.root() {
        return Err(Failure::refused("The selected setup has changed."));
    }
    if doma_profile::host_of(&active).is_some()
        && changes.iter().any(|c| {
            matches!(
                c,
                Change::RenameComputer { .. } | Change::RemoveComputer { .. }
            )
        })
    {
        let [Change::RenameComputer { from, to }] = changes else {
            return Err(Failure::refused("Rename this computer separately."));
        };
        if from != &before.computer {
            return Err(Failure::refused("Only this computer can be renamed."));
        }
        check_computer_name(to)?;
        if from != to {
            service.repository()?.rename_host(to, || {
                others::secrets::open_at(places)
                    .and_then(|secrets| {
                        secrets
                            .prepare_rename(from, to)
                            .map_err(others::secrets::failure)
                    })
                    .map_err(|e| doma_history::Error::PushRefused(e.text))
            })?;
            set_local(places, "computer", Some(to))?;
            writer.reload();
            writer.loaded()?;
        }
        return Ok(Outcome::Done(Applied {
            changed: from != to,
            activation: Activation::Reboot,
            files: Vec::new(),
        }));
    }
    let mut profile = before.profile.clone();
    let mut applied = Applied {
        changed: false,
        activation: Activation::Immediate,
        files: Vec::new(),
    };
    // Before bringing a new wallpaper into assets, so it can be told apart
    // from a file that somebody had already edited there.
    let mut automatic = match agreed {
        Agreed::Window(window) => crate::automatic::begin(service, Some(window.clone())),
        _ => None,
    };
    let outside = Outside::of(service);
    let mut copies = Copies::default();
    let mut photos = Photos::default();
    // From the disk, because somebody may have edited a file a moment ago.
    let mut own = own_in(&layers::files(&places.active()), &before.computer);
    if photo::is_own(places, &before.computer) {
        own.insert(PICTURE_KEY.into());
    }
    for change in changes {
        let mut change = for_this_computer(before, &mut own, change);
        // A restart warning can name both files and folders. Older taskbars use Keep for both.
        if let Change::Keep { folder, computers } = &change
            && let Ok(path) = check_folder(folder)
            && places
                .at_home(&path)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        {
            change = Change::KeepFile {
                path,
                keep: true,
                computers: computers.clone(),
            };
        }
        if let Change::KeepFile {
            path, keep: true, ..
        } = &change
            && !crate::folders::is_file(service, &check_folder(path)?)?
        {
            return Err(Failure::refused(format!("{path} isn't a regular file.")));
        }
        if photos.take(&outside, &profile, &change)? {
            continue;
        }
        copies.bring_in(&outside, &mut change)?;
        let edited = match profile.apply(&change) {
            Ok(edited) => edited,
            Err(problems) => {
                // Somebody may have broken a file a moment ago, and it isn't the wish that is wrong.
                writer.reload();
                writer.loaded()?;
                return Err(problems.into());
            }
        };
        if edited.changed {
            applied.changed = true;
            applied.activation = applied.activation.max(edited.activation);
            for file in edited.files {
                if !applied.files.contains(&file) {
                    applied.files.push(file);
                }
            }
        }
    }
    let moved = photos.differ(places);
    if !moved.is_empty() {
        applied.changed = true;
        applied.activation = applied.activation.max(Activation::Live);
        applied.files.extend(moved);
    }
    // Whoever names a build wants that one, and not the folder that was chosen before.
    let from_folder = others::local_build(places).is_some()
        && changes
            .iter()
            .any(|change| matches!(change, Change::Set { key, .. } if key == "build"));
    // Build server can fail to follow a profile that arrives. The owner's next Apply tries again, also without a change.
    let again = |name: &str| {
        matches!(agreed, Agreed::ToAll | Agreed::Window(_))
            && changes
                .iter()
                .any(|change| matches!(change, Change::Set { key, .. } if key == name))
    };
    if !applied.changed {
        let setup = &before.setup;
        if let Some(ahead) = crate::preferences::go_ahead(service, setup, setup, again)? {
            ahead.stay();
        }
        // A program may have written the very same line before. If something above fails, nothing was said.
        remember_clicks(service, agreed, changes, setup);
        if from_folder {
            set_local(places, "build", None)?;
            service.tell(News::Status);
        }
        return Ok(Outcome::Done(applied));
    }
    // It may just have been renamed or removed.
    let computer = name_after(before, changes);
    let is_known = profile.computers().contains(&computer);
    let after = profile.setup(is_known.then_some(&*computer))?;
    if after.software.apps != before.setup.software.apps
        && places.system.exists()
        && apps::needs(places).is_none()
    {
        // Here, all apps are a part of the system.
        applied.activation = applied.activation.max(Activation::Rebuild);
    }
    if let Agreed::To(agreed) = agreed {
        let mut asks = sensitive(before, &profile, changes, &computer, &after)?;
        asks.extend(apps::at_once(places, differences(&before.setup, &after)));
        if asks.iter().any(|one| !agreed.contains(one)) {
            return Ok(Outcome::Ask(asks));
        }
    }
    let named = named_files(&before.profile, changes);
    // It may not start, so it comes before the profile.
    let ahead = crate::preferences::go_ahead(service, &before.setup, &after, again)?;
    if ahead.is_some()
        && let Agreed::Window(window) = agreed
    {
        // That can take minutes. What somebody has edited by hand meanwhile is no click.
        automatic = crate::automatic::begin(service, Some(window.clone()));
    }
    // This runs on a blocking writer thread. Hold the list lock until the new setup is visible
    // so a background refresh cannot put an older list back after the helper acknowledges it.
    let _carrying = if before.setup.keep.files != after.keep.files {
        let turn = service.carrying.blocking_lock();
        let runtime = tokio::runtime::Handle::current();
        runtime.block_on(crate::folders::send_carried(service, &after))?;
        if let Err(problem) = profile.save() {
            service.folders_changed.notify_one();
            return Err(problem.into());
        }
        Some(turn)
    } else {
        profile.save()?;
        None
    };
    if let Some(ahead) = ahead {
        ahead.stay();
    }
    copies.stay();
    photos.carry_out(&outside)?;
    let named_now = named_files(&profile, changes);
    remove_copies(&outside, named.difference(&named_now));
    if from_folder {
        set_local(places, "build", None)?;
    }
    if computer != before.computer {
        set_local(places, "computer", Some(&computer))?;
    }
    let mut after = Loaded::of(places, profile)?;
    if before.profile.root() == after.profile.root() && before.computer == after.computer {
        after.preference_target = before.preference_target;
    }
    remember_clicks(service, agreed, changes, &after.setup);
    others::profile_changed(writer, before, &after, changes);
    if let Some(click) = automatic {
        click.finish(
            service,
            &after,
            crate::service::keys_between(before, &after),
        );
    }
    writer.take(Some(Ok(after)));
    Ok(Outcome::Done(applied))
}

/// Has the guard remember which files the owner has included with a click. Whoever only edits the profile, or asks from a program that isn't a
/// window of Doma, says nothing by that.
fn remember_clicks(service: &Service, agreed: &Agreed, changes: &[Change], after: &Setup) {
    let is_click = matches!(agreed, Agreed::ToAll | Agreed::Window(_));
    let is_about_files =
        |change: &Change| matches!(change, Change::SetFile { .. } | Change::Moved { .. });
    if is_click && changes.iter().any(is_about_files) {
        let mut held = Held::now(service);
        let said = crate::held::clicks(&held, changes, after);
        held.say(service, said);
    }
}

/// What this computer is called after these changes.
fn name_after(before: &Loaded, changes: &[Change]) -> String {
    let mut name = &before.computer;
    for change in changes {
        match change {
            Change::RenameComputer { from, to } if from == name => name = to,
            _ => {}
        }
    }
    name.clone()
}

/// The sensitive settings that some changes bring to any of the owner's computers. `here` is what this one has
/// afterwards, under the name `computer`. The others get theirs with a push, and maybe without a click.
fn sensitive(
    before: &Loaded,
    after: &Profile,
    changes: &[Change],
    computer: &str,
    here: &Setup,
) -> Result<Vec<Difference>> {
    let risky = |old: &Setup, new: &Setup| {
        let mut found = differences(old, new);
        // A file that is in the home folder already does nothing new when it is included.
        found.retain(|difference| difference.sensitive && !difference.key.starts_with("files."));
        found
    };
    let computers = after.computers();
    let mut found = risky(&before.setup, here);
    let known = before.profile.computers();
    for name in computers.iter().filter(|name| **name != computer) {
        let renamed = changes.iter().find_map(|change| match change {
            Change::RenameComputer { from, to } if to == name => Some(from),
            _ => None,
        });
        let old = Some(renamed.unwrap_or(name)).filter(|name| known.contains(name));
        let old = before.profile.setup(old.map(String::as_str))?;
        for mut difference in risky(&old, &after.setup(Some(name))?) {
            // What this computer gets as well has been said.
            if found.iter().any(|known| {
                known.computers.is_empty()
                    && (&known.key, &known.text) == (&difference.key, &difference.text)
            }) {
                continue;
            }
            difference.text = format!("{} on {name}", difference.text);
            difference.computers = vec![name.clone()];
            found.push(difference);
        }
    }
    Ok(found)
}

/// One setup is for one computer, so every change that doesn't name any counts for this one. That is the only place where
/// it is decided: no program asks.
///
/// A profile can still hold several computers (docs/PROFILES.md, "One setup for one computer"). A click changes the file that
/// already holds this computer's setting, or gives it one, and the others keep theirs. What they share goes on being shared
/// if there is nothing else to say: a setting that is the same everywhere, going back to a default, and a file in the
/// repository.
///
/// `own` is what this computer has of its own at this point in a list of changes.
fn for_this_computer(before: &Loaded, own: &mut BTreeSet<String>, change: &Change) -> Change {
    let mut change = change.clone();
    let all = before.profile.computers();
    let several = all.len() > 1 && before.known().is_some();
    let only_here = Computers::Only(vec![before.computer.clone()]);
    let key = match &mut change {
        Change::Set { key, .. } | Change::Unset { key, .. } => key.clone(),
        Change::SetShortcut { shortcut, .. } => shortcut_key(&shortcut.keys),
        Change::RemoveShortcut { keys, .. } => shortcut_key(keys),
        Change::SetFile { path, .. } => format!("files.{path}"),
        Change::AddApp { computers, .. }
        | Change::RemoveApp { computers, .. }
        | Change::Keep { computers, .. }
        | Change::KeepFile { computers, .. }
        | Change::StopKeeping { computers, .. }
        | Change::LetGo { computers, .. }
        | Change::AskAgain { computers, .. } => {
            if several && *computers == Computers::All {
                *computers = only_here;
            }
            return change;
        }
        _ => return change,
    };
    let inside = |a: &str, b: &str| {
        a.strip_prefix(b)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    let has = own.iter().any(|own| inside(&key, own));
    let is_shared = match &change {
        Change::Set { .. } => Schema::current()
            .profile
            .iter()
            .any(|entry| inside(&key, &entry.key) && entry.place != Place::Anywhere),
        Change::Unset { .. } => !key.starts_with("preferences."),
        Change::SetFile { path, .. } => before.setup.files.contains_key(path),
        _ => false,
    };
    let removes = matches!(
        change,
        Change::Unset { .. }
            | Change::RemoveShortcut { .. }
            | Change::SetFile {
                include: None,
                encrypted: None,
                ..
            }
    );
    if let Change::Set { computers, .. }
    | Change::Unset { computers, .. }
    | Change::SetShortcut { computers, .. }
    | Change::RemoveShortcut { computers, .. }
    | Change::SetFile { computers, .. } = &mut change
    {
        if *computers == Computers::All && (has || several && !is_shared) {
            *computers = only_here;
        }
        if let Computers::Only(names) = computers
            && names.contains(&before.computer)
        {
            let everybody = all.iter().all(|name| names.contains(name));
            if removes || everybody {
                own.retain(|own| !inside(own, &key));
            } else {
                own.insert(key);
            }
        }
    }
    change
}

fn shortcut_key(keys: &str) -> String {
    let keys = canonical_keys(keys).unwrap_or_else(|_| keys.to_owned());
    format!("shortcut.{keys}")
}

/// Files that a change brings into the profile, such as a new wallpaper. They go away again if the change fails.
#[derive(Default)]
struct Copies(Vec<(OwnedFd, OsString)>);

impl Drop for Copies {
    fn drop(&mut self) {
        for (folder, name) in &self.0 {
            if let Err(error) = std::fs::remove_file(way(folder, name)) {
                tracing::warn!("{}: {error}", name.display());
            }
        }
    }
}

impl Copies {
    fn stay(&mut self) {
        self.0.clear();
    }

    /// Copies every file that the change names outside of the profile to `assets/`, and names the copy instead.
    fn bring_in(&mut self, outside: &Outside, change: &mut Change) -> Result<()> {
        let Change::Set { key, value, .. } = change else {
            return Ok(());
        };
        let entries = &Schema::current().profile;
        for entry in entries {
            let inside = key.strip_prefix(entry.key.as_str());
            let Some(inside) = inside else { continue };
            match (inside.strip_prefix('.'), &entry.value) {
                (None, kind) if inside.is_empty() => return self.look_in(outside, kind, value),
                (Some(name), Kind::Table { fields, .. }) => {
                    let field = fields.iter().find(|field| field.key == name);
                    if let Some(field) = field {
                        return self.look_in(outside, &field.value, value);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn look_in(&mut self, outside: &Outside, kind: &Kind, value: &mut Json) -> Result<()> {
        match (kind, value) {
            (Kind::Text { format }, Json::String(path)) if format.names_file(path) => {
                if let Some(copy) = self.copy(outside, path)? {
                    *path = copy;
                }
                Ok(())
            }
            (Kind::List { of, .. }, Json::Array(items)) => items
                .iter_mut()
                .try_for_each(|item| self.look_in(outside, of, item)),
            (Kind::Table { fields, .. }, Json::Object(table)) => {
                fields.iter().try_for_each(|field| {
                    let value = table.get_mut(&field.key);
                    value.map_or(Ok(()), |value| self.look_in(outside, &field.value, value))
                })
            }
            _ => Ok(()),
        }
    }

    /// The path in the profile that this file has from now on. `None` if it is a path in the profile already.
    fn copy(&mut self, outside: &Outside, path: &str) -> Result<Option<String>> {
        let places = outside.places();
        let from = match path {
            _ if path.starts_with("~/") => places.at_home(path),
            _ if path.starts_with('/') => PathBuf::from(path),
            _ => return Ok(None),
        };
        if let Ok(inside) = from.strip_prefix(places.active())
            && let Some(inside) = inside.to_str()
        {
            return Ok(Some(inside.to_owned()));
        }
        let bytes = outside.read(&from, path)?;
        let name = from
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.chars().any(char::is_control))
            .ok_or_else(|| {
                Failure::refused(format!(
                    "The name of \"{}\" can't be written into a profile. Give the file another name.",
                    path.escape_debug()
                ))
            })?;
        // Held open until all is written: any program can put a link in its place.
        let folder = outside.assets()?;
        let (stem, ending) = match name.rsplit_once('.') {
            Some((stem, ending)) if !stem.is_empty() => (stem, format!(".{ending}")),
            _ => (name, String::new()),
        };
        let mut number = 1;
        loop {
            let name = match number {
                1 => name.to_owned(),
                _ => format!("{stem}-{number}{ending}"),
            };
            let place = way(&folder, name.as_ref());
            let there = open(&place).and_then(|mut file| {
                let mut there = Vec::new();
                file.read_to_end(&mut there).map(|_| there)
            });
            match there {
                Ok(there) if there == bytes => return Ok(Some(format!("assets/{name}"))),
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && self.write(&folder, &name, &bytes)? =>
                {
                    return Ok(Some(format!("assets/{name}")));
                }
                // Something else has this name.
                _ => {}
            }
            number += 1;
        }
    }

    /// Returns false if something has this name by now.
    fn write(&mut self, folder: &OwnedFd, name: &str, bytes: &[u8]) -> Result<bool> {
        use std::os::unix::fs::PermissionsExt;
        let held = folder.try_clone().map_err(Failure::io(name))?;
        let place = &way(folder, name.as_ref());
        let mut file = tempfile::Builder::new()
            .prefix(".doma-")
            .permissions(std::fs::Permissions::from_mode(0o644))
            .tempfile_in(way(folder, "".as_ref()))
            .map_err(Failure::io(name))?;
        file.write_all(bytes)
            .and_then(|()| file.as_file().sync_all())
            .map_err(Failure::io(place))?;
        // Some file systems have no room for notes. The copy then stays when it isn't needed any more.
        let _ = rustix::fs::fsetxattr(file.as_file(), COPY, b"1", rustix::fs::XattrFlags::empty());
        match file.persist_noclobber(place) {
            Ok(_) => {
                self.0.push((held, name.into()));
                Ok(true)
            }
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(Failure::io(place)(error.error)),
        }
    }
}

/// Doma notes on a copy that it made it, so that it never takes away what the owner put there.
const COPY: &str = "user.doma.copy";

/// The files that settings of any computer name, if one of the changes can be about them.
fn named_files(profile: &Profile, changes: &[Change]) -> BTreeSet<String> {
    let about_files = |change: &Change| match change {
        Change::Set { key, .. } | Change::Unset { key, .. } => {
            let about = ["appearance.wallpaper", "network.certificates", "sounds."];
            about.iter().any(|about| key.starts_with(about))
        }
        _ => false,
    };
    if !changes.iter().any(about_files) {
        return BTreeSet::new();
    }
    let computers = profile.computers();
    let all = computers.iter().map(|name| Some(name.as_str()));
    all.chain([None])
        .flat_map(|computer| profile.assets(computer))
        .collect()
}

/// Takes copies away that no setting names any more, such as the photo that was the wallpaper until now. The owner still
/// has the original, and History has every copy that was committed.
fn remove_copies<'a>(outside: &Outside, paths: impl Iterator<Item = &'a String>) {
    for path in paths {
        let path = Path::new(path);
        let (Some(above), Some(name)) = (path.parent(), path.file_name()) else {
            continue;
        };
        let Ok(folder) = outside.folder(above) else {
            continue;
        };
        let path = way(&folder, name);
        let mut note = [0; 1];
        if rustix::fs::lgetxattr(&path, COPY, &mut note).is_err() {
            continue;
        }
        if let Err(error) = std::fs::remove_file(&path) {
            tracing::warn!("{}: {error}", path.display());
        }
    }
}

/// Files outside of the profile that a change names, such as a photo for the wallpaper. What is copied from there lies open in the profile, and any
/// program can ask for a change. So a protected file isn't read, whoever asks: the owner can give away a copy in Explorer.
pub struct Outside<'a> {
    service: &'a Service,
    /// Only asked for once a change names a file.
    held: std::cell::OnceCell<Held>,
}

impl<'a> Outside<'a> {
    pub fn of(service: &'a Service) -> Outside<'a> {
        Outside {
            service,
            held: std::cell::OnceCell::new(),
        }
    }

    pub fn places(&self) -> &'a Places {
        &self.service.places
    }

    fn closed(&self) -> &Closed {
        let held = self.held.get_or_init(|| Held::now(self.service));
        &held.closed
    }

    pub fn read(&self, path: &Path, named: &str) -> Result<Vec<u8>> {
        read_file(path, named, self.closed())
    }

    /// The other side: a folder of the profile to write into.
    pub fn folder(&self, below: &Path) -> Result<OwnedFd> {
        let profile = self.places().active();
        folder_in(&profile, below, self.closed()).map_err(Failure::io(profile.join(below)))
    }

    fn assets(&self) -> Result<OwnedFd> {
        self.folder(Path::new("assets"))
    }
}

/// Reads an ordinary file that the owner chose, through a link if it is one.
fn read_file(path: &Path, named: &str, closed: &Closed) -> Result<Vec<u8>> {
    use std::os::unix::fs::OpenOptionsExt;
    let shown = named.escape_debug();
    let open = std::fs::File::options()
        .read(true)
        // A pipe would never open otherwise.
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path);
    let mut file = match open {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(Failure::not_found(format!("{shown} doesn't exist.")));
        }
        Err(error) => return Err(Failure::failed(format!("{shown}: {error}"))),
    };
    if !file.metadata().map_err(Failure::io(path))?.is_file() {
        return Err(Failure::refused(format!("{shown} isn't an ordinary file.")));
    }
    // Only now is it sure which file this is.
    if closed.opened(&file).map_err(Failure::io(path))?.is_some() {
        return Err(Failure::refused(format!(
            "{shown} is protected, and every program could open the copy in your profile. Copy it to another folder in Explorer first."
        )));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(Failure::io(path))?;
    Ok(bytes)
}

// Which computer has what.

/// The settings in which this computer differs from the others: those for which it has a value of its own, and the
/// shortcuts that were removed only here. Unsetting one for this computer makes it the same again.
pub fn own(loaded: &Loaded) -> Vec<String> {
    if loaded.profile.computers().len() < 2 {
        return Vec::new();
    }
    let mut own = own_in(&loaded.files, &loaded.computer);
    own.extend(loaded.own_photo.then(|| PICTURE_KEY.to_owned()));
    let left_out = loaded.profile.left_out(&loaded.computer);
    own.extend(left_out.iter().map(|keys| shortcut_key(keys)));
    own.into_iter().collect()
}

/// The dotted keys of everything that is in a computer's own files, except for what always belongs to one computer.
pub(crate) fn of_this_computer(service: &Service, loaded: &Loaded) -> BTreeSet<String> {
    own_in(&layers::files(&service.places.active()), &loaded.computer)
}

fn own_in(files: &[Layered], computer: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let files = files
        .iter()
        .filter(|file| !file.hardware && file.computer.as_deref() == Some(computer));
    for file in files {
        let Some(text) = file.value() else { continue };
        for entry in &Schema::current().profile {
            if entry.scope == Scope::Host || ["schema", "name", "build"].contains(&&*entry.key) {
                continue;
            }
            let value = entry
                .key
                .split('.')
                .try_fold(&text, |value, name| value.get(name));
            let Some(value) = value else { continue };
            match (&entry.value, value) {
                (Kind::List { of, identity, .. }, Json::Array(items)) => {
                    for item in items {
                        let id = identity
                            .as_ref()
                            .map_or(item, |field| &item[field.as_str()]);
                        keys.insert(format!("{}.{}", entry.key, item_name(of, id)));
                    }
                }
                (Kind::Map { .. }, Json::Object(items)) => {
                    keys.extend(items.keys().map(|item| format!("{}.{item}", entry.key)));
                }
                _ => {
                    keys.insert(entry.key.clone());
                }
            }
        }
    }
    keys
}

/// An item of a list as it is in a dotted key.
fn item_name(kind: &Kind, id: &Json) -> String {
    let text = match id {
        Json::String(text) => text.clone(),
        // Something to start at sign-in has a name in one of two fields.
        Json::Object(fields) => {
            let named = fields.values().find_map(Json::as_str);
            named.unwrap_or_default().to_owned()
        }
        other => other.to_string(),
    };
    match kind {
        Kind::Text {
            format: Format::Folder | Format::RegularFile,
        } => check_folder(&text).unwrap_or(text),
        Kind::Table { fields, .. }
            if fields.iter().any(|field| {
                matches!(
                    field.value,
                    Kind::Text {
                        format: Format::Keys
                    }
                )
            }) =>
        {
            canonical_keys(&text).unwrap_or(text)
        }
        _ => text,
    }
}

/// Which computers have which app.
pub fn apps(loaded: &Loaded) -> Result<BTreeMap<String, Vec<String>>> {
    let mut apps: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let computers = loaded.profile.computers();
    if computers.is_empty() {
        for app in &loaded.setup.software.apps {
            apps.insert(app.clone(), vec![loaded.computer.clone()]);
        }
    }
    for computer in computers {
        for app in loaded.profile.setup(Some(&computer))?.software.apps {
            apps.entry(app).or_default().push(computer.clone());
        }
    }
    Ok(apps)
}

/// The computers in the profile, and what is different on each.
pub fn computers(service: &Service) -> Result<Vec<Computer>> {
    let loaded = service.loaded()?;
    let names = loaded.profile.computers();
    if names.is_empty() {
        return Ok(vec![Computer {
            name: loaded.computer.clone(),
            this: true,
            ..Computer::default()
        }]);
    }
    let seen = last_seen(service);
    let everywhere = apps(&loaded)?;
    let several = names.len() > 1;
    names
        .into_iter()
        .map(|name| {
            let hardware = loaded.profile.hardware(&name).ok();
            let mut different = Vec::new();
            if several {
                let shown = hardware.iter().flat_map(|hardware| &hardware.displays);
                match shown.filter(|display| display.on).count() {
                    0 | 1 => {}
                    2 => different.push("Two displays".into()),
                    many => different.push(format!("{many} displays")),
                }
                different.extend(differences_on(&loaded, &name, &everywhere));
            }
            Ok(Computer {
                this: name == loaded.computer,
                laptop: hardware.as_ref().is_some_and(has_built_in_display),
                about: String::new(),
                seen: seen.get(&name).cloned(),
                different,
                name,
            })
        })
        .collect()
}

/// What a computer's own files say, in words.
fn differences_on(
    loaded: &Loaded,
    name: &str,
    everywhere: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let own = own_in(&loaded.files, name);
    let (Ok(common), Ok(here)) = (loaded.profile.setup(None), loaded.profile.setup(Some(name)))
    else {
        return Vec::new();
    };
    let mut said: Vec<String> = Vec::new();
    for difference in differences(&common, &here) {
        if !own
            .iter()
            .any(|key| *key == difference.key || difference.key.starts_with(&**key))
        {
            continue;
        }
        let app = difference.key.strip_prefix("software.apps.");
        said.push(match app.map(|app| (app, everywhere.get(app))) {
            Some((app, Some(on))) if on.len() == 1 => {
                format!("{} is only here", app_title(app))
            }
            _ => difference.text,
        });
    }
    said
}

/// Laptops have a display with a connector of this kind, which never has another name.
fn has_built_in_display(hardware: &Hardware) -> bool {
    let names = ["eDP", "LVDS", "DSI"];
    hardware
        .displays
        .iter()
        .any(|display| names.iter().any(|name| display.name.contains(name)))
}

/// When each computer made its last version, as far as this repository knows.
fn last_seen(service: &Service) -> BTreeMap<String, String> {
    let versions = || -> Result<Vec<doma_bus::types::Version>> {
        if !service.places.profile.join(".git").exists() {
            return Ok(Vec::new());
        }
        Ok(service.repository()?.versions(0)?)
    };
    let mut seen = BTreeMap::new();
    for version in versions().unwrap_or_default() {
        // The newest comes first.
        seen.entry(version.computer).or_insert(version.time);
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bound_setup_can_be_changed_or_renamed() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let places = Places {
            home: root.into(),
            profile: root.join("checkout"),
            state: root.join("state"),
            system: root.join("system"),
            about: root.join("about"),
            greeter: root.join("greeter"),
            firefox: None,
            programs: root.join("bin"),
            apps: root.join("apps"),
            profiles: root.join("profiles"),
            firmware: root.join("firmware"),
        };
        let (service, _) = Service::new(places);
        let places = &service.places;
        create(&service, "A", "laptop").unwrap();
        let folder = places.profile.join("hosts/laptop");
        let other = places.profile.join("hosts/desktop");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("doma.toml"), "not even TOML").unwrap();
        assert_eq!(places.active(), folder);
        assert!(!places.profile.join("doma.toml").exists());
        let set = Change::Set {
            key: "changes.auto-push".into(),
            value: false.into(),
            computers: Computers::All,
        };
        change(&service, std::slice::from_ref(&set), &Agreed::ToAll).unwrap();
        assert!(!service.loaded().unwrap().setup.changes.auto_push);
        let repo = service.repository().unwrap();
        let recovery = doma_secrets::RecoveryKey::generate();
        let original = others::secrets::open_at(places).unwrap();
        original.set_up("laptop", &recovery).unwrap();
        repo.commit("One change", &[]).unwrap();
        let rename = Change::RenameComputer {
            from: "laptop".into(),
            to: "travel".into(),
        };
        change(&service, &[rename], &Agreed::ToAll).unwrap();
        assert_eq!(places.active(), places.profile.join("hosts/travel"));
        assert_eq!(
            std::fs::read_to_string(other.join("doma.toml")).unwrap(),
            "not even TOML"
        );
        assert!(
            service
                .repository()
                .unwrap()
                .uncommitted()
                .unwrap()
                .is_empty()
        );
        let new_key = root.join("replacement-key");
        let mut replacement = doma_secrets::Secrets::open(&places.active(), &new_key).unwrap();
        replacement.recover("travel", &recovery).unwrap();
        assert_eq!(replacement.computers().unwrap(), ["travel"]);
        replacement
            .encrypt_password("after", b"new password", &doma_secrets::For::All)
            .unwrap();
        let retired = others::secrets::open_at(places).unwrap();
        assert!(retired.read_password("after").is_err());
        let another = doma_profile::new_installation().unwrap();
        std::fs::write(places.active().join("installation"), another).unwrap();
        assert!(service.repository().is_err());
        assert!(change(&service, &[set], &Agreed::ToAll).is_err());
    }

    #[test]
    fn a_computers_own_settings_by_their_keys() {
        let folder = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = folder.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("doma.toml", "schema = 1\nname = \"A\"\nbuild = \"1.0\"\n");
        write(
            "hosts/desktop/doma.toml",
            r#"
[changes]
automatic = true

[night-light]
on = true

[software]
apps = ["blender"]

[keep]
folders = ["~/Films/"]

[[shortcut]]
keys = "super + b"
open = "blender"

[[startup]]
run = "foot"

[files]
"~/a.txt" = { include = true }
"#,
        );
        write(
            "hosts/thinkpad/hardware.toml",
            "platform = \"x86_64-linux\"\n",
        );
        Profile::load(folder.path(), None).unwrap();
        let files = layers::files(folder.path());
        let own: Vec<String> = own_in(&files, "desktop").into_iter().collect();
        assert_eq!(
            own,
            [
                "files.~/a.txt",
                "keep.folders.~/Films",
                "night-light.on",
                "shortcut.Super+B",
                "software.apps.blender",
                "startup.foot",
            ]
        );
        assert!(own_in(&files, "thinkpad").is_empty());
    }
}
