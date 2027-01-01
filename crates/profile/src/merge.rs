//! Putting two sides together, setting by setting and not line by line.
//!
//! The settings alone decide what comes out. A merge of the lines is only a proposal for the text: it brings the
//! comments of both sides along, and whatever it gets wrong is corrected setting by setting.

use crate::edit::text::{Step, Text, below, common, key_text, newline, same, stuck, without_empty};
use crate::edit::{identity, is_keyed, is_ordered, item_kind, newer_schema, refuse, tidy};
use crate::{Entry, Format, Kind, Problem, SCHEMA, Schema, shown};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

/// Three-way merge, setting by setting. Used by Get changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Conflict {
    /// The file and dotted key both sides changed. An item of a list follows the key: `shortcut.Super+B`.
    pub file: String,
    pub key: String,
    /// `null` on a side means that the setting isn't there.
    pub base: Json,
    pub ours: Json,
    pub theirs: Json,
}

/// Merges one TOML file. Lists merge item by item. Conflicts keep `ours` in the result until answered.
///
/// A side that doesn't have the file is an empty text. [`take_theirs`] answers a conflict the other way.
/// If only one side changed the file, the result is that side, byte for byte.
pub fn merge_toml(
    file: &str,
    base: &str,
    ours: &str,
    theirs: &str,
) -> Result<(String, Vec<Conflict>), Problem> {
    merged(file, base, ours, theirs, Of::Doma(entries(file)))
}

/// The same for what somebody has chosen in Firefox, which is no part of the schema. Everything merges field by field, but for what
/// [makes sense only as a whole](is_one_in_firefox). `crates/firefox` says what is in there.
///
/// **Only the caller knows whether it is such a file.** A file with settings of Doma can have the same name, if another one imports it.
pub fn merge_firefox(
    file: &str,
    base: &str,
    ours: &str,
    theirs: &str,
) -> Result<(String, Vec<Conflict>), Problem> {
    merged(file, base, ours, theirs, Of::Firefox)
}

fn merged(
    file: &str,
    base: &str,
    ours: &str,
    theirs: &str,
    of: Of,
) -> Result<(String, Vec<Conflict>), Problem> {
    let base = read(file, base, "the last version that both sides had")?;
    let ours = read(file, ours, "this version")?;
    let theirs = read(file, theirs, "the version in the repository")?;
    if ours == theirs || theirs == base {
        return Ok((ours.into_string(), Vec::new()));
    }
    if ours == base {
        return Ok((theirs.into_string(), Vec::new()));
    }

    let mut merge = Merge::new(file, of, false);
    merge.tables(
        &mut Vec::new(),
        [&base.value()?, &ours.value()?, &theirs.value()?],
    );
    let conflicts = std::mem::take(&mut merge.conflicts);
    let mut text = ours.clone();
    merge.carry_out(&mut text, &theirs)?;
    let wanted = text.value()?;

    let proposal = merge_lines(base.as_str(), ours.as_str(), theirs.as_str());
    if let Some(better) = corrected(file, of, proposal, &wanted, &theirs) {
        text = better;
    }
    Ok((text.into_string(), conflicts))
}

/// Answers a conflict in a merged file with what the other computer has.
pub fn take_theirs(text: &str, conflict: &Conflict) -> Result<String, Problem> {
    let entries = entries(&conflict.file);
    let item = entries.iter().find_map(|entry| {
        let id = conflict.key.strip_prefix(&entry.key)?.strip_prefix('.')?;
        is_keyed(entry).then_some((entry, id))
    });
    let Some((entry, id)) = item else {
        return take_place(text, conflict);
    };
    let mut text = read(&conflict.file, text, "this version")?;
    let list: Vec<Step> = entry.key.split('.').map(Step::from).collect();
    let items = items(entry, text.get(&list).as_ref());
    let there = items.iter().find(|item| item.id == id);
    match (there, conflict.theirs.is_null()) {
        (Some(item), true) => text.remove(&below(&list, item.step.clone()))?,
        (Some(item), false) => text.set(&below(&list, item.step.clone()), &conflict.theirs)?,
        (None, true) => {}
        (None, false) if matches!(entry.value, Kind::Map { .. }) => {
            text.set(&below(&list, id), &conflict.theirs)?;
        }
        (None, false) => text.insert(&list, usize::MAX, &conflict.theirs, None)?,
    }
    Ok(text.into_string())
}

