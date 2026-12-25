//! **Use on This Machine** (docs/SHARING.md): the author's setup becomes the owner's, and everything that belongs to the
//! owner stays. It arrives in their profile as one change that they can commit or undo.
//!
//! What is written here is worked out from the frozen snapshot, never from where it came from. Afterwards, the profile
//! leads to the same desktop as the one that was reviewed: [`same_desktop`] proves it.

use super::open::{chosen_setup, get, is_the_authors};
use super::place::{Content, Home, Placed, same_bytes};
use super::{Here, Work, short};
use crate::places::{Places, set_local, write_whole};
use crate::{Failure, Result};
use doma_profile::{Change, Computers, Format, Kind, Place, Profile, Schema, Setup, file_rule};
use doma_snapshot::{Along, Snapshot};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};

const LOCK: &str = "flake.lock";

/// What happened to the files that came along, for the job's result.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Used {
    /// Files of the profile that changed, relative to its folder.
    #[serde(skip)]
    pub files: Vec<String>,
    /// Files that are in the home folder now, by the name they have there.
    pub new_files: Vec<String>,
    /// Those of them that got a name of their own, because the owner has another file at their place.
    pub renamed: Vec<String>,
    /// Files that have no place here, because a link is in the way.
    pub left_out: Vec<String>,
    /// What was at these places of the profile before.
    #[serde(skip)]
    before: Then,
}

impl Used {
    /// Puts the profile back as it was. The files in the home folder stay, because nobody can tell any more whether
    /// something was done with them.
    pub fn take_back(&self, profile: &Path) -> Result<()> {
        put_back(profile, &self.before)
    }
}

/// Files of the profile as they were before, by their paths in it. `None` for one that wasn't there.
type Then = Vec<(String, Option<Vec<u8>>)>;

fn put_back(profile: &Path, before: &Then) -> Result<()> {
    for (path, bytes) in before {
        let path = profile.join(path);
        match bytes {
            Some(bytes) => write(&path, bytes)?,
            None => match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(Failure::io(&path)(error));
                }
                _ => {}
            },
        }
    }
    Ok(())
}

/// `taking-over.json`, while somebody else's setup is written into the profile.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Note {
    before: Then,
    /// The Doma build in a folder on this computer that was used until then.
    build: Option<String>,
}

fn note(places: &Places) -> PathBuf {
    places.state.join("taking-over.json")
}

/// The setup is the owner's now, or everything is as it was before.
pub fn is_done(places: &Places) {
    if let Err(error) = std::fs::remove_file(note(places))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!("{}: {error}", note(places).display());
    }
}

/// Puts the profile back as it was if a program was killed while it took over a setup. Returns whether it was. The caller
/// holds the writer.
pub fn take_back_interrupted(places: &Places) -> Result<bool> {
    let path = note(places);
    let text = match std::fs::read(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(Failure::io(&path)(error)),
    };
    let Ok(note) = serde_json::from_slice::<Note>(&text) else {
        // It is written in one piece, so this isn't one of Doma's.
        is_done(places);
        return Ok(false);
    };
    tracing::warn!("Doma was interrupted while it took over a setup. Your own is back.");
    put_back(&places.profile, &note.before)?;
    set_local(places, "build", note.build.as_deref())?;
    is_done(places);
    Ok(true)
}

