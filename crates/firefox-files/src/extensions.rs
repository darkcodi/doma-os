//! Extensions, themes, dictionaries and language packs: `extensions.json` (`schemaVersion` 37), `extension-preferences.json` for private windows
//! and `extension-settings.json` for shortcuts and for what an extension controls (`controls.rs`).
//!
//! - Only what is in the profile itself counts (`app-profile`), and never [the add-on of Doma Keys](DOMA_KEYS). `userDisabled` is what a person has
//!   done. `active` is what Firefox makes of it.
//! - **A new one** is an entry with version `"0"`, beside its signed file. Firefox reads everything else out of that file at its next start, and
//!   checks the signature. Until then it has [not arrived](FoundExtensions::arriving). One bad entry stops all of them, so each has exactly the
//!   fields that were tried.
//! - **Off and on** is `userDisabled` together with a line in `prefs.js`. Without that line, one that is off goes on running.
//! - Nothing here ever removes one that Firefox has. Only an entry of ours goes again if nobody wants it any more before it has arrived.

use crate::controls;
use crate::prefs::{self, Prefs, text};
use crate::search::Away;
use crate::{Contents, File, Lines, Trouble, Wish, Written, json};
use doma_firefox::list::{self, Preference};
use doma_firefox::look::Plan;
use doma_firefox::{
    DEFAULT_THEME, DOMA_KEYS, Extension, ExtensionKind, Key, Known, Part, Settings, Value, check,
};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub use crate::store::{Manifest, Offer, manifest, offer};

const SCHEMA: i64 = 37;
/// Of `extension-settings.json`. Firefox keeps an older one until something in it changes.
const SETTINGS: i64 = 4;
const PRIVATE: &str = "internal:privateBrowsingAllowed";

/// The themes that each Firefox has.
const BUILT_IN: [&str; 4] = [
    DEFAULT_THEME,
    "firefox-compact-light@mozilla.org",
    "firefox-compact-dark@mozilla.org",
    "firefox-alpenglow@mozilla.org",
];

const THEME: &str = "extensions.activeThemeID";
/// Firefox looks which entries are off, and sets it back itself.
const PENDING: &str = "extensions.pendingOperations";
/// Without it, Firefox takes this for its first start and looks at all files once. Only then a new one runs right away.
const LAST_BUILD: &str = "extensions.lastAppBuildId";

/// The three files, if they are there.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stored<'a> {
    pub list: Option<&'a [u8]>,
    pub preferences: Option<&'a [u8]>,
    pub settings: Option<&'a [u8]>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundExtensions {
    /// Extensions and the theme, and what nobody can say because a file is damaged.
    pub known: Known,
    pub arriving: BTreeSet<String>,
    /// Keys of other parts that an extension controls, and which one. [`whole::read`](crate::whole::read) makes them unknown.
    pub controlled: BTreeMap<Key, String>,
}

/// The three files, read. One that isn't there is as Firefox would make it.
struct Files {
    list: Json,
    preferences: Json,
    settings: Json,
}

impl Files {
    fn open(stored: Stored<'_>) -> Result<Files, Trouble> {
        let list = match stored.list {
            Some(file) => json::read(file)?,
            None => json!({"schemaVersion": SCHEMA, "addons": []}),
        };
        let has_form = list["schemaVersion"] == SCHEMA
            && list["addons"]
                .as_array()
                .is_some_and(|all| all.iter().all(|one| one["id"].is_string()));
        if !has_form {
            return Err(Trouble::UnknownForm);
        }
        let preferences = stored.preferences.map(json::read);
        Ok(Files {
            list,
            preferences: preferences.unwrap_or_else(|| Ok(json!({})))?,
            settings: settings(stored)?,
        })
    }

    fn entries(&self) -> impl Iterator<Item = &Json> {
        self.list["addons"].as_array().into_iter().flatten()
    }
}

fn settings(stored: Stored<'_>) -> Result<Json, Trouble> {
    let settings = stored.settings.map(json::read);
    let settings = settings.unwrap_or_else(|| Ok(json!({"version": SETTINGS})))?;
    let version = settings
        .get("version")
        .map(|version| version.as_i64().is_some_and(|version| version <= SETTINGS));
    match version {
        None | Some(true) => Ok(settings),
        Some(false) => Err(Trouble::UnknownForm),
    }
}

fn id(entry: &Json) -> &str {
    json::text(entry, "id").unwrap_or_default()
}

fn kind(entry: &Json) -> Option<ExtensionKind> {
    match json::text(entry, "type")? {
        "extension" => Some(ExtensionKind::Extension),
        "theme" => Some(ExtensionKind::Theme),
        "dictionary" => Some(ExtensionKind::Dictionary),
        "locale" => Some(ExtensionKind::Language),
        _ => None,
    }
}

/// Neither what Firefox brings nor what the system brings.
fn is_own(entry: &Json) -> bool {
    json::text(entry, "location") == Some("app-profile") && id(entry) != DOMA_KEYS
}

/// It is from Doma, and Firefox hasn't taken it in yet.
fn is_new(entry: &Json) -> bool {
    json::text(entry, "version") == Some("0")
}

/// Firefox hasn't taken it in yet, or somebody has clicked **Remove** and Firefox ended before it was gone.
fn is_on_its_way(entry: &Json) -> bool {
    is_new(entry) || !json::is(entry, "visible") || json::is(entry, "pendingUninstall")
}