/// The same for a conflict of [`merge_firefox`]. There, each key is a place in the file and no item of a list.
pub fn take_theirs_in_firefox(text: &str, conflict: &Conflict) -> Result<String, Problem> {
    take_place(text, conflict)
}

fn take_place(text: &str, conflict: &Conflict) -> Result<String, Problem> {
    let mut text = read(&conflict.file, text, "this version")?;
    let keys = toml_edit::Key::parse(&conflict.key).map_err(|_| stuck())?;
    let path: Vec<Step> = keys.iter().map(|key| Step::from(key.get())).collect();
    if conflict.theirs.is_null() {
        text.remove(&path)?;
    } else {
        text.set(&path, &conflict.theirs)?;
    }
    Ok(text.into_string())
}

fn read(file: &str, text: &str, which: &str) -> Result<Text, Problem> {
    let parsed = Text::new(text).map_err(|e| {
        let line = e
            .span()
            .map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
        Problem {
            file: Some(file.into()),
            line,
            ..refuse(
                "syntax",
                format!("{which} isn't valid TOML: {}.", shown(e.message())),
            )
        }
    })?;
    // An older Doma never edits a newer profile, and a merge is an edit.
    match parsed
        .get(&["schema".into()])
        .and_then(|schema| schema.as_i64())
    {
        Some(schema) if schema > i64::from(SCHEMA) => {
            Err(newer_schema(file, schema, parsed.line(&["schema".into()])))
        }
        _ => Ok(parsed),
    }
}

fn entries(file: &str) -> &'static [Entry] {
    let schema = Schema::current();
    if file == "hardware.toml" || file.ends_with("/hardware.toml") {
        &schema.hardware
    } else {
        &schema.profile
    }
}

/// Whose file it is.
#[derive(Clone, Copy)]
enum Of {
    /// These settings can be in it.
    Doma(&'static [Entry]),
    Firefox,
}

impl Of {
    fn entries(self) -> &'static [Entry] {
        match self {
            Of::Doma(entries) => entries,
            Of::Firefox => &[],
        }
    }
}

/// Whether this place in `firefox.toml` is one value, however many lines it has. Put together field by field, half of a choice could be left.
fn is_one_in_firefox(path: &[String], sides: [Option<&Json>; 3]) -> bool {
    let [group, name] = path else {
        return false;
    };
    match group.as_str() {
        // A button is in one row only. If each side has moved it into another one, two rows put together would have it twice.
        "firefox-window" => name == "toolbar",
        // What happens to such a file, and with which app, are one choice.
        "open-file" | "open-link" => true,
        // Each field is a choice, as long as both sides have the entry. If one of them has taken it out, a single field of the other one says
        // nothing, because nobody knows any more what it is about.
        "extension" | "search-engine" | "container" => {
            let is_here = |side: Option<&Json>| {
                side.is_some_and(|side| side.get("gone").and_then(Json::as_bool) != Some(true))
            };
            let is_new = sides[0].is_none() && (sides[1].is_none() || sides[2].is_none());
            is_here(sides[1]) != is_here(sides[2]) && !is_new
        }
        _ => false,
    }
}

/// An item of a list or map, with its place in one of the files.
struct Item {
    id: String,
    step: Step,
    /// As it is written there.
    value: Json,
    /// In its canonical form, to compare it with others.
    canonical: Json,
}