/// Puts the setup of a snapshot into the owner's profile, for these computers. Writes assets, the locked versions and
/// the files that came along. Nothing is built or committed.
///
/// The caller holds the writer. If this fails, the profile on the disk is what it was. If it works, a note about what
/// was there stays on the disk until the caller says that [it is done](is_done): if the program is killed before that,
/// [`take_back_interrupted`] puts everything back, so that no profile is ever half the owner's and half the author's.
pub fn use_here(
    here: Here,
    profile: &mut Profile,
    snapshot: &Snapshot,
    computers: &[String],
    work: &dyn Work,
) -> Result<Used> {
    let who = Who::of(profile, here.computer, computers)?;
    let before = setups(profile)?;
    let theirs = chosen_setup(snapshot)?;
    let assets = Assets::plan(here, snapshot)?;
    let theirs_json = assets.renamed(&theirs)?;

    work.say("Copying what the setup needs", None);
    let mut undo = Undo::new(here.places);
    let profile_folder = &here.places.profile;
    let mut touched: Vec<String> = assets.new.iter().map(|(_, to)| to.clone()).collect();
    undo.expect(&touched)?;
    assets.copy(profile_folder, snapshot)?;
    let mut edited = profile.clone();
    let mut files = Vec::new();
    for change in changes(&before, &theirs_json, &theirs, &who)? {
        files.extend(edited.apply(&change)?.files);
    }
    check(&edited, &before, &theirs_json, &who)?;
    if work.is_cancelled() {
        return Err(Failure::cancelled());
    }

    work.say("Copying the files that came along", None);
    let mut used = Used::default();
    let label = format!("from {}", theirs.name);
    let along = snapshot.along()?;
    let rules = if who.here {
        in_home(here, &along, &theirs, &label, &mut used)?
    } else {
        let (files, rules) = for_others(here, &along, &theirs, &who, &mut used);
        touched.extend(files.iter().map(|(_, to)| to.clone()));
        undo.expect(&touched)?;
        for (from, to) in &files {
            add(from, &profile_folder.join(to))?;
        }
        rules
    };
    for (path, include) in rules {
        let change = Change::SetFile {
            path,
            include: Some(include),
            encrypted: None,
            computers: who.these(),
        };
        files.extend(edited.apply(&change)?.files);
    }

    files.push(LOCK.into());
    files.sort();
    files.dedup();
    undo.expect(&files)?;
    replace(&profile_folder.join(LOCK), &snapshot.folder.join(LOCK))?;
    edited.save()?;
    used.before = undo.keep();
    files.extend(assets.new.iter().map(|(_, to)| to.clone()));
    used.files = files;
    *profile = edited;
    Ok(used)
}

/// Whether two snapshots are the same desktop, whoever uses it. If not, something changed since the owner looked.
pub fn same_desktop(reviewed: &Snapshot, now: &Snapshot) -> Result<()> {
    // If the owner opened it with another Doma build, their profile names that one now.
    let chosen = Snapshot {
        setup: chosen_setup(reviewed)?,
        ..reviewed.clone()
    };
    if chosen.desktop_key()? == now.desktop_key()? {
        return Ok(());
    }
    Err(Failure::new(
        "changed",
        format!(
            "This wouldn't be the desktop you looked at, so nothing was activated. Undo the change and open {} again.",
            reviewed.source
        ),
    ))
}

/// Whose setup changes.
struct Who {
    all: Vec<String>,
    chosen: Vec<String>,
    /// This computer is among them.
    here: bool,
}

impl Who {
    fn of(profile: &Profile, computer: &str, chosen: &[String]) -> Result<Who> {
        let all = profile.computers();
        let mut chosen: Vec<String> = match chosen {
            // Nobody asks which one if there is only one.
            [] if all.len() < 2 => vec![computer.to_owned()],
            [] => {
                return Err(Failure::new(
                    "choose-computer",
                    format!(
                        "Choose which of your computers get this setup: {}.",
                        all.join(", ")
                    ),
                ));
            }
            chosen => chosen.to_vec(),
        };
        chosen.sort();
        chosen.dedup();
        let known = |name: &String| all.contains(name) || (all.is_empty() && name == computer);
        if let Some(unknown) = chosen.iter().find(|name| !known(name)) {
            return Err(Failure::new(
                "unknown-computer",
                format!("There is no computer \"{unknown}\" in your profile."),
            ));
        }
        let here = chosen.iter().any(|name| name == computer);
        Ok(Who { all, chosen, here })
    }

    fn everybody(&self) -> bool {
        self.all.iter().all(|name| self.chosen.contains(name))
    }