pub fn read(stored: Stored<'_>, prefs: &Prefs) -> FoundExtensions {
    let mut found = match Files::open(stored) {
        Ok(files) => found(&files, prefs),
        Err(_) => {
            let mut known = Known::unknown(Part::Extensions);
            known.add(Known::unknown(Part::Theme));
            FoundExtensions {
                known,
                ..FoundExtensions::default()
            }
        }
    };
    match settings(stored) {
        Ok(settings) => found.controlled = controls::controlled(&settings),
        Err(_) => found.known.unknown.keys.extend(controls::controllable()),
    }
    found
}

fn found(files: &Files, prefs: &Prefs) -> FoundExtensions {
    let mut settings = Settings::new();
    let mut arriving = BTreeSet::new();
    let mut shortcuts = all_shortcuts(&files.settings);
    for entry in files.entries().filter(|entry| is_own(entry)) {
        let id = id(entry);
        let Some(kind) = kind(entry) else { continue };
        if is_on_its_way(entry) {
            arriving.insert(id.into());
            continue;
        }
        let is_extension = kind == ExtensionKind::Extension;
        let allowed = files.preferences[id]["permissions"].as_array();
        let extension = Extension {
            name: name(id, json::text(&entry["defaultLocale"], "name")),
            kind,
            enabled: kind == ExtensionKind::Theme || !json::is(entry, "userDisabled"),
            private_windows: is_extension
                && allowed.is_some_and(|allowed| allowed.iter().any(|one| one == PRIVATE)),
            shortcuts: shortcuts.remove(id).unwrap_or_default(),
        };
        settings.insert(Key::Extension(id.into()), Value::Extension(extension));
    }
    let mut known = Known::of(settings);
    match theme(files, prefs) {
        Some(theme) if !arriving.contains(theme) => {
            let theme = (Key::Theme, Value::Text(theme.into()));
            known.add(Known::of(Settings::from([theme])));
        }
        _ => _ = known.unknown.keys.insert(Key::Theme),
    }
    FoundExtensions {
        known,
        arriving,
        ..FoundExtensions::default()
    }
}

/// What it calls itself, or its ID if that is nothing for people.
pub(crate) fn name(id: &str, name: Option<&str>) -> String {
    let name = name.map(str::trim).unwrap_or_default();
    let one = Extension {
        name: name.into(),
        ..Extension::default()
    };
    let is_fine = check(&Key::Extension(id.into()), &Value::Extension(one)).is_ok();
    if is_fine { name } else { id }.into()
}

/// The one that is on. `None`: nobody can say.
fn theme<'a>(files: &'a Files, prefs: &'a Prefs) -> Option<&'a str> {
    let themes = || {
        files
            .entries()
            .filter(|entry| kind(entry) == Some(ExtensionKind::Theme))
    };
    let line = text(prefs, THEME);
    // A new Firefox takes the line. Later it only follows the list.
    if themes().next().is_none() {
        return Some(line.unwrap_or(DEFAULT_THEME));
    }
    let on = themes()
        .filter(|entry| entry["userDisabled"] == false && !json::is(entry, "pendingUninstall"));
    let on: Vec<&str> = on.map(id).collect();
    match on[..] {
        [one] => Some(one),
        _ => line.filter(|line| on.contains(line)),
    }
}

/// By the name of the command.
type Shortcuts = BTreeMap<String, String>;

/// Those of each extension, by its ID. There can be so many commands that nobody can look through them once for each extension.
fn all_shortcuts(settings: &Json) -> BTreeMap<&str, Shortcuts> {
    let mut all: BTreeMap<&str, Shortcuts> = BTreeMap::new();
    let commands = settings["commands"].as_object().into_iter().flatten();
    for (command, setting) in commands {
        let entries = setting["precedenceList"].as_array().into_iter().flatten();
        // The first one of an extension counts.
        for entry in entries.rev() {
            let Some(own) = json::text(entry, "id").map(|id| all.entry(id).or_default()) else {
                continue;
            };
            match json::text(&entry["value"], "shortcut") {
                Some(keys) => _ = own.insert(command.clone(), keys.into()),
                None => _ = own.remove(command),
            }
        }
    }
    all
}

