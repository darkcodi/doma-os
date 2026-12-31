//! The settings in one TOML file as separate parts, so that some of them can go into a version while others wait.
//!
//! A part is what one click changes: a single value, one app in a list, one shortcut, the entry of one file. Parts move
//! between two states of a file together with their comments. Whatever comes out is read again and compared, so a
//! mistake in here can refuse to work but never write a wrong setting.

use doma_profile::{Kind, Schema, canonical_keys};
use serde_json::{Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::LazyLock;
use toml_edit::{
    Array, ArrayOfTables, DocumentMut, Entry, Item, Key, RawString, Table, TableLike, Value,
};

/// Which part: the setting's key, and the item for a list.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Address {
    pub path: Vec<String>,
    pub item: Option<String>,
}

/// `software.apps.blender`, the way [`doma_profile::Difference`] writes it.
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.path.join("."))?;
        match &self.item {
            Some(item) => write!(f, ".{item}"),
            None => Ok(()),
        }
    }
}

impl Address {
    pub(crate) fn key(&self) -> String {
        self.path.join(".")
    }

    pub(crate) fn item(key: &str, item: &str) -> Address {
        Address {
            path: key.split('.').map(str::to_owned).collect(),
            item: Some(item.to_owned()),
        }
    }
}

pub(crate) type Parts = BTreeMap<Address, Json>;

/// How a setting falls into parts.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    Whole,
    /// Item by item. The field tells two items apart, if there is one.
    List(Option<&'static str>),
    /// Entry by entry, such as the files.
    Map,
}

/// Every setting that Doma knows, those of `hardware.toml` included.
static SHAPES: LazyLock<BTreeMap<Vec<String>, Shape>> = LazyLock::new(|| {
    let schema = Schema::current();
    let entries = schema.profile.iter().chain(&schema.hardware);
    entries
        .map(|entry| {
            let shape = match &entry.value {
                // The first server is asked first, so the order counts and the list is one value.
                _ if entry.key == "network.dns" => Shape::Whole,
                Kind::List { identity, .. } => Shape::List(identity.as_deref()),
                Kind::Map { .. } => Shape::Map,
                _ => Shape::Whole,
            };
            (entry.key.split('.').map(str::to_owned).collect(), shape)
        })
        .collect()
});

/// Says how files belong together and not how the desktop is, so it is part of no change of its own.
const IMPORTS: &str = "imports";

fn shape(path: &[String]) -> Shape {
    SHAPES.get(path).copied().unwrap_or(Shape::Whole)
}

/// All parts of a file. `None` if it isn't TOML.
pub(crate) fn parts(text: &str) -> Option<Parts> {
    text.parse::<DocumentMut>().ok().map(|doc| of(&doc))
}

fn of(doc: &DocumentMut) -> Parts {
    let mut parts = Parts::new();
    for (path, shape) in SHAPES.iter() {
        let Some(item) = find(doc.as_table(), path) else {
            continue;
        };
        let address = |item| Address {
            path: path.clone(),
            item,
        };
        match shape {
            Shape::List(identity) if is_list(item) => {
                for (name, value) in items(item, path, *identity) {
                    parts.insert(address(Some(name)), value);
                }
            }
            Shape::Map if item.is_table_like() => {
                for (name, value) in item.as_table_like().into_iter().flat_map(|t| t.iter()) {
                    parts.insert(address(Some(name.into())), json(value));
                }
            }
            _ => {
                parts.insert(address(None), json(item));
            }
        }
    }
    unknown(doc.as_table(), &mut Vec::new(), &mut parts);
    parts
}

/// Settings that this Doma doesn't know. They belong to the owner like all others and must not get lost.
fn unknown(table: &dyn TableLike, path: &mut Vec<String>, parts: &mut Parts) {
    for (key, item) in table.iter() {
        path.push(key.into());
        let known = SHAPES.contains_key(path) || *path == [IMPORTS];
        if !known && !item.is_none() {
            // A section such as `[night-light]` leads to settings that are known, and may hold others.
            match item.as_table_like() {
                Some(table) if !table.is_empty() => unknown(table, path, parts),
                // A header with nothing below it says nothing.
                Some(_) if item.is_table() => {}
                _ => {
                    let address = Address {
                        path: path.clone(),
                        item: None,
                    };
                    parts.insert(address, json(item));
                }
            }
        }
        path.pop();
    }
}