    /// For a change that also takes back what one of these computers has of its own.
    fn these(&self) -> Computers {
        match self.all.is_empty() {
            true => Computers::All,
            false => Computers::Only(self.chosen.clone()),
        }
    }

    fn others(&self) -> impl Iterator<Item = &String> {
        self.all.iter().filter(|name| !self.chosen.contains(name))
    }
}

/// What each computer has now, and what they have in common, as JSON.
struct Before {
    common: Value,
    each: BTreeMap<String, Value>,
}

fn json(setup: &Setup) -> Result<Value> {
    serde_json::to_value(setup)
        .map_err(|error| Failure::failed(format!("Doma can't write down the setup: {error}.")))
}

fn setups(profile: &Profile) -> Result<Before> {
    let each = profile.computers().into_iter().map(|name| {
        let setup = json(&profile.setup(Some(&name))?)?;
        Ok((name, setup))
    });
    Ok(Before {
        common: json(&profile.setup(None)?)?,
        each: each.collect::<Result<_>>()?,
    })
}

/// The changes that make the chosen computers have the author's setup, and leave the others as they are.
fn changes(before: &Before, theirs: &Value, setup: &Setup, who: &Who) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    let mine = |name: &String| before.each.get(name).unwrap_or(&before.common);
    for entry in Schema::current()
        .profile
        .iter()
        .filter(|e| is_the_authors(e))
    {
        let key = entry.key.clone();
        let wanted = get(theirs, &key);
        if who
            .chosen
            .iter()
            .all(|name| get(mine(name), &key) == wanted)
        {
            continue;
        }
        let set = |value: &Value, computers| Change::Set {
            key: key.clone(),
            value: value.clone(),
            computers,
        };
        let unset = |computers| Change::Unset {
            key: key.clone(),
            computers,
        };
        if entry.place != Place::Anywhere {
            // The build and the name are the same for all computers of a profile.
            changes.extend(wanted.map(|value| set(value, Computers::All)));
            continue;
        }
        let is_list = matches!(entry.value, Kind::List { .. } | Kind::Map { .. });
        let is_empty = |value: &Value| value.as_array().is_some_and(Vec::is_empty);
        let normal = match wanted {
            None => true,
            Some(value) => Some(value) == entry.default.as_ref() || (is_list && is_empty(value)),
        };
        match wanted {
            // Nothing has to be written down for what every Doma has.
            _ if who.everybody() && normal => changes.push(unset(who.these())),
            Some(value) if who.everybody() || is_list => changes.push(set(value, who.these())),
            Some(value) if get(&before.common, &key) == Some(value) => {
                changes.push(unset(who.these()));
            }
            Some(value) => changes.push(set(value, who.these())),
            None => {
                // Nothing is subtracted in a profile. So what they have in common moves to those that keep it.
                for other in who.others() {
                    if let Some(value) = get(mine(other), &key) {
                        changes.push(set(value, Computers::Only(vec![other.clone()])));
                    }
                }
                changes.push(unset(Computers::All));
                changes.push(unset(who.these()));
            }
        }
    }
    changes.extend(setup.keep.folders.iter().map(|folder| Change::Keep {
        folder: folder.clone(),
        computers: who.these(),
    }));
    Ok(changes)
}