/// For [`Part::Extensions`] and [`Part::Theme`], and for [`Plan::park`](doma_firefox::look::Plan::park). An extension that isn't there gets its
/// entry. The profile service puts its file there before.
pub fn write(stored: Stored<'_>, prefs: &Prefs, wish: &Wish) -> Result<Written, Trouble> {
    let mut files = Files::open(stored)?;
    let mut lines = Lines::new();
    let mut forgets_extensions = false;
    let mut gone = BTreeSet::new();
    let mut without_theme = false;
    let plan = &wish.plan;
    for (key, value) in &plan.changes {
        let Key::Extension(id) = key else { continue };
        if id == DOMA_KEYS {
            continue;
        }
        let wanted = match value {
            Some(Value::Extension(wanted)) => wanted,
            None if !plan.park.contains(id) => {
                if let Some(entry) = take_out(&mut files, id)? {
                    let is_theme = kind(&entry) == Some(ExtensionKind::Theme);
                    without_theme |= is_theme && entry["userDisabled"] == false;
                    gone.insert(id.clone());
                }
                continue;
            }
            _ => continue,
        };
        if !files
            .entries()
            .any(|entry| is_own(entry) && self::id(entry) == id)
        {
            let entry = new(id, wanted, wish);
            let all = files.list["addons"].as_array_mut();
            all.ok_or(Trouble::UnknownForm)?.push(entry);
            lines.insert(LAST_BUILD.into(), None);
        }
        if wanted.kind != ExtensionKind::Theme {
            switch(&mut files, prefs, &mut lines, id, wanted.enabled)?;
        }
        if wanted.kind == ExtensionKind::Extension {
            forgets_extensions |=
                allow_private_windows(&mut files.preferences, id, wanted.private_windows)?;
        }
        write_shortcuts(&mut files.settings, id, &wanted.shortcuts)?;
    }
    for id in plan.park.iter().filter(|id| *id != DOMA_KEYS) {
        switch(&mut files, prefs, &mut lines, id, false)?;
    }
    let theme = match plan.changes.get(&Key::Theme) {
        Some(theme) => Some(theme.as_ref()),
        // The one that was going to be on is gone again, so the one from before stays.
        None => without_theme.then(|| plan.whole.get(&Key::Theme)),
    };
    if let Some(theme) = theme {
        let id = match theme {
            Some(Value::Text(id)) => id,
            _ => DEFAULT_THEME,
        };
        if !choose_theme(&mut files, &mut lines, id) && without_theme {
            choose_theme(&mut files, &mut lines, DEFAULT_THEME);
        }
    }
    let is_part = |name: &String| list::find(name).is_some_and(Preference::is_part);
    if lines.keys().any(is_part) {
        let category = Key::preference(list::CATEGORY);
        if controls::controlled(&files.settings).contains_key(&category) {
            // With another one, Firefox takes the parts away at its next start.
            let custom = Value::Text("custom".into());
            lines.insert(list::CATEGORY.into(), Some(custom));
        } else {
            lines.extend(prefs::tracking_protection(&plan.whole));
        }
    }
    // What somebody wishes counts more than what they had before an extension took it.
    lines.retain(|name, _| !plan.changes.contains_key(&Key::Preference(name.clone())));

    let old = Files::open(stored)?;
    let mut contents = Contents::new();
    for (file, old, new) in [
        (File::Extensions, &old.list, &files.list),
        (
            File::ExtensionPreferences,
            &old.preferences,
            &files.preferences,
        ),
        (File::ExtensionSettings, &old.settings, &files.settings),
    ] {
        if old != new {
            contents.insert(file, json::write(new));
        }
    }
    Ok(Written {
        contents,
        lines,
        forgets_extensions,
        gone,
    })
}

/// Takes out one that hasn't arrived, with all that was written for it ahead. `None`: there is no such entry.
fn take_out(files: &mut Files, id: &str) -> Result<Option<Json>, Trouble> {
    let entries = files.list["addons"].as_array_mut();
    let entries = entries.ok_or(Trouble::UnknownForm)?;
    let is_it = |entry: &Json| is_own(entry) && is_new(entry) && self::id(entry) == id;
    let Some(at) = entries.iter().position(is_it) else {
        return Ok(None);
    };
    let entry = entries.remove(at);
    json::object(&mut files.preferences)?.shift_remove(id);
    write_shortcuts(&mut files.settings, id, &Shortcuts::new())?;
    Ok(Some(entry))
}

/// Extensions that go off with this step, for [`search::write`](crate::search::write()).
pub(crate) fn away(stored: Stored<'_>, plan: &Plan) -> Away {
    let goes_off = |(key, value): (&Key, &Option<Value>)| match (key, value) {
        (Key::Extension(id), Some(Value::Extension(one))) if !one.enabled => Some(id.clone()),
        _ => None,
    };
    let off = plan.changes.iter().filter_map(goes_off);
    let off = off.chain(plan.park.iter().cloned());
    let settings = settings(stored).unwrap_or_default();
    Away {
        extensions: off.filter(|id| id != DOMA_KEYS).collect(),
        before: controls::engine_before(&settings).map(String::from),
    }
}

/// All that only we know. Firefox gets the rest out of the file.
fn new(id: &str, wanted: &Extension, wish: &Wish) -> Json {
    let kind = match wanted.kind {
        ExtensionKind::Extension => "extension",
        ExtensionKind::Theme => "theme",
        ExtensionKind::Dictionary => "dictionary",
        ExtensionKind::Language => "locale",
    };
    json!({
        "id": id,
        "location": "app-profile",
        // Never the version and the time of the file, so Firefox looks into it.
        "version": "0",
        "updateDate": 0,
        "type": kind,
        // Without a name, Firefox stops in the middle.
        "defaultLocale": {"name": name(id, Some(&wanted.name))},
        // "Nobody has seen it before": then it can set itself up. But Firefox asks about one that wants to be the search engine.
        "visible": wish.searches.contains(id),
        // Which theme is on comes later.
        "userDisabled": wanted.kind == ExtensionKind::Theme || !wanted.enabled,
        "seen": true,
        "foreignInstall": false,
        "applyBackgroundUpdates": 1,
        "installDate": wish.now,
        "syncGUID": guid(id, wish),
    })
}