fn items(entry: &Entry, list: Option<&Json>) -> Vec<Item> {
    let kind = item_kind(entry);
    let canonical = |value: &Json| tidy(&entry.key, kind, value).unwrap_or_else(|_| value.clone());
    match list {
        Some(Json::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(i, value)| {
                let canonical = canonical(value);
                Item {
                    id: identity(entry, &canonical),
                    step: Step::Item(i),
                    value: value.clone(),
                    canonical,
                }
            })
            .collect(),
        Some(Json::Object(fields)) => fields
            .iter()
            .map(|(key, value)| Item {
                id: Format::HomePath.check(key).unwrap_or_else(|_| key.clone()),
                step: Step::from(key.as_str()),
                value: value.clone(),
                canonical: canonical(value),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Something that has to change in our text.
enum Change {
    Set(Vec<Step>, Json),
    Remove(Vec<Step>),
    /// The whole list, and the setting it is, so that items can be recognized.
    List(Vec<Step>, Vec<Json>, Option<&'static Entry>),
}

/// The answer to a three-way question about one setting.
#[derive(Debug, PartialEq)]
enum Winner {
    Ours,
    Theirs,
    Nobody,
}

fn winner(base: Option<&Json>, ours: Option<&Json>, theirs: Option<&Json>) -> Winner {
    let equal = |a: Option<&Json>, b: Option<&Json>| match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    };
    if equal(ours, theirs) || equal(theirs, base) {
        Winner::Ours
    } else if equal(ours, base) {
        Winner::Theirs
    } else {
        Winner::Nobody
    }
}

struct Merge {
    file: String,
    of: Of,
    /// Leaves lists alone that only have another order.
    any_order: bool,
    changes: Vec<Change>,
    conflicts: Vec<Conflict>,
}

impl Merge {
    fn new(file: &str, of: Of, any_order: bool) -> Merge {
        Merge {
            file: file.into(),
            of,
            any_order,
            changes: Vec::new(),
            conflicts: Vec::new(),
        }
    }

    /// Goes through three versions of a table: base, ours and theirs.
    fn tables(&mut self, path: &mut Vec<String>, sides: [&Json; 3]) {
        let fields = sides.map(Json::as_object);
        // In the order of the other side, so that what is new arrives in its order.
        let mut names: Vec<&String> = Vec::new();
        for table in [fields[2], fields[1], fields[0]].into_iter().flatten() {
            for name in table.keys() {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        for name in names {
            path.push(name.clone());
            self.setting(path, fields.map(|table| table?.get(name)));
            path.pop();
        }
    }

    fn setting(&mut self, path: &mut Vec<String>, sides: [Option<&Json>; 3]) {
        let steps: Vec<Step> = path.iter().map(|key| Step::from(key.as_str())).collect();
        let name = path.join(".");
        let there = || sides.iter().flatten();
        // App choices and those in Firefox merge field by field, even inside a map. A color, a
        // window size, the palette or a row of buttons is one value, never a set.
        let firefox = matches!(self.of, Of::Firefox);
        let preferences = path.first().is_some_and(|key| key == "preferences") || firefox;
        let mut entries = self.of.entries().iter();
        let entry = entries.find(|entry| entry.key == name && !preferences);
        let one = firefox && is_one_in_firefox(path, sides);
        let tables = there().all(|side| side.is_object()) && !one;
        let lists = there().all(|side| side.is_array());
        match entry.map(|entry| (entry, &entry.value)) {
            Some((entry, Kind::List { .. })) if lists => {
                return self.list(&steps, Some(entry), sides);
            }
            Some((entry, Kind::Map { .. })) if tables => return self.map(&steps, entry, sides),
            Some(_) => {}
            None if lists && !preferences => return self.list(&steps, None, sides),
            None if tables => {
                // The other side took out a whole section that we didn't touch: then its header goes, too.
                if sides[2].is_none() && winner(sides[0], sides[1], sides[2]) == Winner::Theirs {
                    self.changes.push(Change::Remove(steps));
                    return;
                }
                let none = Json::Object(Map::new());
                return self.tables(path, sides.map(|side| side.unwrap_or(&none)));
            }
            None => {}
        }
        let canonical = sides.map(|side| {
            let side = side?;
            let tidied = entry.and_then(|entry| tidy(&entry.key, &entry.value, side).ok());
            Some(tidied.unwrap_or_else(|| side.clone()))
        });
        let [base, ours, theirs] = canonical.each_ref().map(Option::as_ref);
        match winner(base, ours, theirs) {
            Winner::Ours => {}
            Winner::Theirs => self.changes.push(match sides[2] {
                Some(value) => Change::Set(steps, value.clone()),
                None => Change::Remove(steps),
            }),
            Winner::Nobody => {
                let quoted: Vec<String> = path.iter().map(|key| key_text(key)).collect();
                self.ask(quoted.join("."), sides);
            }
        }
    }

    fn ask(&mut self, key: String, sides: [Option<&Json>; 3]) {
        let [base, ours, theirs] = sides.map(|side| side.cloned().unwrap_or_default());
        self.conflicts.push(Conflict {
            file: self.file.clone(),
            key,
            base,
            ours,
            theirs,
        });
    }

    /// Items that both sides have stay where we have them. What is new from the other side comes last, or where the other
    /// side has it if the order says something.
    fn list(&mut self, path: &[Step], entry: Option<&'static Entry>, sides: [Option<&Json>; 3]) {
        let plain = |list: Option<&Json>| -> Vec<Item> {
            let values = list.and_then(Json::as_array).into_iter().flatten();
            let items = values.enumerate().map(|(i, value)| Item {
                id: value.to_string(),
                step: Step::Item(i),
                value: value.clone(),
                canonical: value.clone(),
            });
            items.collect()
        };
        let read = |list: Option<&Json>| match entry {
            Some(entry) => items(entry, list),
            None => plain(list),
        };
        let [base, ours, theirs] = sides.map(read);
        let equal = |a: &[Item], b: &[Item]| {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(a, b)| a.id == b.id && same(&a.canonical, &b.canonical))
        };
        let in_order = entry.is_some_and(is_ordered);
        let target: Vec<Json> = if equal(&base, &ours) && (in_order || !self.any_order) {
            // Only the other side touched it, so its order counts as well.
            if equal(&ours, &theirs) {
                return;
            }
            theirs.into_iter().map(|item| item.value).collect()
        } else {
            let find = |list: &'_ [Item], id: &str| -> Option<Json> {
                let item = list.iter().find(|item| item.id == id)?;
                Some(item.canonical.clone())
            };
            let mut target = Vec::new();
            let mut changed = false;
            for item in &ours {
                let (then, there) = (find(&base, &item.id), find(&theirs, &item.id));
                match winner(then.as_ref(), Some(&item.canonical), there.as_ref()) {
                    Winner::Ours => target.push(item.value.clone()),
                    Winner::Theirs => {
                        changed = true;
                        let theirs = theirs.iter().find(|other| other.id == item.id);
                        target.extend(theirs.map(|item| item.value.clone()));
                    }
                    Winner::Nobody => {
                        target.push(item.value.clone());
                        if let Some(entry) = entry {
                            let key = format!("{}.{}", entry.key, item.id);
                            self.ask(key, [then.as_ref(), Some(&item.canonical), there.as_ref()]);
                        }
                    }
                }
            }
            for item in &theirs {
                if find(&ours, &item.id).is_some() {
                    continue;
                }
                let then = find(&base, &item.id);
                match winner(then.as_ref(), None, Some(&item.canonical)) {
                    Winner::Ours => {}
                    Winner::Theirs => {
                        changed = true;
                        target.push(item.value.clone());
                    }
                    // Taken out here and changed there.
                    Winner::Nobody => {
                        if let Some(entry) = entry {
                            let key = format!("{}.{}", entry.key, item.id);
                            self.ask(key, [then.as_ref(), None, Some(&item.canonical)]);
                        }
                    }
                }
            }
            if let Some(entry) = entry.filter(|_| in_order) {
                let id = |value: &Json| {
                    let tidied = tidy(&entry.key, item_kind(entry), value);
                    identity(entry, &tidied.unwrap_or_else(|_| value.clone()))
                };
                let there: Vec<(String, Json)> = target
                    .iter()
                    .map(|value| (id(value), value.clone()))
                    .collect();
                let ids = |items: &[Item]| -> Vec<String> {
                    let ids = items.iter().map(|item| item.id.clone());
                    ids.filter(|id| there.iter().any(|(other, _)| other == id))
                        .collect()
                };
                let (order, clear) = put_in_order(&ids(&base), &ids(&ours), &ids(&theirs));
                if !clear {
                    self.ask(entry.key.clone(), sides);
                }
                changed |= order.iter().ne(there.iter().map(|(id, _)| id));
                target = order
                    .iter()
                    .filter_map(|id| there.iter().find(|(other, _)| other == id))
                    .map(|(_, value)| value.clone())
                    .collect();
            }
            if !changed {
                return;
            }
            target
        };
        self.changes
            .push(Change::List(path.to_vec(), target, entry));
    }

    fn map(&mut self, path: &[Step], entry: &'static Entry, sides: [Option<&Json>; 3]) {
        let [base, ours, theirs] = sides.map(|side| items(entry, side));
        let mut ids: Vec<&String> = Vec::new();
        for item in theirs.iter().chain(&ours).chain(&base) {
            if !ids.contains(&&item.id) {
                ids.push(&item.id);
            }
        }
        for id in ids {
            let [then, here, there] =
                [&base, &ours, &theirs].map(|side| side.iter().find(|item| item.id == *id));
            let values = [then, here, there].map(|item| item.map(|item| &item.canonical));
            match winner(values[0], values[1], values[2]) {
                Winner::Ours => {}
                Winner::Theirs => {
                    let place = here.or(there).map(|item| below(path, item.step.clone()));
                    let Some(place) = place else { continue };
                    self.changes.push(match there {
                        Some(item) => Change::Set(place, item.value.clone()),
                        None => Change::Remove(place),
                    });
                }
                Winner::Nobody => self.ask(format!("{}.{id}", entry.key), values),
            }
        }
    }

    /// What is new comes with the comment that it has in `theirs`.
    fn carry_out(&self, text: &mut Text, theirs: &Text) -> Result<(), Problem> {
        for change in &self.changes {
            match change {
                Change::Set(path, value) => {
                    text.put(path, value, theirs.along(path).as_ref())?;
                }
                Change::Remove(path) => text.remove(path)?,
                Change::List(path, items, entry) => {
                    let alike = |a: &Json, b: &Json| match entry {
                        Some(entry) => {
                            let id = |value: &Json| {
                                let value = tidy(&entry.key, item_kind(entry), value);
                                value.map(|value| identity(entry, &value))
                            };
                            matches!((id(a), id(b)), (Ok(a), Ok(b)) if a == b) || same(a, b)
                        }
                        None => same(a, b),
                    };
                    let mine = text.list(path);
                    let mut along = Vec::new();
                    for (i, item) in theirs.list(path).into_iter().enumerate() {
                        if !mine.iter().any(|other| alike(other, &item)) {
                            let what = theirs.along(&below(path, Step::Item(i)));
                            along.extend(what.map(|what| (item, what)));
                        }
                    }
                    text.sync(path, items, &alike, &along)?;
                }
            }
        }
        Ok(())
    }
}

/// The order of two lists put together, and whether it is clear. If both sides have moved the same items, it is ours.
///
/// What only one side has stands behind the item that it follows there.
fn put_in_order(base: &[String], ours: &[String], theirs: &[String]) -> (Vec<String>, bool) {
    let shared = |list: &[String]| -> Vec<String> {
        let all = [base, ours, theirs];
        let items = list.iter().filter(|id| all.iter().all(|l| l.contains(id)));
        items.cloned().collect()
    };
    let [then, here, there] = [base, ours, theirs].map(shared);
    let only_they_moved = here == then && there != then;
    let clear = here == then || there == then || here == there;
    let (first, second) = if only_they_moved {
        (theirs, ours)
    } else {
        (ours, theirs)
    };
    let mut order: Vec<String> = Vec::new();
    for id in first {
        if !order.contains(id) {
            order.push(id.clone());
        }
    }
    let mut at = 0;
    for id in second {
        if let Some(place) = order.iter().position(|other| other == id) {
            at = place + 1;
            continue;
        }
        // If both have something new in the same place, that of the first comes first.
        while order.get(at).is_some_and(|other| !second.contains(other)) {
            at += 1;
        }
        order.insert(at, id.clone());
        at += 1;
    }
    (order, clear)
}

/// Makes a text that was put together line by line say what it should. `None` if it can't be read at all.
fn corrected(file: &str, of: Of, text: String, wanted: &Json, theirs: &Text) -> Option<Text> {
    let mut text = Text::new(text).ok()?;
    let now = text.value().ok()?;
    let mut rest = Merge::new(file, of, true);
    rest.tables(&mut Vec::new(), [&now, &now, wanted]);
    rest.carry_out(&mut text, theirs).ok()?;
    let says = |json: Json| comparable(of.entries(), "", without_empty(json));
    (says(text.value().ok()?) == says(wanted.clone())).then_some(text)
}

/// Lists that hold the same items look the same afterwards, except where the order says something. `at` is the dotted key
/// that the value belongs to.
fn comparable(entries: &[Entry], at: &str, json: Json) -> Json {
    match json {
        Json::Object(fields) => {
            let mut fields: Vec<(String, Json)> = fields
                .into_iter()
                .map(|(key, value)| {
                    let inside = if at.is_empty() {
                        key.clone()
                    } else {
                        format!("{at}.{key}")
                    };
                    let value = comparable(entries, &inside, value);
                    (key, value)
                })
                .collect();
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            fields.into_iter().collect()
        }
        Json::Array(items) => {
            let items = items.into_iter().map(|item| comparable(entries, at, item));
            let mut items: Vec<Json> = items.collect();
            if !entries
                .iter()
                .any(|entry| entry.key == at && is_ordered(entry))
            {
                items.sort_by_key(Json::to_string);
            }
            items.into()
        }
        other => other,
    }
}

/// Merges line by line, like Git. Where Git would stop with a conflict, both sides' new lines count, or else ours.
fn merge_lines(base: &str, ours: &str, theirs: &str) -> String {
    let split = |text| -> Vec<&str> { str::split_inclusive(text, '\n').collect() };
    let bare = |line: &str| line.trim_end_matches(['\n', '\r']).len();
    let alike = |a: &&str, b: &&str| a[..bare(a)] == b[..bare(b)];
    let equal =
        |a: &[&str], b: &[&str]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b));
    let (base, ours, theirs) = (split(base), split(ours), split(theirs));
    let in_ours = common(&base, &ours, &alike);
    let in_theirs = common(&base, &theirs, &alike);

    let end = newline(ours.first().copied().unwrap_or_default());
    let mut out: Vec<String> = Vec::new();
    let mut add = |lines: &[&str], own: bool| {
        for line in lines {
            if let Some(last) = out.last_mut()
                && !last.ends_with('\n')
            {
                last.push_str(end);
            }
            out.push(if own || !line.ends_with('\n') {
                (*line).to_owned()
            } else {
                format!("{}{end}", &line[..bare(line)])
            });
        }
    };

    let mut at = (0, 0, 0);
    let mut pairs = in_theirs.iter().peekable();
    let ends = (base.len(), ours.len());
    for &(b, o) in in_ours.iter().chain([&ends]) {
        // A line that all three have, or the end.
        while pairs.next_if(|(other, _)| *other < b).is_some() {}
        let t = match pairs.peek() {
            _ if b == base.len() => theirs.len(),
            Some((other, t)) if *other == b => *t,
            _ => continue,
        };
        let (then, here, there) = (&base[at.0..b], &ours[at.1..o], &theirs[at.2..t]);
        if equal(here, then) && !equal(there, then) {
            add(there, false);
        } else {
            add(here, true);
            if then.is_empty() && !equal(here, there) {
                add(there, false);
            }
        }
        if b < base.len() {
            add(&ours[o..o + 1], true);
        }
        at = (b + 1, o + 1, t + 1);
    }
    out.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How it goes if the lines of both sides make no valid file.
    #[test]
    fn setting_by_setting_comments_of_the_other_side_arrive_too() {
        let base = "[software]\napps = [\n  \"firefox\", # web\n]\n";
        let ours = "[software]\napps = [\n  \"firefox\",\n  \"blender\", # 3D\n]\n";
        let new = "[files]\n\"~/x\" = { include = false } # private\n\n[[shortcut]]\n# for the tablet\nkeys = 'Super+K'\nopen = \"krita\"\n";
        let theirs = format!(
            "{new}\n[software]\napps = [\n  \"krita\", # to draw\n  \"firefox\", # web\n]\n"
        );
        let [base, mut text, theirs] =
            [base, ours, &theirs].map(|text| Text::new(text).expect("valid TOML"));
        let sides = [&base, &text, &theirs].map(|text| text.value().expect("a table"));
        let mut merge = Merge::new("doma.toml", Of::Doma(entries("doma.toml")), false);
        merge.tables(&mut Vec::new(), sides.each_ref());
        merge
            .carry_out(&mut text, &theirs)
            .expect("no strange file");
        // Ours took the comment behind Firefox out, so it stays away.
        assert_eq!(
            text.as_str(),
            "[software]\napps = [\n  \"firefox\",\n  \"blender\", # 3D\n  \"krita\", # to draw\n]\n\n[files]\n\"~/x\" = { include = false } # private\n\n[[shortcut]]\n# for the tablet\nkeys = 'Super+K'\nopen = \"krita\"\n"
        );
    }
}