/// Proves that the edited profile says what it should, before any of it is written.
fn check(edited: &Profile, before: &Before, theirs: &Value, who: &Who) -> Result<()> {
    let after = setups(edited)?;
    let wrong = |key: &str, name: &str| {
        Failure::failed(format!(
            "Doma couldn't take over {key} for {name}, so it changed nothing."
        ))
    };
    let after_all = |name: &String| after.each.get(name).unwrap_or(&after.common);
    for entry in &Schema::current().profile {
        let key = &entry.key;
        for name in &who.chosen {
            let now = get(after_all(name), key);
            let fine = if is_the_authors(entry) {
                same(now, get(theirs, key))
            } else if key == "keep.folders" {
                // Nothing the owner keeps gets lost.
                let list = |value: Option<&Value>| -> Vec<Value> {
                    value.and_then(Value::as_array).cloned().unwrap_or_default()
                };
                let now = list(now);
                let old = before.each.get(name).unwrap_or(&before.common);
                list(get(old, key))
                    .iter()
                    .all(|folder| now.contains(folder))
            } else {
                now == get(before.each.get(name).unwrap_or(&before.common), key)
            };
            if !fine {
                return Err(wrong(key, name));
            }
        }
        for name in who.others() {
            let old = before.each.get(name).and_then(|setup| get(setup, key));
            let shared = entry.place != Place::Anywhere;
            if !shared && !same(get(after_all(name), key), old) {
                return Err(wrong(key, name));
            }
        }
    }
    Ok(())
}

/// Two values, where the order of a list only counts if it means something. An empty list is the same as none.
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    let list =
        |value: Option<&Value>| value.map_or(Some(Vec::new()), |value| value.as_array().cloned());
    match (list(a), list(b)) {
        (Some(a), Some(b)) => a.len() == b.len() && a.iter().all(|item| b.contains(item)),
        _ => a == b,
    }
}

/// The files that settings name, such as the wallpaper.
pub(super) struct Assets {
    /// Where each one is in the snapshot, and where it goes in the profile.
    places: BTreeMap<String, String>,
    /// The ones that aren't there yet.
    new: Vec<(String, String)>,
}

impl Assets {
    /// Finds a place for each. One that the owner's setup names already stays where it is.
    pub fn plan(here: Here, snapshot: &Snapshot) -> Result<Assets> {
        let profile = &here.places.profile;
        let own: Vec<String> = [None, Some(here.computer)]
            .into_iter()
            .flat_map(|computer| here.profile.map(|profile| profile.assets(computer)))
            .flatten()
            .collect();
        let mut found_at = BTreeMap::new();
        let mut new = Vec::new();
        let mut setup = json(&snapshot.setup)?;
        each_asset(&mut setup, &mut |path| {
            found_at.insert(path.clone(), String::new());
        });
        for (from, to) in &mut found_at {
            let source = snapshot.folder.join(from);
            let name = from.strip_prefix("assets/").unwrap_or(from);
            // The name of the file stays, because it is a part of what the owner has looked at. Only its folder is new
            // if there is another file at the usual place.
            let named = own
                .iter()
                .filter(|path| Path::new(path).file_name() == Path::new(name).file_name());
            let places = named.cloned().chain([
                format!("assets/{name}"),
                format!("assets/{}/{name}", short(&snapshot.id)),
            ]);
            let mut found = None;
            for place in places {
                match std::fs::symlink_metadata(profile.join(&place)) {
                    Err(_) => found = Some((place, true)),
                    Ok(there) if there.is_file() => {
                        let open = |path: PathBuf| File::open(&path).map_err(Failure::io(path));
                        let (mut a, mut b) = (open(source.clone())?, open(profile.join(&place))?);
                        if same_bytes(&mut a, &mut b).map_err(Failure::io(&place))? {
                            found = Some((place, false));
                        }
                    }
                    Ok(_) => {}
                }
                if found.is_some() {
                    break;
                }
            }
            let (place, is_new) = found.ok_or_else(|| {
                Failure::refused(format!(
                    "There is another file at assets/{}/{name} in your profile. Move it away and try again.",
                    short(&snapshot.id)
                ))
            })?;
            if is_new {
                new.push((from.clone(), place.clone()));
            }
            *to = place;
        }
        Ok(Assets {
            places: found_at,
            new,
        })
    }

    /// The author's setup with the places that its assets have in this profile.
    pub fn renamed(&self, theirs: &Setup) -> Result<Value> {
        let mut value = json(theirs)?;
        each_asset(&mut value, &mut |path| {
            if let Some(place) = self.places.get(path) {
                path.clone_from(place);
            }
        });
        Ok(value)
    }