/// Another one in each Firefox. Nothing in here can ask for a random number.
fn guid(id: &str, wish: &Wish) -> String {
    let hash = Sha256::digest(format!("{} {id} {}", wish.place.folder, wish.now));
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    let number = u128::from_be_bytes(bytes);
    // The two places that say which kind of ID it is.
    let number = number & !(0xf << 76) & !(0b11 << 62) | 4 << 76 | 0b10 << 62;
    let hex = format!("{number:032x}");
    let (one, two, three) = (&hex[..8], &hex[8..12], &hex[12..16]);
    format!("{{{one}-{two}-{three}-{}-{}}}", &hex[16..20], &hex[20..])
}

fn switch(
    files: &mut Files,
    prefs: &Prefs,
    lines: &mut Lines,
    id: &str,
    is_on: bool,
) -> Result<(), Trouble> {
    let entries = files.list["addons"].as_array_mut().into_iter().flatten();
    for entry in entries.filter(|entry| is_own(entry) && self::id(entry) == id) {
        if kind(entry) == Some(ExtensionKind::Theme) {
            continue;
        }
        let entry = json::object(entry)?;
        // Somebody has clicked **Remove**, and Firefox has ended with **Undo** still on the page. In that state it runs, and nobody can do anything
        // about it there.
        let is_going = entry.get("pendingUninstall") == Some(&Json::Bool(true));
        if is_going {
            entry.insert("pendingUninstall".into(), false.into());
        }
        if is_going || entry.get("userDisabled") != Some(&Json::Bool(!is_on)) {
            entry.insert("userDisabled".into(), (!is_on).into());
            lines.insert(PENDING.into(), Some(Value::Flag(true)));
        }
        lines.extend(controls::turn(&mut files.settings, prefs, id, is_on));
    }
    Ok(())
}

/// Whether something has changed. Then the cache with the old answer has to go.
fn allow_private_windows(preferences: &mut Json, id: &str, is: bool) -> Result<bool, Trouble> {
    let has = |allowed: &Json| {
        allowed
            .as_array()
            .is_some_and(|all| all.iter().any(|one| one == PRIVATE))
    };
    if has(&preferences[id]["permissions"]) == is {
        return Ok(false);
    }
    let all = json::object(preferences)?;
    let one = all
        .entry(id)
        .or_insert_with(|| json!({"permissions": [], "origins": [], "data_collection": []}));
    let allowed = json::object(one)?
        .entry("permissions")
        .or_insert_with(|| json!([]));
    let allowed = allowed.as_array_mut().ok_or(Trouble::UnknownForm)?;
    match is {
        true => allowed.push(PRIVATE.into()),
        false => allowed.retain(|one| one != PRIVATE),
    }
    Ok(true)
}

fn write_shortcuts(settings: &mut Json, id: &str, wanted: &Shortcuts) -> Result<(), Trouble> {
    let has = all_shortcuts(settings).remove(id).unwrap_or_default();
    if has == *wanted {
        return Ok(());
    }
    let commands = json::inside(settings, "commands")?;
    for command in has.keys().filter(|command| !wanted.contains_key(*command)) {
        let entries = commands
            .get_mut(command)
            .and_then(|setting| setting["precedenceList"].as_array_mut());
        if let Some(entries) = entries {
            entries.retain(|entry| entry["id"] != id);
            if entries.is_empty() {
                commands.shift_remove(command);
            }
        }
    }
    for (command, keys) in wanted {
        let setting = commands
            .entry(command)
            .or_insert_with(|| json!({"precedenceList": []}));
        let entries = json::object(setting)?
            .entry("precedenceList")
            .or_insert_with(|| json!([]));
        let entries = entries.as_array_mut().ok_or(Trouble::UnknownForm)?;
        match entries.iter_mut().find(|entry| entry["id"] == id) {
            // An extension can have said something else about its command there.
            Some(entry) => {
                let value = json::inside(entry, "value")?;
                value.insert("shortcut".into(), keys.as_str().into());
            }
            None => entries.push(
                json!({"id": id, "installDate": 0, "value": {"shortcut": keys}, "enabled": true}),
            ),
        }
    }
    Ok(())
}