/// The files that this one imports, as it names them.
pub(crate) fn imports(text: &str) -> Vec<String> {
    let Ok(doc) = text.parse::<DocumentMut>() else {
        return Vec::new();
    };
    let imports = doc.get(IMPORTS).and_then(Item::as_array);
    imports
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn find<'t>(table: &'t dyn TableLike, path: &[String]) -> Option<&'t Item> {
    let (first, rest) = path.split_first()?;
    let item = table.get(first).filter(|i| !i.is_none())?;
    if rest.is_empty() {
        Some(item)
    } else {
        find(item.as_table_like()?, rest)
    }
}

/// What a text says at a key that is written as in TOML: `app.blender.address."*.blender.org"`. This finds whole tables, too, which are no
/// [`Address`].
pub(crate) fn value_at(text: &str, key: &str) -> Option<Json> {
    let doc = text.parse::<DocumentMut>().ok()?;
    let path = toml_edit::Key::parse(key).ok()?;
    let path: Vec<String> = path.iter().map(|key| key.get().into()).collect();
    find(doc.as_table(), &path).map(json)
}

fn is_list(item: &Item) -> bool {
    item.is_array() || item.is_array_of_tables()
}

fn items(list: &Item, path: &[String], identity: Option<&str>) -> Vec<(String, Json)> {
    let values: Vec<Json> = match list {
        Item::ArrayOfTables(tables) => tables.iter().map(table_json).collect(),
        Item::Value(Value::Array(values)) => values.iter().map(value_json).collect(),
        _ => Vec::new(),
    };
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .map(|value| {
            let mut name = name_of(&value, path, identity);
            // The same twice is a mistake that the owner hasn't corrected yet. Both have to be reachable until then.
            while !seen.insert(name.clone()) {
                name.push_str(" (again)");
            }
            (name, value)
        })
        .collect()
}

fn name_of(value: &Json, path: &[String], identity: Option<&str>) -> String {
    let plain = |value: &Json| match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    };
    match (value, identity) {
        (Json::Object(fields), Some(identity)) if fields.contains_key(identity) => {
            let name = plain(&fields[identity]);
            if path == ["shortcut"] {
                // `super + b` and `Super+B` are the same keys.
                canonical_keys(&name).unwrap_or(name)
            } else {
                name
            }
        }
        // `startup` has either of two fields.
        (Json::Object(fields), None) if fields.len() == 1 => {
            let fields = fields.iter().map(|(k, v)| format!("{k}.{}", plain(v)));
            fields.collect()
        }
        _ => plain(value),
    }
}

fn json(item: &Item) -> Json {
    match item {
        Item::None => Json::Null,
        Item::Value(value) => value_json(value),
        Item::Table(table) => table_json(table),
        Item::ArrayOfTables(tables) => Json::Array(tables.iter().map(table_json).collect()),
    }
}

fn table_json(table: &Table) -> Json {
    fields_json(table)
}

fn fields_json(table: &dyn TableLike) -> Json {
    let fields = table.iter().filter(|(_, item)| !item.is_none());
    // Sorted, so that the order in the file makes no difference.
    let fields: BTreeMap<String, Json> = fields.map(|(k, v)| (k.into(), json(v))).collect();
    Json::Object(Map::from_iter(fields))
}

fn value_json(value: &Value) -> Json {
    match value {
        Value::String(text) => Json::String(text.value().clone()),
        Value::Integer(number) => (*number.value()).into(),
        // Not a number, or endless: as it is written.
        Value::Float(number) => serde_json::Number::from_f64(*number.value())
            .map_or_else(|| Json::String(number.value().to_string()), Json::Number),
        Value::Boolean(yes) => Json::Bool(*yes.value()),
        Value::Datetime(time) => Json::String(time.value().to_string()),
        Value::Array(values) => Json::Array(values.iter().map(value_json).collect()),
        Value::InlineTable(table) => fields_json(table),
    }
}