    fn copy(&self, profile: &Path, snapshot: &Snapshot) -> Result<()> {
        for (from, to) in &self.new {
            add(&snapshot.folder.join(from), &profile.join(to))?;
        }
        Ok(())
    }
}

/// Calls `found` for every path of an asset in a setup.
fn each_asset(setup: &mut Value, found: &mut dyn FnMut(&mut String)) {
    fn inside(kind: &Kind, value: &mut Value, found: &mut dyn FnMut(&mut String)) {
        match (kind, value) {
            (
                Kind::Text {
                    format: Format::Asset,
                },
                Value::String(path),
            ) => found(path),
            (Kind::List { of, .. }, Value::Array(items)) => {
                items.iter_mut().for_each(|item| inside(of, item, found));
            }
            (Kind::Map { of, .. }, Value::Object(items)) => {
                items.values_mut().for_each(|item| inside(of, item, found));
            }
            (Kind::Table { fields, .. }, Value::Object(table)) => {
                for field in fields {
                    if let Some(value) = table.get_mut(&field.key) {
                        inside(&field.value, value, found);
                    }
                }
            }
            _ => {}
        }
    }
    for entry in &Schema::current().profile {
        let mut value = Some(&mut *setup);
        for key in entry.key.split('.') {
            value = value.and_then(|value| value.get_mut(key));
        }
        if let Some(value) = value {
            inside(&entry.value, value, found);
        }
    }
}

/// What was in the repository before this wrote to it. Everything goes back to that unless it ends well.
struct Undo<'a> {
    places: &'a Places,
    before: Then,
    build: Option<String>,
}

impl<'a> Undo<'a> {
    fn new(places: &'a Places) -> Undo<'a> {
        Undo {
            places,
            before: Then::new(),
            build: super::local_build(places),
        }
    }

    /// These files are about to change. Afterwards, what is there now is safe, whatever happens to this program.
    fn expect(&mut self, paths: &[String]) -> Result<()> {
        for path in paths {
            if !self.before.iter().any(|(known, _)| known == path) {
                let now = content(&self.places.profile.join(path))?;
                self.before.push((path.clone(), now));
            }
        }
        let text = serde_json::to_vec(&Note {
            before: self.before.clone(),
            build: self.build.clone(),
        })?;
        write_whole(&note(self.places), &text)
    }

    fn keep(mut self) -> Then {
        std::mem::take(&mut self.before)
    }
}

impl Drop for Undo<'_> {
    fn drop(&mut self) {
        if self.before.is_empty() {
            return;
        }
        match put_back(&self.places.profile, &self.before) {
            Ok(()) => is_done(self.places),
            // The note stays, so whoever writes to the profile next tries again.
            Err(failure) => tracing::error!("The profile isn't back as it was yet: {failure}"),
        }
    }
}

/// Copies a file to a place where nothing is.
fn add(from: &Path, to: &Path) -> Result<()> {
    let folder = to.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(folder).map_err(Failure::io(folder))?;
    let source = File::open(from).map_err(Failure::io(from))?;
    let file = tempfile::Builder::new()
        .prefix(".doma-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))
        .tempfile_in(folder)
        .map_err(Failure::io(folder))?;
    super::place::copy(source, file.as_file()).map_err(Failure::io(to))?;
    file.as_file().sync_all().map_err(Failure::io(to))?;
    file.persist_noclobber(to)
        .map_err(|error| Failure::io(to)(error.error))?;
    Ok(())
}

/// Makes `to` the same as `from`, which can also mean that it goes away.
pub(super) fn replace(to: &Path, from: &Path) -> Result<()> {
    let (old, new) = (content(to)?, content(from)?);
    match new {
        _ if old == new => Ok(()),
        Some(new) => write(to, &new),
        None => std::fs::remove_file(to).map_err(Failure::io(to)),
    }
}

/// The bytes of a file, or `None` if there is none.
fn content(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Failure::io(path)(error)),
    }
}