/// Exactly one is on. `false`: it isn't there, and everything stays.
fn choose_theme(files: &mut Files, lines: &mut Lines, wanted: &str) -> bool {
    let entries = files.list["addons"].as_array_mut().into_iter().flatten();
    let mut themes: Vec<&mut Json> = entries
        .filter(|entry| kind(entry) == Some(ExtensionKind::Theme))
        .collect();
    let is_there = match themes.is_empty() {
        // A new Firefox has no list yet, but it will have these.
        true => BUILT_IN.contains(&wanted),
        false => themes.iter().any(|entry| id(entry) == wanted),
    };
    if !is_there {
        return false;
    }
    for entry in &mut themes {
        let is_off = id(entry) != wanted;
        if entry["userDisabled"] != is_off {
            entry["userDisabled"] = is_off.into();
            lines.insert(PENDING.into(), Some(Value::Flag(true)));
        }
        if !is_off && json::is(entry, "pendingUninstall") {
            entry["pendingUninstall"] = false.into();
        }
    }
    lines.insert(THEME.into(), Some(Value::Text(wanted.into())));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::Changes;

    const UNDO: &str = "{4853d046-c5a3-436b-bc36-220fd935ee1d}";
    const LAGOON: &str = "nova-lagoon@mozilla.org";
    const DARK: &str = "firefox-compact-dark@mozilla.org";

    fn entry(id: &str, kind: &str, location: &str, off: bool) -> Json {
        json!({"id": id, "type": kind, "location": location, "version": "8.1.1", "visible": true, "active": !off, "userDisabled": off,
            "defaultLocale": {"name": format!("Name of {id}")}, "signedState": 2})
    }

    /// As Firefox writes it, with an extension, the add-on of Doma Keys and what it brings itself.
    fn list() -> Json {
        json!({"schemaVersion": 37, "addons": [
            entry(DEFAULT_THEME, "theme", "app-builtin", false),
            entry(DARK, "theme", "app-builtin", true),
            entry("newtab@mozilla.org", "extension", "app-builtin-addons", false),
            entry(DOMA_KEYS, "extension", "app-profile", false),
            entry(UNDO, "extension", "app-profile", false)]})
    }

    #[derive(Default)]
    struct Folder {
        list: Option<Vec<u8>>,
        preferences: Option<Vec<u8>>,
        settings: Option<Vec<u8>>,
        prefs: Prefs,
    }

    impl Folder {
        fn with(list: &Json) -> Folder {
            Folder {
                list: Some(json::write(list)),
                prefs: Prefs::from([(LAST_BUILD.into(), Value::Text("2026".into()))]),
                ..Folder::default()
            }
        }

        fn stored(&self) -> Stored<'_> {
            Stored {
                list: self.list.as_deref(),
                preferences: self.preferences.as_deref(),
                settings: self.settings.as_deref(),
            }
        }

        fn read(&self) -> FoundExtensions {
            read(self.stored(), &self.prefs)
        }

        fn entry(&self, id: &str) -> Json {
            let list: Json = serde_json::from_slice(self.list.as_ref().unwrap()).unwrap();
            let entries = list["addons"].as_array().unwrap();
            let mut entries = entries.iter().filter(|entry| entry["id"] == id);
            let one = entries.next().unwrap().clone();
            assert!(entries.next().is_none(), "it is there twice");
            one
        }

        fn write(&mut self, plan: Plan) -> bool {
            let wish = Wish {
                plan,
                now: 1798745434972,
                ..Wish::default()
            };
            let written = write(self.stored(), &self.prefs, &wish).unwrap();
            for (file, bytes) in written.contents {
                match file {
                    File::Extensions => self.list = Some(bytes),
                    File::ExtensionPreferences => self.preferences = Some(bytes),
                    File::ExtensionSettings => self.settings = Some(bytes),
                    other => panic!("{other:?}"),
                }
            }
            for (name, line) in written.lines {
                match line {
                    Some(line) => _ = self.prefs.insert(name, line),
                    None => _ = self.prefs.remove(&name),
                }
            }
            written.forgets_extensions
        }

        fn change(&mut self, changes: Changes) -> bool {
            self.write(Plan {
                changes,
                ..Plan::default()
            })
        }
    }

    fn extension(id: &str) -> Extension {
        Extension {
            name: format!("Name of {id}"),
            ..Extension::default()
        }
    }

    fn wanted(id: &str, extension: Extension) -> (Key, Option<Value>) {
        (Key::Extension(id.into()), Some(Value::Extension(extension)))
    }

    fn theme(id: &str) -> (Key, Option<Value>) {
        (Key::Theme, Some(Value::Text(id.into())))
    }

    #[test]
    fn only_what_somebody_has_put_there_counts() {
        let found = Folder::with(&list()).read();
        let one = Value::Extension(extension(UNDO));
        assert_eq!(
            found.known.settings,
            Settings::from([(Key::Extension(UNDO.into()), one)])
        );
        assert_eq!(found.known.unknown, Known::default().unknown);
        assert_eq!(Folder::default().read(), FoundExtensions::default());
    }

    #[test]
    fn a_new_one_has_exactly_the_fields_that_were_tried() {
        let mut folder = Folder::with(&list());
        let mut wish = extension("a@b");
        wish.private_windows = true;
        wish.shortcuts = BTreeMap::from([("_execute_action".into(), "Ctrl+Alt+U".into())]);
        let forgets = folder.change(Changes::from([wanted("a@b", wish.clone())]));
        assert!(forgets);
        let entry = folder.entry("a@b");
        assert_eq!(
            entry,
            json!({"id": "a@b", "location": "app-profile", "version": "0", "updateDate": 0, "type": "extension",
                "defaultLocale": {"name": "Name of a@b"}, "visible": false, "userDisabled": false, "seen": true, "foreignInstall": false,
                "applyBackgroundUpdates": 1, "installDate": 1798745434972_i64, "syncGUID": entry["syncGUID"]})
        );
        let guid = entry["syncGUID"].as_str().unwrap();
        let guid = guid.strip_prefix('{').unwrap().strip_suffix('}').unwrap();
        assert!(doma_firefox::is_uuid(guid));
        assert_eq!((&guid[14..15], folder.prefs.get(LAST_BUILD)), ("4", None));
        let found = folder.read();
        assert_eq!(found.arriving, BTreeSet::from(["a@b".into()]));
        assert!(
            !found
                .known
                .settings
                .contains_key(&Key::Extension("a@b".into()))
        );
        // Firefox has taken it in.
        let mut list: Json = serde_json::from_slice(folder.list.as_ref().unwrap()).unwrap();
        list["addons"][5]["version"] = "1.2".into();
        list["addons"][5]["visible"] = true.into();
        folder.list = Some(json::write(&list));
        let found = folder.read().known.settings;
        let Value::Extension(found) = &found[&Key::Extension("a@b".into())] else {
            panic!("it is no extension");
        };
        assert_eq!(*found, wish);
    }

    /// Otherwise Firefox installs it at its next start, and it runs with all its rights although nobody wants it any more.
    #[test]
    fn one_that_nobody_wants_any_more_goes_before_it_arrives() {
        let key = Key::Extension("a@b".into());
        let mut wish = extension("a@b");
        wish.private_windows = true;
        wish.shortcuts = BTreeMap::from([("go".into(), "Ctrl+Alt+U".into())]);
        let mut folder = Folder::with(&list());
        folder.change(Changes::from([wanted("a@b", wish)]));
        let goes = |id: &str| Plan {
            changes: Changes::from([(Key::Extension(id.into()), None)]),
            ..Plan::default()
        };
        let as_written = |folder: &Folder, plan: Plan| {
            let wish = Wish {
                plan,
                ..Wish::default()
            };
            write(folder.stored(), &folder.prefs, &wish).unwrap()
        };
        let gone = as_written(&folder, goes("a@b"));
        assert_eq!(gone.gone, BTreeSet::from(["a@b".into()]));
        folder.write(goes("a@b"));
        assert_eq!(folder.list, Some(json::write(&list())));
        assert_eq!(folder.preferences.as_deref(), Some(b"{}".as_slice()));
        let settings: Json = serde_json::from_slice(folder.settings.as_ref().unwrap()).unwrap();
        assert_eq!(settings["commands"], json!({}));
        let found = folder.read();
        assert!(found.arriving.is_empty() && !found.known.unknown.has(&key));
        // One that Firefox has isn't removed, and neither is that of Doma Keys.
        for id in [UNDO, DOMA_KEYS] {
            assert_eq!(as_written(&folder, goes(id)), Written::default());
        }
    }

    /// Without this, no theme would be on.
    #[test]
    fn a_theme_that_does_not_come_leaves_the_one_from_before() {
        let lagoon = Extension {
            kind: ExtensionKind::Theme,
            ..extension(LAGOON)
        };
        for before in [None, Some(DARK)] {
            let mut folder = Folder::with(&list());
            if let Some(before) = before {
                folder.change(Changes::from([theme(before)]));
            }
            folder.change(Changes::from([
                wanted(LAGOON, lagoon.clone()),
                theme(LAGOON),
            ]));
            let has = before.map(|id| (Key::Theme, Value::Text(id.into())));
            let whole: Settings = has.into_iter().collect();
            folder.write(Plan {
                changes: Changes::from([(Key::Extension(LAGOON.into()), None)]),
                whole: whole.clone(),
                ..Plan::default()
            });
            let mut found = folder.read().known;
            found.settings.retain(|key, _| *key == Key::Theme);
            assert_eq!(found.settings, whole);
            assert!(!found.unknown.has(&Key::Theme));
            let id = before.unwrap_or(DEFAULT_THEME);
            assert_eq!(folder.prefs[THEME], Value::Text(id.into()));
        }
    }

    #[test]
    fn one_that_wants_the_searches_was_there_before() {
        let wish = Wish {
            plan: Plan {
                changes: Changes::from([wanted("a@b", extension("a@b"))]),
                ..Plan::default()
            },
            searches: BTreeSet::from(["a@b".into()]),
            ..Wish::default()
        };
        let written = write(Stored::default(), &Prefs::new(), &wish).unwrap();
        let folder = Folder {
            list: written.contents.get(&File::Extensions).cloned(),
            ..Folder::default()
        };
        assert_eq!(folder.entry("a@b")["visible"], true);
        assert!(folder.read().arriving.contains("a@b"));
    }

    #[test]
    fn off_and_on_and_parked() {
        let mut folder = Folder::with(&list());
        let settings = json!({"version": 4, "prefs": {"proxy.settings": {"initialValue": {"network.proxy.type": 0},
            "precedenceList": [{"id": UNDO, "installDate": 1, "value": {"proxyType": "system"}, "enabled": true}]}}});
        folder.settings = Some(json::write(&settings));
        folder
            .prefs
            .insert("network.proxy.type".into(), Value::Number(5));
        let proxy = Key::preference("network.proxy.type");
        assert_eq!(folder.read().controlled[&proxy], UNDO);
        folder.write(Plan {
            park: BTreeSet::from([UNDO.into()]),
            ..Plan::default()
        });
        let entry = folder.entry(UNDO);
        assert_eq!(entry["userDisabled"], true);
        assert_eq!(entry["active"], true, "Firefox has to notice it itself");
        assert_eq!(folder.prefs[PENDING], Value::Flag(true));
        assert_eq!(folder.prefs["network.proxy.type"], Value::Number(0));
        assert!(folder.read().controlled.is_empty());
        folder.change(Changes::from([wanted(UNDO, extension(UNDO))]));
        assert_eq!(folder.entry(UNDO)["userDisabled"], false);
        assert_eq!(folder.prefs["network.proxy.type"], Value::Number(5));
        // Nobody removes one, and nobody touches that of Doma Keys.
        let before = folder.list.clone();
        folder.write(Plan {
            changes: Changes::from([
                (Key::Extension(UNDO.into()), None),
                wanted(DOMA_KEYS, extension(DOMA_KEYS)),
            ]),
            park: BTreeSet::from([DOMA_KEYS.into(), "not@there".into()]),
            ..Plan::default()
        });
        assert_eq!(folder.list, before);
    }

    /// Firefox says `custom` as soon as an extension has one of the parts, and goes on saying so.
    #[test]
    fn tracking_protection_comes_back_as_a_whole() {
        let category = Key::preference(list::CATEGORY);
        let cookies = "network.cookie.cookieBehavior";
        let mut folder = Folder::with(&list());
        let settings = json!({"version": 4, "prefs": {"websites.cookieConfig": {"initialValue": {cookies: 5},
            "precedenceList": [{"id": UNDO, "installDate": 1, "value": {"behavior": "reject_all"}, "enabled": true}]}}});
        folder.settings = Some(json::write(&settings));
        folder.prefs.insert(cookies.into(), Value::Number(2));
        let line = |folder: &Folder, name: &str| folder.prefs.get(name).cloned();
        let word = |word: &str| Some(Value::Text(word.into()));
        folder
            .prefs
            .insert(list::CATEGORY.into(), Value::Text("custom".into()));
        let controlled = folder.read().controlled;
        assert_eq!(controlled[&category], UNDO);
        assert_eq!(controlled.len(), 1 + 21, "nobody can say anything about it");
        let away = |whole: &Settings| Plan {
            park: BTreeSet::from([UNDO.into()]),
            whole: whole.clone(),
            ..Plan::default()
        };
        folder.write(away(&Settings::new()));
        assert_eq!(line(&folder, list::CATEGORY), word("standard"));
        assert_eq!(line(&folder, cookies), None);
        folder.change(Changes::from([wanted(UNDO, extension(UNDO))]));
        assert_eq!(line(&folder, list::CATEGORY), word("custom"));
        assert_eq!(line(&folder, cookies), Some(Value::Number(2)));
        // What the owner had is in the profile.
        let whole = Settings::from([
            (category, Value::Text("custom".into())),
            (Key::preference(cookies), Value::Number(1)),
        ]);
        folder.write(away(&whole));
        assert_eq!(line(&folder, list::CATEGORY), word("custom"));
        assert_eq!(line(&folder, cookies), Some(Value::Number(1)));
    }

    #[test]
    fn a_wish_counts_more_than_what_was_there_before() {
        let mut folder = Folder::with(&list());
        let settings = json!({"version": 3, "prefs": {"zoomFullPage": {"initialValue": {},
            "precedenceList": [{"id": UNDO, "installDate": 1, "value": false, "enabled": true}]}}});
        folder.settings = Some(json::write(&settings));
        folder
            .prefs
            .insert("browser.zoom.full".into(), Value::Flag(false));
        let zoom = (Key::preference("browser.zoom.full"), None);
        folder.write(Plan {
            changes: Changes::from([zoom]),
            park: BTreeSet::from([UNDO.into()]),
            ..Plan::default()
        });
        // The line comes from the settings page then.
        assert_eq!(folder.prefs["browser.zoom.full"], Value::Flag(false));
        assert!(folder.read().controlled.is_empty());
    }

    #[test]
    fn private_windows_and_shortcuts_there_and_back() {
        let mut folder = Folder::with(&list());
        let other = json!({"version": 4, "later": 1, "commands": {
            "go": {"precedenceList": [{"id": "other@b", "installDate": 7, "value": {"shortcut": "F8"}, "enabled": true}]},
            "stop": {"precedenceList": [{"id": UNDO, "installDate": 7, "value": {"description": "x", "shortcut": "F9"}, "enabled": true}]}}});
        folder.settings = Some(json::write(&other));
        let other = json!({"other@b": {"permissions": [PRIVATE], "origins": []}, UNDO: {"permissions": ["tabs"], "origins": ["<all_urls>"]}});
        folder.preferences = Some(json::write(&other));
        let shortcuts = |keys: &[(&str, &str)]| {
            keys.iter()
                .map(|(command, keys)| (command.to_string(), keys.to_string()))
                .collect::<BTreeMap<_, _>>()
        };
        let mut wish = extension(UNDO);
        wish.private_windows = true;
        wish.shortcuts = shortcuts(&[("go", "Ctrl+Alt+U"), ("stop", "")]);
        assert!(folder.change(Changes::from([wanted(UNDO, wish.clone())])));
        let key = Key::Extension(UNDO.into());
        let has = Value::Extension(wish.clone());
        assert_eq!(folder.read().known.settings[&key], has);
        assert!(!folder.change(Changes::from([wanted(UNDO, wish)])));
        assert!(folder.change(Changes::from([wanted(UNDO, extension(UNDO))])));
        let has = Value::Extension(extension(UNDO));
        assert_eq!(folder.read().known.settings[&key], has);
        let settings: Json = serde_json::from_slice(&folder.settings.unwrap()).unwrap();
        assert_eq!(settings["later"], 1);
        assert_eq!(settings["commands"].as_object().unwrap().len(), 1);
        assert_eq!(
            settings["commands"]["go"]["precedenceList"][0]["id"],
            "other@b"
        );
        let preferences: Json = serde_json::from_slice(&folder.preferences.unwrap()).unwrap();
        assert_eq!(preferences, other);
    }

    #[test]
    fn exactly_one_theme_is_on() {
        let mut folder = Folder::with(&list());
        folder.change(Changes::from([theme(DARK)]));
        assert_eq!(
            folder.read().known.settings[&Key::Theme],
            Value::Text(DARK.into())
        );
        assert_eq!(folder.entry(DEFAULT_THEME)["userDisabled"], true);
        assert_eq!(folder.prefs[THEME], Value::Text(DARK.into()));
        // One from the internet comes and is on.
        let lagoon = Extension {
            kind: ExtensionKind::Theme,
            ..extension(LAGOON)
        };
        folder.change(Changes::from([wanted(LAGOON, lagoon), theme(LAGOON)]));
        assert_eq!(folder.entry(LAGOON)["userDisabled"], false);
        assert_eq!(folder.entry(DARK)["userDisabled"], true);
        assert!(
            folder.read().known.unknown.has(&Key::Theme),
            "it isn't there yet"
        );
        // One that isn't there changes nothing.
        let before = (folder.list.clone(), folder.prefs.clone());
        folder.change(Changes::from([theme("not@there")]));
        assert_eq!((folder.list.clone(), folder.prefs.clone()), before);
        folder.change(Changes::from([(Key::Theme, None)]));
        assert_eq!(folder.read().known.settings.get(&Key::Theme), None);
        assert!(!folder.read().known.unknown.has(&Key::Theme));
        // A new Firefox takes the line alone.
        let mut new = Folder::default();
        new.change(Changes::from([theme(DARK)]));
        assert_eq!(new.list, None);
        assert_eq!(
            new.read().known.settings,
            Settings::from([(Key::Theme, Value::Text(DARK.into()))])
        );
    }

    #[test]
    fn one_that_is_being_removed_is_no_extension() {
        let mut list = list();
        list["addons"][4]["pendingUninstall"] = true.into();
        let mut folder = Folder::with(&list);
        let found = folder.read();
        assert!(found.known.settings.is_empty() && found.arriving.contains(UNDO));
        folder.write(Plan {
            park: BTreeSet::from([UNDO.into()]),
            ..Plan::default()
        });
        let entry = folder.entry(UNDO);
        assert_eq!(
            (&entry["pendingUninstall"], &entry["userDisabled"]),
            (&false.into(), &true.into())
        );
        assert_eq!(folder.prefs[PENDING], Value::Flag(true));
    }

    #[test]
    fn a_name_that_is_nothing_for_people_is_the_id() {
        let mut list = list();
        list["addons"][4]["defaultLocale"]["name"] = "\u{202e}gnihton".into();
        let folder = Folder::with(&list);
        let Some(Value::Extension(one)) = folder
            .read()
            .known
            .settings
            .get(&Key::Extension(UNDO.into()))
            .cloned()
        else {
            panic!("it isn't there");
        };
        assert_eq!(one.name, UNDO);
        list["addons"][4]["id"] = "../../x@y".into();
        assert_eq!(Folder::with(&list).read().known.unknown.keys.len(), 1);
    }

    #[test]
    fn a_file_that_nobody_knows_is_unknown_and_stays() {
        let mut newer = list();
        newer["schemaVersion"] = 38.into();
        let good = Folder::with(&list());
        for (list, settings) in [
            (Some(json::write(&newer)), None),
            (Some(b"".to_vec()), None),
            (good.list.clone(), Some(b"{\"version\":5}".to_vec())),
            (good.list.clone(), Some(b"[".to_vec())),
        ] {
            let is_settings = settings.is_some();
            let folder = Folder {
                list,
                settings,
                ..Folder::default()
            };
            let known = folder.read().known;
            assert!(known.settings.is_empty());
            assert!(known.unknown.parts.contains(&Part::Extensions));
            assert!(known.unknown.parts.contains(&Part::Theme));
            // Nobody can say what an extension controls.
            let home = Key::preference("browser.startup.homepage");
            assert_eq!(known.unknown.has(&home), is_settings);
            let wish = Wish::default();
            assert!(write(folder.stored(), &Prefs::new(), &wish).is_err());
        }
    }

    #[test]
    fn no_byte_makes_it_fall_over() {
        let mut small = list();
        let addons = small["addons"].as_array_mut().unwrap();
        addons.drain(..4);
        let settings = json!({"version": 4, "prefs": {"zoomFullPage": {"initialValue": {}, "precedenceList": [
            {"id": UNDO, "installDate": 1, "value": false, "enabled": true}]}}, "commands": {"go": {"precedenceList": [{"id": UNDO}]}}});
        let preferences = json!({UNDO: {"permissions": [PRIVATE]}});
        let files = [&small, &settings, &preferences].map(json::write);
        let plan = Plan {
            changes: Changes::from([wanted(UNDO, extension(UNDO)), theme(DARK)]),
            park: BTreeSet::from([UNDO.into()]),
            ..Plan::default()
        };
        let wish = Wish {
            plan,
            ..Wish::default()
        };
        for which in 0..files.len() {
            for at in 0..files[which].len() {
                for byte in (0..=255).step_by(5) {
                    let mut files = files.clone();
                    files[which][at] = byte;
                    let stored = Stored {
                        list: Some(&files[0]),
                        settings: Some(&files[1]),
                        preferences: Some(&files[2]),
                    };
                    let _ = read(stored, &Prefs::new());
                    let _ = write(stored, &Prefs::new(), &wish);
                }
            }
        }
    }
}