/// `target` with these parts as they are in `source`: set, changed or gone. `None` if they can't be told apart from the
/// rest, or if one of the two isn't TOML.
pub(crate) fn take<'a>(
    target: &str,
    source: &str,
    addresses: impl IntoIterator<Item = &'a Address>,
) -> Option<String> {
    let mut to: DocumentMut = target.parse().ok()?;
    let from: DocumentMut = source.parse().ok()?;
    let (mut wanted, there) = (of(&to), of(&from));
    spread(to.as_table_mut());
    for address in addresses {
        match there.get(address) {
            Some(value) => {
                set(&mut to, &from, address)?;
                wanted.insert(address.clone(), value.clone());
            }
            None if wanted.contains_key(address) => {
                remove(&mut to, &from, address)?;
                wanted.remove(address);
            }
            None => {}
        }
    }
    let text = to.to_string();
    (parts(&text)? == wanted).then_some(text)
}

/// The distance between two headers of a file, so that others fit in between.
const APART: isize = 1 << 20;

/// Tables remember where they stand in the file. This makes room between them.
fn spread(table: &mut Table) {
    if let Some(position) = table.position() {
        table.set_position(Some(position.saturating_mul(APART)));
    }
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(table) => spread(table),
            Item::ArrayOfTables(tables) => tables.iter_mut().for_each(spread),
            _ => {}
        }
    }
}

/// Every header with its position in the file. An item of a list is told apart from the others by what it says.
fn headers(table: &Table, path: &str, found: &mut Vec<(isize, String)>) {
    for (key, item) in table.iter() {
        let path = format!("{path}.{key}");
        match item {
            Item::Table(table) => {
                if let Some(position) = table.position() {
                    found.push((position, path.clone()));
                }
                headers(table, &path, found);
            }
            Item::ArrayOfTables(tables) => {
                for table in tables {
                    let path = format!("{path}[{}]", table_json(table));
                    if let Some(position) = table.position() {
                        found.push((position, path.clone()));
                    }
                    headers(table, &path, found);
                }
            }
            _ => {}
        }
    }
}

/// Where a header from another state of the file belongs: behind the same one as there.
fn position(to: &DocumentMut, from: &DocumentMut, there: Option<isize>) -> Option<isize> {
    let (mut here, mut before) = (Vec::new(), Vec::new());
    headers(to.as_table(), "", &mut here);
    headers(from.as_table(), "", &mut before);
    before.retain(|(position, _)| there.is_none_or(|there| *position < there));
    before.sort();
    let same = before.iter().rev().find_map(|(_, header)| {
        let same = here.iter().find(|(_, other)| other == header);
        same.map(|(position, _)| *position)
    });
    let first = here.iter().map(|(position, _)| *position).min();
    Some(match (same, first) {
        (Some(same), _) => same + 1,
        (None, Some(first)) => first - 1,
        (None, None) => 1,
    })
}