/// Replaces a file of the repository in one step.
pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut file = tempfile::Builder::new()
        .prefix(".doma-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))
        .tempfile_in(folder)
        .map_err(Failure::io(folder))?;
    file.write_all(bytes).map_err(Failure::io(path))?;
    file.as_file().sync_all().map_err(Failure::io(path))?;
    file.persist(path)
        .map_err(|error| Failure::io(path)(error.error))?;
    Ok(())
}

/// Entries for `[files]`: a path, and whether it is included.
type Rules = Vec<(String, bool)>;

/// Puts the files that came along into the home folder and says which entries they need.
fn in_home(
    here: Here,
    along: &[Along],
    theirs: &Setup,
    label: &str,
    used: &mut Used,
) -> Result<Rules> {
    let home = Home::open(&here.places.home)?;
    // A folder of the owner's never becomes included as a whole, or files would be shared that they never chose.
    let mut whole = BTreeMap::new();
    for (path, rule) in &theirs.files {
        if rule.include && !rule.encrypted {
            whole.insert(path.clone(), !home.has(path));
        }
    }
    let mut rules = Rules::new();
    for file in along {
        let content = match &file.link {
            Some(target) => Content::Link(target),
            None => Content::File(&file.file),
        };
        let placed = home.put(&file.path, content, label)?;
        let now = match placed {
            Placed::Same => continue,
            Placed::InTheWay => {
                used.left_out.push(file.path.clone());
                continue;
            }
            Placed::There => file.path.clone(),
            Placed::Beside(path) => {
                used.renamed.push(path.clone());
                path
            }
        };
        let entry = file_rule(&theirs.files, &file.path).map(|(entry, _)| entry);
        let by_entry =
            now == file.path && entry.as_ref().is_some_and(|e| whole.get(e) == Some(&true));
        if !by_entry && needs_entry(here.setup, &now) {
            rules.push((now.clone(), true));
        }
        used.new_files.push(now);
    }
    for (entry, is_new) in &whole {
        if *is_new && home.has(entry) && needs_entry(here.setup, entry) {
            rules.push((entry.clone(), true));
        }
    }
    // What the author left out of such a folder stays out. Files made there later could have that name.
    for (path, rule) in &theirs.files {
        let above = file_rule(&theirs.files, parent(path)).map(|(entry, _)| entry);
        let inside_new = above.is_some_and(|entry| whole.get(&entry) == Some(&true));
        if !rule.include && inside_new {
            rules.push((path.clone(), false));
        }
    }
    rules.sort();
    Ok(rules)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("~", |(folder, _)| folder)
}

/// Whether the owner's own entries leave this path out of the repository.
fn needs_entry(mine: &Setup, path: &str) -> bool {
    !file_rule(&mine.files, path).is_some_and(|(_, rule)| rule.include)
}

/// For computers that will get the files that came along with their next **Get changes**: which file goes where in the
/// repository, and the entries for them.
fn for_others(
    here: Here,
    along: &[Along],
    theirs: &Setup,
    who: &Who,
    used: &mut Used,
) -> (Vec<(PathBuf, String)>, Rules) {
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    for file in along {
        let below = file.path.strip_prefix("~/").unwrap_or(&file.path);
        for name in &who.chosen {
            let to = format!("hosts/{name}/home/{below}");
            // Links would have to be made here, and nobody could see what they lead to on the other computer.
            let is_free = std::fs::symlink_metadata(here.places.profile.join(&to)).is_err();
            if file.link.is_none() && is_free {
                files.push((file.file.clone(), to));
            } else if !used.left_out.contains(&file.path) {
                used.left_out.push(file.path.clone());
            }
        }
    }
    let taken = |path: &&String| !used.left_out.contains(path);
    let rules = theirs
        .files
        .iter()
        .filter(|(path, rule)| !rule.encrypted && taken(path));
    let rules = rules
        .map(|(path, rule)| (path.clone(), rule.include))
        .collect();
    (files, rules)
}