fn set(to: &mut DocumentMut, from: &DocumentMut, address: &Address) -> Option<()> {
    let path = &address.path;
    let there = find(from.as_table(), path)?;
    match (shape(path), &address.item) {
        (Shape::List(identity), Some(name)) => {
            let names = |list: &Item| -> Vec<String> {
                let items = items(list, path, identity).into_iter();
                items.map(|(name, _)| name).collect()
            };
            let (key, parents) = path.split_last()?;
            let names_there = names(there);
            let at = names_there.iter().position(|n| n == name)?;
            let new_position = match there {
                Item::ArrayOfTables(tables) => {
                    position(to, from, tables.get(at).and_then(Table::position))
                }
                _ => None,
            };
            let parent = parent(to, from, parents)?;
            if parent.get(key).is_none_or(Item::is_none) {
                let empty = match there {
                    Item::ArrayOfTables(_) => Item::ArrayOfTables(ArrayOfTables::new()),
                    Item::Value(Value::Array(array)) => {
                        let mut empty = array.clone();
                        empty.clear();
                        Item::Value(Value::Array(empty))
                    }
                    _ => return None,
                };
                insert(parent, from, path, empty)?;
            }
            let list = parent.get_mut(key)?;
            let names_here = names(list);
            // It has another value now. The new one goes where the old one was.
            let old = names_here.iter().position(|n| n == name);
            let place = old.unwrap_or_else(|| {
                let mut before = names_there[..at].iter().rev();
                let same = |other: &String| names_here.iter().position(|n| n == other);
                match before.find_map(same) {
                    Some(before) => before + 1,
                    None => names_there[at + 1..]
                        .iter()
                        .find_map(same)
                        .unwrap_or(names_here.len()),
                }
            });
            match list {
                Item::ArrayOfTables(tables) => {
                    let mut table = match there {
                        Item::ArrayOfTables(from) => from.get(at)?.clone(),
                        Item::Value(Value::Array(from)) => {
                            Item::Value(from.get(at)?.clone()).into_table().ok()?
                        }
                        _ => return None,
                    };
                    match old {
                        Some(old) => {
                            table.set_position(tables.get(old)?.position());
                            tables.replace(old, table);
                        }
                        None => {
                            // The blank line that separates it from the one above.
                            if table.decor().prefix().is_none_or(is_empty) {
                                table.decor_mut().set_prefix("\n");
                            }
                            table.set_position(new_position);
                            tables.insert(place, table);
                        }
                    }
                }
                Item::Value(Value::Array(array)) => {
                    let value = match there {
                        Item::Value(Value::Array(from)) => from.get(at)?.clone(),
                        Item::ArrayOfTables(from) => {
                            Value::InlineTable(from.get(at)?.clone().into_inline_table())
                        }
                        _ => return None,
                    };
                    match old {
                        Some(old) => {
                            array.replace(old, value);
                        }
                        None => insert_value(array, place, value),
                    }
                }
                _ => return None,
            }
        }
        (Shape::Map, Some(name)) => {
            let item = there.as_table_like()?.get(name)?.clone();
            let full: Vec<String> = path.iter().chain([name]).cloned().collect();
            let item = placed(to, from, item);
            insert(parent(to, from, path)?, from, &full, item)?;
        }
        _ => {
            let parents = path.split_last()?.1;
            let item = placed(to, from, there.clone());
            insert(parent(to, from, parents)?, from, path, item)?;
        }
    }
    Some(())
}

/// Gives a table that comes from another state of the file its place in this one.
fn placed(to: &DocumentMut, from: &DocumentMut, mut item: Item) -> Item {
    if let Item::Table(table) = &mut item {
        table.set_position(position(to, from, table.position()));
    }
    item
}

/// A partial commit visits settings by address. Put a new key before the next key that is already
/// there, so the version keeps the order on disk. Existing keys stay in place.
fn insert(
    table: &mut dyn TableLike,
    from: &DocumentMut,
    path: &[String],
    item: Item,
) -> Option<()> {
    let (name, parents) = path.split_last()?;
    let source: &dyn TableLike = match parents {
        [] => from.as_table(),
        parents => find(from.as_table(), parents)?.as_table_like()?,
    };
    let key = source.key(name)?;
    match table.entry_format(key) {
        Entry::Occupied(mut old) => {
            old.insert(item);
        }
        Entry::Vacant(new) => {
            new.insert(item);
            let next = source
                .iter()
                .skip_while(|(k, _)| *k != name)
                .skip(1)
                .find(|(k, _)| table.contains_key(k));
            if let Some((next, _)) = next {
                // TableLike can only append. Carry the following keys with their own formatting.
                let tail: Vec<Key> = table
                    .iter()
                    .skip_while(|(k, _)| *k != next)
                    .take_while(|(k, _)| *k != name)
                    .filter_map(|(k, _)| table.key(k).cloned())
                    .collect();
                for key in tail {
                    let value = table.remove(key.get())?;
                    table.entry_format(&key).or_insert(value);
                }
            }
        }
    }
    Some(())
}

/// The table at this path. Missing ones are created the way they are written in the other state of the file.
fn parent<'t>(
    to: &'t mut DocumentMut,
    from: &DocumentMut,
    path: &[String],
) -> Option<&'t mut dyn TableLike> {
    for end in 1..=path.len() {
        let path = &path[..end];
        if find(to.as_table(), path).is_some() {
            continue;
        }
        let mut empty = find(from.as_table(), path)?.clone();
        match &mut empty {
            Item::Table(table) => table.clear(),
            Item::Value(Value::InlineTable(table)) => table.clear(),
            _ => return None,
        }
        let empty = placed(to, from, empty);
        let above = descend(to.as_table_mut(), &path[..end - 1])?;
        insert(above, from, path, empty)?;
    }
    descend(to.as_table_mut(), path)
}

fn descend<'t>(table: &'t mut dyn TableLike, path: &[String]) -> Option<&'t mut dyn TableLike> {
    match path.split_first() {
        None => Some(table),
        Some((first, rest)) => descend(table.get_mut(first)?.as_table_like_mut()?, rest),
    }
}

fn is_empty(text: &RawString) -> bool {
    text.as_str().is_some_and(str::is_empty)
}

fn text(raw: Option<&RawString>) -> String {
    raw.and_then(RawString::as_str).unwrap_or_default().into()
}

/// Adds a value without disturbing the others. In a list with one entry per line, it gets a line of its own.
fn insert_value(array: &mut Array, at: usize, mut value: Value) {
    let neighbour = array.get(at.saturating_sub(1)).or_else(|| array.get(0));
    if let Some(neighbour) = neighbour {
        let prefix = text(neighbour.decor().prefix());
        match prefix.rfind('\n') {
            // Its own comments come along, but not one that stands behind the entry above.
            Some(line) => {
                let own = text(value.decor().prefix());
                let own = own.find('\n').map(|line| own[line..].to_owned());
                value
                    .decor_mut()
                    .set_prefix(own.unwrap_or_else(|| prefix[line..].into()));
            }
            None => value.decor_mut().set_prefix(if at == 0 { "" } else { " " }),
        }
        value.decor_mut().set_suffix("");
    }
    if at == array.len() && at > 0 {
        // Without a comma at the end, the last line break belongs to the last entry. It isn't the last any more.
        let last = array.get_mut(at - 1).map(|last| {
            let suffix = text(last.decor().suffix());
            last.decor_mut().set_suffix("");
            suffix
        });
        if let Some(suffix) = last.filter(|s| !s.is_empty()) {
            array.set_trailing(suffix);
        }
    }
    if at == 0 && !array.is_empty() && !text(value.decor().prefix()).contains('\n') {
        // `["a"]` becomes `["new", "a"]`.
        if let Some(first) = array.get_mut(0)
            && first.decor().prefix().is_none_or(is_empty)
        {
            first.decor_mut().set_prefix(" ");
        }
    }
    array.insert_formatted(at, value);
}

/// Takes a value out, and the comments above and behind it. A comment behind the entry before it stays.
fn remove_value(array: &mut Array, at: usize) {
    let removed = array.remove(at);
    let before = text(removed.decor().prefix());
    // What follows an entry on its line, comments included, is the beginning of what comes next.
    let kept = |after: String| match (before.find('\n'), after.find('\n')) {
        (Some(end), Some(start)) => format!("{}{}", &before[..end], &after[start..]),
        _ if at == 0 => after.trim_start_matches([' ', '\t']).into(),
        _ => after,
    };
    if let Some(next) = array.get_mut(at) {
        let after = text(next.decor().prefix());
        next.decor_mut().set_prefix(kept(after));
    } else if array.trailing_comma() {
        let after = text(Some(array.trailing()));
        array.set_trailing(kept(after));
    } else if let Some(last) = at.checked_sub(1).and_then(|last| array.get_mut(last)) {
        let suffix = text(removed.decor().suffix());
        last.decor_mut().set_suffix(suffix);
    }
}

fn remove(to: &mut DocumentMut, from: &DocumentMut, address: &Address) -> Option<()> {
    let path = &address.path;
    let (key, parents) = path.split_last()?;
    match (shape(path), &address.item) {
        (Shape::List(identity), Some(name)) => {
            let parent = descend(to.as_table_mut(), parents)?;
            let list = parent.get_mut(key)?;
            let names = items(list, path, identity);
            let at = names.iter().position(|(n, _)| n == name)?;
            let left = names.len() - 1;
            match list {
                Item::ArrayOfTables(tables) => {
                    tables.remove(at);
                }
                Item::Value(Value::Array(array)) => remove_value(array, at),
                _ => return None,
            }
            let gone_there = find(from.as_table(), path).is_none();
            if left == 0 && (gone_there || list.is_array_of_tables()) {
                parent.remove(key);
            }
        }
        (Shape::Map, Some(name)) => {
            descend(to.as_table_mut(), path)?.remove(name)?;
        }
        _ => {
            descend(to.as_table_mut(), parents)?.remove(key)?;
        }
    }
    // Sections that were only there for it.
    for end in (1..=path.len()).rev() {
        let path = &path[..end];
        let empty = find(to.as_table(), path)
            .and_then(Item::as_table_like)
            .is_some_and(TableLike::is_empty);
        if empty && find(from.as_table(), path).is_none() {
            let (key, parents) = path.split_last()?;
            descend(to.as_table_mut(), parents)?.remove(key);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same file before and after, in the ways people write TOML.
    const PAIRS: &[(&str, &str)] = &[
        // One entry per line, as Doma writes it, with comments.
        (
            "# top\nname = \"a\"\n\n[software]\n# mine\napps = [\n  \"a\", # about a\n  # about b\n  \"b\",\n  \"c\", # about c\n]\n\n[services]\nprinting = true # yes\n",
            "# top\nname = \"b\"\n\n[software]\n# mine\napps = [\n  \"a\", # about a\n  \"x\", # about x\n  \"c\", # about c\n  \"d\",\n]\n\n[services]\nbluetooth = false\n",
        ),
        // On one line, and without a comma at the end.
        (
            "[software]\napps = [\"a\", \"b\"]\n",
            "[software]\napps = [\"z\", \"b\", \"c\"]\n[keep]\nfolders = [\n  \"~/a\",\n  \"~/b\"\n]\n",
        ),
        // Shortcuts, written as sections, with others around them.
        (
            "[[shortcut]]\nkeys = \"Super+A\"\nopen = \"a\"\n\n[night-light]\non = true\n",
            "[appearance]\nwallpaper = { file = \"b.jpg\" }\n\n[[shortcut]]\nkeys = \"Super+B\"\nopen = \"b\"\n\n# about a\n[[shortcut]]\nkeys = \"Super+A\"\nrun = \"a\"\n\n[[shortcut]]\nkeys = \"Super+C\"\nopen = \"c\"\n\n[night-light]\non = true\nwarmth = 3000\n",
        ),
        // The same settings in other spellings.
        (
            "software.apps = [\"a\"]\nshortcut = [{ keys = \"Super+A\", open = \"a\" }]\nservices.printing = true\n",
            "[software]\napps = [\n  \"a\",\n  \"b\",\n]\n\n[[shortcut]]\nkeys = \"Super+A\"\nopen = \"b\"\n\n[[shortcut]]\nkeys = \"Super+B\"\nopen = \"b\"\n",
        ),
        (
            "[appearance.wallpaper]\nfile = \"a.jpg\"\nfit = \"tile\"\n\n[files.\"~/a.b\"]\ninclude = true\n",
            "[appearance]\nwallpaper = { file = \"a.jpg\", fit = \"fill\" }\n\n[files]\n\"~/a.b\" = { include = false }\n\"~/c\" = { include = true, encrypted = true }\n",
        ),
        // Something that only a newer Doma knows, and nothing at all.
        (
            "",
            "[new-things]\nvalue = 1\nmore = { deep = [1, 2.5] }\n\n[new-things.sub]\nx = 1979-05-27\n",
        ),
        (
            "[storage]\nversions-days = 7\ncleared-days = 7\n\n[[wifi]]\nname = \"Home\"\n",
            "",
        ),
    ];

    #[test]
    fn any_selection_of_changes_can_be_taken() {
        for (old, new) in PAIRS {
            for (old, new) in [(old, new), (new, old)] {
                let (before, after) = (parts(old).unwrap(), parts(new).unwrap());
                let all: BTreeSet<&Address> = before.keys().chain(after.keys()).collect();
                let changed: Vec<&Address> = all
                    .into_iter()
                    .filter(|a| before.get(a) != after.get(a))
                    .collect();
                assert!((1..12).contains(&changed.len()), "{}", changed.len());
                for selection in 0..1u32 << changed.len() {
                    let picked = changed.iter().enumerate();
                    let picked: Vec<&Address> = picked
                        .filter(|(at, _)| selection & (1 << at) != 0)
                        .map(|(_, address)| *address)
                        .collect();
                    // `take` compares by itself and says `None` if it went wrong.
                    let text = take(old, new, picked.iter().copied());
                    let text = text.unwrap_or_else(|| panic!("{picked:#?} of\n{old}\nto\n{new}"));
                    let left = parts(&text).unwrap();
                    let open = changed
                        .iter()
                        .filter(|a| left.get(a) != after.get(a))
                        .count();
                    assert_eq!(open, changed.len() - picked.len());
                }
            }
        }
    }

    fn some(old: &str, new: &str, items: &[&str]) -> String {
        let addresses: Vec<Address> = items
            .iter()
            .map(|item| Address::item("software.apps", item))
            .collect();
        take(old, new, &addresses).unwrap()
    }

    #[test]
    fn comments_stay_with_what_they_are_about() {
        let old = "[software]\napps = [\n  \"a\", # about a\n  \"b\", # about b\n  \"c\",\n]\n";
        let new = "[software]\napps = [\n  \"a\", # about a\n  \"c\",\n  \"d\",\n  \"e\",\n]\n";
        assert_eq!(
            some(old, new, &["b"]),
            "[software]\napps = [\n  \"a\", # about a\n  \"c\",\n]\n"
        );
        assert_eq!(
            some(old, new, &["e"]),
            "[software]\napps = [\n  \"a\", # about a\n  \"b\", # about b\n  \"c\",\n  \"e\",\n]\n"
        );
        assert_eq!(some(old, new, &["b", "d", "e"]), new);
        let one_line = "[software]\napps = [\"a\", \"b\"]\n";
        assert_eq!(
            some(one_line, "[software]\napps = [\"b\"]\n", &["a"]),
            "[software]\napps = [\"b\"]\n"
        );
        assert_eq!(some(one_line, "", &["a", "b"]), "");
    }

    #[test]
    fn partial_commit_keeps_the_order_of_new_settings() {
        let away = "[away]\npassword = 20\n# My wait\npicture = 15\ndisplays-off = 30\n";
        let source = format!("[open-with]\n\"application/zip\" = \"archive\"\n{away}");
        let selected = parts(away).unwrap();
        for old in ["", "[away]\ndisplays-off = 30\n"] {
            let before = parts(old).unwrap();
            let picked = selected.keys().filter(|key| !before.contains_key(*key));
            assert_eq!(take(old, &source, picked).unwrap(), away);
        }
    }

    #[test]
    fn a_new_section_goes_where_it_was() {
        let old = "[a]\nx = 1\n\n[c]\nx = 1\n";
        let new = "[a]\nx = 1\n\n[b]\nx = 1\n\n[c]\nx = 2\n";
        let b = Address {
            path: vec!["b".into(), "x".into()],
            item: None,
        };
        assert_eq!(
            take(old, new, [&b]).unwrap(),
            "[a]\nx = 1\n\n[b]\nx = 1\n\n[c]\nx = 1\n"
        );
    }

    #[test]
    fn what_is_no_toml_has_no_parts() {
        assert_eq!(parts("a = = b"), None);
        assert_eq!(take("a = = b", "", []), None);
        assert_eq!(take("", "[x", []), None);
    }
}
