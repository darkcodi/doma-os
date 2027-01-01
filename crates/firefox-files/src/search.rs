//! Search engines: `search.json.mozlz4`, version 14. It is `mozLz40\0`, the size in four bytes, and one block of LZ4. One with only literals is
//! valid, too, so nothing here has to pack. Firefox does that at its next change.
//!
//! - Only the engines that Firefox brings (`_isConfigEngine`) and those that somebody has added by hand (`_loadPath` is `[user]`) are here. One of
//!   an extension has another ID on each computer, and one of a website can't be written down as an address.
//! - The default is only written if Firefox brings that engine. For another one, Firefox wants a checksum with a sentence that says that Firefox
//!   itself has made it. **Doma doesn't write that sentence,** so the owner has to choose such a default in Firefox.
//! - **The engine that Firefox uses now stays where it is** until another default can be written. If it were hidden or gone, Firefox would take the
//!   next one and write that down, which looks like a choice of the owner.
//! - Firefox takes a file without an engine for damaged, and drops an engine with a name that is there already. Neither is ever written.
//! - Firefox takes the engine of an extension out when somebody turns the extension off there, and never later. If Doma turns it off, the engine
//!   has to [go with it](Away), or all searches still go there.

use crate::{Trouble, Wish, json};
use doma_firefox::{
    Changes, Engine, Key, Known, OwnEngine, Part, Settings, Value, is_uuid, limits,
};
use serde_json::{Map, Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

const MAGIC: &[u8; 8] = b"mozLz40\0";
const VERSION: i64 = 14;
const SUGGESTIONS: &str = "application/x-suggestions+json";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundEngines {
    pub known: Known,
    /// The IDs of those that this Firefox brings.
    pub engines: BTreeSet<String>,
    /// The one whose engine is the default, also if the owner has chosen it themselves.
    pub extension: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WrittenEngines {
    /// `None`: nothing changes, so the file stays as it is.
    pub file: Option<Vec<u8>>,
    /// Only a click in Firefox can do these, or this Firefox doesn't have the engine.
    pub left: BTreeSet<Key>,
}

/// Extensions that go off with the same step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Away {
    pub extensions: BTreeSet<String>,
    /// The name of the engine that the owner had before one of them took over the searches.
    pub before: Option<String>,
}

pub fn read(file: Option<&[u8]>) -> FoundEngines {
    match file.map(parse).transpose() {
        Ok(Some(json)) => found(&json),
        Ok(None) => FoundEngines::default(),
        Err(_) => FoundEngines {
            known: Known::unknown(Part::Search),
            ..FoundEngines::default()
        },
    }
}

fn parse(file: &[u8]) -> Result<Json, Trouble> {
    let json = json::read(&unpack(file)?)?;
    let has_form = json["version"] == VERSION
        && json["metaData"].is_object()
        && json["engines"].as_array().is_some_and(|engines| {
            let is_one = |engine: &Json| engine.is_object() && engine["id"].is_string();
            engines.iter().all(is_one)
        });
    has_form.then_some(json).ok_or(Trouble::UnknownForm)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    Firefox,
    Person,
    Other,
}

fn whose(engine: &Json) -> Whose {
    match json::text(engine, "_loadPath") {
        _ if json::is(engine, "_isConfigEngine") => Whose::Firefox,
        Some("[user]") => Whose::Person,
        _ => Whose::Other,
    }
}

fn id(engine: &Json) -> &str {
    json::text(engine, "id").unwrap_or_default()
}

fn engines(json: &Json) -> impl Iterator<Item = &Json> {
    json["engines"].as_array().into_iter().flatten()
}

fn is_hidden(engine: &Json) -> bool {
    json::is(&engine["_metaData"], "hidden")
}

fn found(json: &Json) -> FoundEngines {
    let mut found = FoundEngines::default();
    let mut settings = Settings::new();
    let mut unknown = BTreeSet::new();
    let mut order: BTreeMap<i64, &str> = BTreeMap::new();
    for engine in engines(json).filter(|engine| whose(engine) != Whose::Other) {
        let key = Key::Engine(id(engine).into());
        let own = match whose(engine) {
            Whose::Person => match own(engine) {
                Some(own) => Some(own),
                None => {
                    unknown.insert(key);
                    continue;
                }
            },
            _ => {
                found.engines.insert(id(engine).into());
                None
            }
        };
        let meta = &engine["_metaData"];
        // Two with the same place: Firefox has numbered those that it has now, and the second one is from another country.
        if let Some(place) = meta["order"].as_i64() {
            order.entry(place).or_insert(id(engine));
        }
        let keyword = json::text(meta, "alias").filter(|alias| !alias.is_empty());
        let engine = Engine {
            own,
            keyword: keyword.map(String::from),
            hidden: is_hidden(engine),
        };
        settings.insert(key, Value::Engine(engine));
    }
    let meta = &json["metaData"];
    if json::is(meta, "useSavedOrder") {
        let order = order.into_values().map(String::from).collect();
        settings.insert(Key::EngineOrder, Value::List(order));
    }
    let of_firefox = json::text(meta, "appDefaultEngineId");
    let default = json::text(meta, "defaultEngineId").filter(|id| !id.is_empty());
    if let Some(default) = default.filter(|_| default != of_firefox) {
        let mut taken = engines(json).filter(|engine| whose(engine) != Whose::Other);
        match taken.any(|engine| id(engine) == default) {
            true => _ = settings.insert(Key::DefaultEngine, Value::Text(default.into())),
            // One of an extension or a website. Nobody else has it under this ID.
            false => {
                unknown.insert(Key::DefaultEngine);
                let engine = engines(json).find(|engine| id(engine) == default);
                let extension = engine.and_then(|engine| json::text(engine, "_extensionID"));
                found.extension = extension.map(String::from);
            }
        }
    }
    found.known = Known::of(settings);
    found.known.unknown.keys.extend(unknown);
    found
}

/// What somebody has added. `None`: an address isn't all of it, such as when the words are sent in another way.
fn own(engine: &Json) -> Option<OwnEngine> {
    let is_usual = json::text(engine, "queryCharset").is_none_or(|charset| charset == "UTF-8");
    let mut url = None;
    let mut suggestions = None;
    for one in engine["_urls"].as_array().filter(|_| is_usual)? {
        let place = match json::text(one, "type").unwrap_or("text/html") {
            "text/html" => &mut url,
            SUGGESTIONS => &mut suggestions,
            _ => return None,
        };
        if place.replace(address(one)?).is_some() {
            return None;
        }
    }
    Some(OwnEngine {
        name: json::text(engine, "_name")?.into(),
        url: url?,
        suggestions,
    })
}

/// The whole address. What a form on a website has beside the words stands on its own in the file, and Firefox puts it behind the address.
fn address(url: &Json) -> Option<String> {
    let is_get = json::text(url, "method").is_none_or(|method| method == "GET");
    let mut address = json::text(url, "template").filter(|_| is_get)?.to_owned();
    for param in url["params"].as_array().into_iter().flatten() {
        let (name, value) = (json::text(param, "name")?, json::text(param, "value")?);
        if address.contains('#') {
            return None;
        }
        address.push(if address.contains('?') { '&' } else { '?' });
        address.extend([name, "=", value]);
    }
    Some(address)
}

pub fn write(file: Option<&[u8]>, wish: &Wish, away: &Away) -> Result<WrittenEngines, Trouble> {
    let old = match file {
        Some(file) => parse(file)?,
        None => json!({"version": VERSION, "engines": [], "metaData": {}}),
    };
    let changes = &wish.plan.changes;
    let without = without(&old, away, &wish.plan.whole)?;
    let mut stays = BTreeSet::new();
    let (mut new, mut left) = loop {
        let mut changes = changes.clone();
        changes.retain(|key, _| !stays.contains(key));
        let (new, left) = changed(&without, &changes, file.is_none())?;
        let used = used_and_gone(&without, &new, &changes);
        if used.is_empty() {
            break (new, left);
        }
        stays.extend(used);
    };
    left.extend(stays);
    // Firefox would turn one of them on again by itself. A new file has only some of them, so nobody can say.
    if file.is_some() && engines(&new).all(is_hidden) {
        let search = changes.keys().filter(|key| key.part() == Part::Search);
        left.extend(search.cloned());
        new = without;
    }
    let is_empty = engines(&new).next().is_none();
    let file = match is_empty || new == old {
        true => None,
        false => Some(pack(&json::write(&new))?),
    };
    Ok(WrittenEngines { file, left })
}

/// The file without the engines of some extensions. If one of them was the default, that is again the one of the profile, or the one from before, if
/// Firefox brings it. Otherwise nothing is said, and Firefox takes its own.
fn without(json: &Json, away: &Away, whole: &Settings) -> Result<Json, Trouble> {
    let is_away = |engine: &Json| {
        let names = [
            json::text(engine, "_extensionID"),
            json::text(engine, "_loadPath").and_then(|path| path.strip_prefix("[addon]")),
        ];
        let is_one = |id: &str| away.extensions.contains(id);
        whose(engine) == Whose::Other && names.into_iter().flatten().any(is_one)
    };
    let mut new = json.clone();
    let mut gone = Vec::new();
    let mut all: Vec<Json> = Vec::new();
    for engine in engines(json) {
        match is_away(engine) {
            true => gone.push(id(engine)),
            false => all.push(engine.clone()),
        }
    }
    if gone.is_empty() {
        return Ok(new);
    }
    let is_free = |engine: &&Json| whose(engine) == Whose::Firefox && !is_hidden(engine);
    let of_profile = match whole.get(&Key::DefaultEngine) {
        Some(Value::Text(wanted)) => all.iter().find(|engine| id(engine) == wanted),
        _ => None,
    };
    let before = away.before.as_deref();
    let is_before = |engine: &&Json| before.is_some() && json::text(engine, "_name") == before;
    let default = of_profile.filter(is_free);
    let default = default.or_else(|| all.iter().find(is_before).filter(is_free));
    let default = default.map(|engine| id(engine).to_owned());
    let meta = json::inside(&mut new, "metaData")?;
    // The second one is for private windows, if they have one of their own.
    for (name, wanted) in [
        ("defaultEngineId", default.as_deref()),
        ("privateDefaultEngineId", None),
    ] {
        let has = meta.get(name).and_then(Json::as_str);
        if has.is_some_and(|has| gone.contains(&has)) {
            set_default(meta, name, wanted);
        }
    }
    new["engines"] = Json::Array(all);
    Ok(new)
}

/// Only for an engine of Firefox, because it doesn't ask for a checksum with these. `None`: the one that it takes by itself.
fn set_default(meta: &mut Map<String, Json>, name: &str, engine: Option<&str>) {
    let is_usual = meta.get("appDefaultEngineId").and_then(Json::as_str) == engine;
    match engine.filter(|_| !is_usual) {
        Some(engine) => _ = meta.insert(name.into(), engine.into()),
        None => _ = meta.shift_remove(name),
    }
    meta.shift_remove(&format!("{name}Hash"));
}

/// Engines that these changes take away from a Firefox that would still use them.
fn used_and_gone(old: &Json, new: &Json, changes: &Changes) -> Vec<Key> {
    let find =
        |json: &'_ Json, wanted: &str| engines(json).find(|one| id(one) == wanted).map(is_hidden);
    let meta = |name| json::text(&new["metaData"], name).filter(|id| !id.is_empty());
    let is_fine = |id: &&str| [old, new].iter().any(|json| find(json, id) == Some(false));
    let default = meta("defaultEngineId").filter(is_fine);
    let used = default.or_else(|| meta("appDefaultEngineId"));
    let is_used = |id: &str| match used {
        Some(used) => used == id,
        // This Firefox was never open. It has one of its own, and nobody knows which.
        None => !is_uuid(id),
    };
    let goes = |id: &str| match (find(old, id), find(new, id)) {
        (Some(false), after) => after != Some(false),
        (None, after) => after == Some(true),
        (Some(true), _) => false,
    };
    let engines = changes.keys().filter(|key| match key {
        Key::Engine(id) => is_used(id) && goes(id),
        _ => false,
    });
    engines.cloned().collect()
}

/// The file with these changes, and those that can't be.
fn changed(json: &Json, changes: &Changes, is_new: bool) -> Result<(Json, BTreeSet<Key>), Trouble> {
    let mut json = json.clone();
    let mut left = BTreeSet::new();
    let mut all: Vec<Json> = engines(&json).cloned().collect();
    // First those that go and those with another name, because a new one may have the name of one of them.
    for goes in [true, false] {
        for (key, value) in changes {
            let Key::Engine(id) = key else { continue };
            let is_done = match value {
                None if goes => take_out(&mut all, id),
                Some(Value::Engine(engine)) if !goes => put(&mut all, id, engine, is_new),
                _ => true,
            };
            if !is_done {
                left.insert(key.clone());
            }
        }
    }
    let meta = json::inside(&mut json, "metaData")?;
    match changes.get(&Key::EngineOrder) {
        Some(Some(Value::List(order))) => {
            if is_new {
                for id in order.iter().filter(|id| !is_uuid(id)) {
                    find(&mut all, id, true);
                }
            }
            sort(&mut all, order);
            meta.insert("useSavedOrder".into(), true.into());
        }
        Some(_) => {
            sort(&mut all, &[]);
            meta.shift_remove("useSavedOrder");
        }
        None => {}
    }
    match changes.get(&Key::DefaultEngine) {
        Some(Some(Value::Text(id))) => {
            let is_of_firefox = meta.get("appDefaultEngineId").and_then(Json::as_str) == Some(id);
            let engine = find(&mut all, id, is_new && !is_uuid(id));
            let is_fine =
                engine.is_some_and(|engine| whose(engine) == Whose::Firefox && !is_hidden(engine));
            if is_fine && !is_of_firefox {
                set_default(meta, "defaultEngineId", Some(id));
            } else {
                left.insert(Key::DefaultEngine);
            }
        }
        Some(_) => {
            let usual = meta.get("appDefaultEngineId").and_then(Json::as_str);
            let is_off = |engine: &Json| Some(self::id(engine)) == usual && is_hidden(engine);
            match all.iter().any(is_off) {
                true => _ = left.insert(Key::DefaultEngine),
                false => set_default(meta, "defaultEngineId", None),
            }
        }
        None => {}
    }
    json["engines"] = Json::Array(all);
    Ok((json, left))
}

/// As Firefox comes: without one that somebody has added, and with nothing special about one of Firefox.
fn take_out(all: &mut Vec<Json>, id: &str) -> bool {
    all.retain(|engine| self::id(engine) != id || whose(engine) != Whose::Person);
    match find(all, id, false) {
        Some(engine) if whose(engine) == Whose::Firefox => {
            set_meta(engine, "alias", None);
            set_meta(engine, "hidden", None);
            true
        }
        Some(_) => false,
        None => true,
    }
}

/// Puts one in as it should be. `false`: this Firefox doesn't have it, or it has another one with that name.
fn put(all: &mut Vec<Json>, id: &str, wanted: &Engine, is_new: bool) -> bool {
    let is_taken = |all: &[Json], name: &str| {
        let has = |engine: &Json| json::text(engine, "_name") == Some(name);
        all.iter()
            .any(|engine| has(engine) && self::id(engine) != id)
    };
    match &wanted.own {
        // The file has all that Firefox has. A new file can have more, and Firefox leaves out what it doesn't know.
        None if find(all, id, is_new && !is_uuid(id)).is_none() => return false,
        Some(own) if is_taken(all, &own.name) => return false,
        Some(_) if find(all, id, false).is_none() => all.push(json!({
            "id": id,
            "_name": "",
            "_loadPath": "[user]",
            "_iconMapObj": {},
            "_metaData": {},
            "_urls": [],
            "_filePath": null,
            "_definedAliases": [],
        })),
        _ => {}
    }
    let Some(engine) = find(all, id, false) else {
        return false;
    };
    match (&wanted.own, whose(engine)) {
        (Some(wanted), Whose::Person) => {
            engine["_name"] = wanted.name.as_str().into();
            let has = own(engine);
            let is_same = has
                .is_some_and(|has| has.url == wanted.url && has.suggestions == wanted.suggestions);
            if !is_same {
                let url = |address: &str| json!({"params": [], "rels": [], "template": address});
                let mut urls = vec![url(&wanted.url)];
                if let Some(suggestions) = &wanted.suggestions {
                    let mut url = url(suggestions);
                    url["type"] = SUGGESTIONS.into();
                    urls.push(url);
                }
                engine["_urls"] = urls.into();
            }
        }
        (None, Whose::Firefox) => {}
        _ => return false,
    }
    let keyword = wanted.keyword.as_deref();
    set_meta(engine, "alias", keyword.map(Json::from));
    set_meta(engine, "hidden", wanted.hidden.then_some(true.into()));
    true
}

/// `makes`: puts in one of Firefox if it isn't there. Its name is what Firefox says later.
fn find<'a>(all: &'a mut Vec<Json>, id: &str, makes: bool) -> Option<&'a mut Json> {
    if makes && !all.iter().any(|engine| self::id(engine) == id) {
        all.push(json!({"id": id, "_name": id, "_isConfigEngine": true, "_metaData": {}}));
    }
    all.iter_mut().find(|engine| self::id(engine) == id)
}

fn set_meta(engine: &mut Json, name: &str, value: Option<Json>) {
    if !engine["_metaData"].is_object() {
        engine["_metaData"] = json!({});
    }
    if let Some(meta) = engine["_metaData"].as_object_mut() {
        match value {
            Some(value) => _ = meta.insert(name.into(), value),
            None => _ = meta.shift_remove(name),
        }
    }
}

/// Gives each its place. Those that `order` doesn't name have none, and Firefox puts them behind the others.
fn sort(all: &mut [Json], order: &[String]) {
    let is_there = |wanted: &&String| all.iter().any(|engine| id(engine) == wanted.as_str());
    let order: Vec<&String> = order.iter().filter(is_there).collect();
    let mut last = order.len();
    for engine in all {
        let place = order
            .iter()
            .position(|wanted| id(engine) == wanted.as_str());
        let place = match (place, whose(engine)) {
            (Some(place), _) => Some(place + 1),
            (None, Whose::Other) if !order.is_empty() => {
                last += 1;
                Some(last)
            }
            _ => None,
        };
        set_meta(engine, "order", place.map(Json::from));
    }
}

/// What is in a `mozlz4`. It says its own size, and that is looked at first.
pub fn unpack(file: &[u8]) -> Result<Vec<u8>, Trouble> {
    let block = file.strip_prefix(MAGIC).ok_or(Trouble::UnknownForm)?;
    let (size, mut block) = block.split_first_chunk::<4>().ok_or(Trouble::Damaged)?;
    let size = u32::from_le_bytes(*size) as usize;
    if size > limits::JSON {
        return Err(Trouble::TooLarge);
    }
    let mut out = Vec::with_capacity(size);
    loop {
        let (token, rest) = block.split_first().ok_or(Trouble::Damaged)?;
        block = rest;
        let long = length(&mut block, token >> 4)?;
        let (literals, rest) = block.split_at_checked(long).ok_or(Trouble::Damaged)?;
        block = rest;
        if out.len() + long > size {
            return Err(Trouble::Damaged);
        }
        out.extend_from_slice(literals);
        // The last piece has nothing behind its literals.
        if block.is_empty() {
            let is_whole = out.len() == size;
            return is_whole.then_some(out).ok_or(Trouble::Damaged);
        }
        let (back, rest) = block.split_first_chunk::<2>().ok_or(Trouble::Damaged)?;
        block = rest;
        let back = u16::from_le_bytes(*back) as usize;
        let long = length(&mut block, token & 15)? + 4;
        if back == 0 || back > out.len() || out.len() + long > size {
            return Err(Trouble::Damaged);
        }
        // One by one, because a piece may copy what it has just written.
        for at in out.len() - back..out.len() - back + long {
            out.push(out[at]);
        }
    }
}

/// 15 means that more follows, and 255 there means that more follows again.
fn length(block: &mut &[u8], start: u8) -> Result<usize, Trouble> {
    let mut long = usize::from(start);
    let mut goes_on = start == 15;
    while goes_on {
        let (more, rest) = block.split_first().ok_or(Trouble::Damaged)?;
        *block = rest;
        long += usize::from(*more);
        goes_on = *more == 255;
    }
    Ok(long)
}

/// As one piece with only literals.
fn pack(bytes: &[u8]) -> Result<Vec<u8>, Trouble> {
    let size = u32::try_from(bytes.len()).map_err(|_| Trouble::TooLarge)?;
    if bytes.len() > limits::JSON {
        return Err(Trouble::TooLarge);
    }
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 255 + 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&size.to_le_bytes());
    match bytes.len().checked_sub(15) {
        None => out.push((bytes.len() as u8) << 4),
        Some(more) => {
            out.push(0xf0);
            out.extend(std::iter::repeat_n(255, more / 255));
            out.push((more % 255) as u8);
        }
    }
    out.extend_from_slice(bytes);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::look::Plan;
    use doma_firefox::{Changes, apply};

    const DOCS: &str = "ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e";
    const WEATHER: &str = "bbbbbbbb-1111-2222-3333-444455556666";

    /// As Firefox 162 writes it after its first start, with an engine of an extension.
    fn firefox() -> Json {
        json!({"version": 14, "engines": [
            {"id": "google", "_name": "Google", "_isConfigEngine": true, "_metaData": {}},
            {"id": "bing", "_name": "Bing", "_isConfigEngine": true, "_metaData": {}},
            {"id": "ddg", "_name": "DuckDuckGo", "_isConfigEngine": true, "_metaData": {}},
            {"id": "cccccccc-1111-2222-3333-444455556666", "_name": "Startpage", "_loadPath": "[addon]a@b", "_extensionID": "a@b",
             "_metaData": {"alias": "sp"}, "_urls": [{"params": [], "rels": [], "template": "https://startpage.example/?q={searchTerms}"}]},
        ], "metaData": {"locale": "en-US", "region": "unknown", "appDefaultEngineId": "google", "useSavedOrder": false}})
    }

    fn packed(json: &Json) -> Vec<u8> {
        pack(&json::write(json)).unwrap()
    }

    fn docs() -> Engine {
        Engine {
            own: Some(OwnEngine {
                name: "Doma docs ä".into(),
                url: "https://docs.example/find?q={searchTerms}".into(),
                suggestions: Some("https://docs.example/s?q={searchTerms}".into()),
            }),
            keyword: Some("dd".into()),
            hidden: false,
        }
    }

    fn list(ids: &[&str]) -> Value {
        Value::List(ids.iter().map(|id| id.to_string()).collect())
    }

    fn wish(changes: Changes) -> Wish {
        Wish {
            plan: Plan {
                changes,
                ..Plan::default()
            },
            ..Wish::default()
        }
    }

    /// No extension goes off.
    fn written(file: Option<&[u8]>, wish: &Wish) -> WrittenEngines {
        write(file, wish, &Away::default()).unwrap()
    }

    fn hidden() -> Engine {
        Engine {
            hidden: true,
            ..Engine::default()
        }
    }

    fn all_kinds() -> Changes {
        let engine = |engine| Some(Value::Engine(engine));
        let mut weather = docs();
        let own = weather.own.as_mut().unwrap();
        own.name = "Weather".into();
        own.suggestions = None;
        weather.keyword = None;
        weather.hidden = true;
        let keyword = Engine {
            keyword: Some("d".into()),
            ..Engine::default()
        };
        let hidden = hidden();
        Changes::from([
            (Key::Engine(DOCS.into()), engine(docs())),
            (Key::Engine(WEATHER.into()), engine(weather)),
            (Key::Engine("ddg".into()), engine(keyword)),
            (Key::Engine("bing".into()), engine(hidden)),
            (
                Key::EngineOrder,
                Some(list(&["ddg", DOCS, "google", WEATHER, "bing"])),
            ),
            (Key::DefaultEngine, Some(Value::Text("ddg".into()))),
        ])
    }

    #[test]
    fn a_firefox_that_nobody_has_touched_says_nothing() {
        let found = read(Some(&packed(&firefox())));
        assert_eq!(found.known, Known::default());
        let engines: Vec<&String> = found.engines.iter().collect();
        assert_eq!(engines, ["bing", "ddg", "google"]);
        assert_eq!(read(None), FoundEngines::default());
    }

    #[test]
    fn what_was_wished_is_what_is_read() {
        let changes = all_kinds();
        let mut wanted = Settings::new();
        apply(&mut wanted, &changes);
        for file in [None, Some(packed(&firefox()))] {
            let written = written(file.as_deref(), &wish(changes.clone()));
            assert_eq!(written.left, BTreeSet::new());
            let new = written.file.unwrap();
            assert_eq!(read(Some(&new)).known.settings, wanted);
            // The same once more changes nothing.
            let again = self::written(Some(&new), &wish(changes.clone()));
            assert_eq!(again, WrittenEngines::default());
            // And nothing at all: as Firefox comes.
            let nothing = changes.keys().map(|key| (key.clone(), None)).collect();
            let back = self::written(Some(&new), &wish(nothing));
            let back = read(back.file.as_deref());
            assert_eq!(back.known, Known::default());
        }
    }

    #[test]
    fn what_nobody_has_asked_for_stays() {
        let mut file = firefox();
        file["engines"][0]["later"] = json!({"a": [1]});
        file["later"] = 3.into();
        let new = written(Some(&packed(&file)), &wish(all_kinds()));
        let new = parse(&new.file.unwrap()).unwrap();
        assert_eq!(new["engines"][0]["later"], json!({"a": [1]}));
        assert_eq!(new["later"], 3);
        let addon = &new["engines"][3];
        assert_eq!(addon["_metaData"], json!({"alias": "sp", "order": 6}));
        assert_eq!(new["metaData"]["locale"], "en-US");
    }

    #[test]
    fn a_default_that_only_firefox_can_set_is_left() {
        let mut file = firefox();
        file["metaData"]["defaultEngineId"] = DOCS.into();
        file["metaData"]["defaultEngineIdHash"] = "3jwl".into();
        let engine = (Key::Engine(DOCS.into()), Some(Value::Engine(docs())));
        let with = |id: &str| {
            let default = (Key::DefaultEngine, Some(Value::Text(id.into())));
            wish(Changes::from([engine.clone(), default]))
        };
        // One of the person, one that isn't in this country, and one that Firefox takes by itself.
        for id in [DOCS, "qwant", "google"] {
            let new = written(Some(&packed(&file)), &with(id));
            assert_eq!(new.left, BTreeSet::from([Key::DefaultEngine]), "{id}");
            let new = parse(&new.file.unwrap()).unwrap();
            assert_eq!(new["metaData"], file["metaData"]);
        }
        let new = written(Some(&packed(&file)), &with("ddg"));
        let new = parse(&new.file.unwrap()).unwrap();
        assert_eq!(new["metaData"]["defaultEngineId"], "ddg");
        assert_eq!(new["metaData"].get("defaultEngineIdHash"), None);
    }

    #[test]
    fn a_default_of_an_extension_is_unknown() {
        let mut file = firefox();
        file["metaData"]["defaultEngineId"] = file["engines"][3]["id"].clone();
        let found = read(Some(&packed(&file)));
        assert!(found.known.unknown.has(&Key::DefaultEngine));
        assert_eq!(found.extension.as_deref(), Some("a@b"));
        // Firefox writes this if somebody chooses the one that it takes anyway.
        for id in ["google", ""] {
            file["metaData"]["defaultEngineId"] = id.into();
            assert_eq!(read(Some(&packed(&file))).known, Known::default());
        }
    }

    #[test]
    fn what_firefox_would_drop_is_left() {
        let mut google = docs();
        google.own.as_mut().unwrap().name = "Google".into();
        let key = Key::Engine(DOCS.into());
        let file = packed(&firefox());
        let new = written(
            Some(&file),
            &wish(Changes::from([(key.clone(), Some(Value::Engine(google)))])),
        );
        assert_eq!(new.left, BTreeSet::from([key]));
        // None of them is left to search with, and Firefox would bring back the one that it takes by itself.
        let mut only = firefox();
        only["engines"].as_array_mut().unwrap().truncate(2);
        only["engines"][0]["_metaData"]["hidden"] = true.into();
        only["metaData"]["defaultEngineId"] = "gone".into();
        let hidden = Value::Engine(hidden());
        let bing = Key::Engine("bing".into());
        let hides = Changes::from([(bing.clone(), Some(hidden.clone()))]);
        let new = written(Some(&packed(&only)), &wish(hides));
        assert_eq!((new.file, new.left), (None, BTreeSet::from([bing])));
        // A country without it. The order has only what is there.
        let qwant = Changes::from([
            (Key::Engine("qwant".into()), Some(hidden)),
            (Key::EngineOrder, Some(list(&["qwant", "bing", "google"]))),
        ]);
        let new = written(Some(&file), &wish(qwant));
        assert_eq!(new.left, BTreeSet::from([Key::Engine("qwant".into())]));
        let found = read(new.file.as_deref()).known.settings;
        assert_eq!(
            found,
            Settings::from([(Key::EngineOrder, list(&["bing", "google"]))])
        );
    }

    /// Otherwise Firefox takes the next one at its start and writes that down, and then it is the default on all computers.
    #[test]
    fn the_engine_that_firefox_uses_stays_until_there_is_another_default() {
        let google = Key::Engine("google".into());
        let mut without_google = Changes::from([
            (Key::Engine(DOCS.into()), Some(Value::Engine(docs()))),
            (google.clone(), Some(Value::Engine(hidden()))),
        ]);
        // The owner has to choose their own engine here first.
        without_google.insert(Key::DefaultEngine, Some(Value::Text(DOCS.into())));
        let file = packed(&firefox());
        let new = written(Some(&file), &wish(without_google.clone()));
        let waits = BTreeSet::from([Key::DefaultEngine, google.clone()]);
        assert_eq!(new.left, waits);
        let mut new = parse(&new.file.unwrap()).unwrap();
        assert_eq!(new["engines"][0], firefox()["engines"][0]);
        assert_eq!(id(&new["engines"][4]), DOCS);
        new["metaData"]["defaultEngineId"] = DOCS.into();
        without_google.remove(&Key::DefaultEngine);
        let chosen = packed(&new);
        let new = written(Some(&chosen), &wish(without_google.clone()));
        assert_eq!(new.left, BTreeSet::new());
        let new = read(new.file.as_deref()).known.settings;
        assert_eq!(new[&google], Value::Engine(hidden()));
        // And that one doesn't go while it is the default.
        let docs = Key::Engine(DOCS.into());
        let gone = wish(Changes::from([(docs.clone(), None)]));
        let new = written(Some(&chosen), &gone);
        assert_eq!((new.file, new.left), (None, BTreeSet::from([docs])));
        // A new Firefox hasn't said yet which one it takes.
        let new = written(None, &wish(without_google.clone()));
        assert_eq!(new.left, BTreeSet::from([google.clone()]));
        let ddg = Some(Value::Text("ddg".into()));
        without_google.insert(Key::DefaultEngine, ddg);
        for file in [None, Some(file)] {
            let new = written(file.as_deref(), &wish(without_google.clone()));
            assert_eq!(new.left, BTreeSet::new());
        }
        // Back to its own, which is off.
        let mut off = firefox();
        off["engines"][0]["_metaData"]["hidden"] = true.into();
        off["metaData"]["defaultEngineId"] = "ddg".into();
        let own = wish(Changes::from([(Key::DefaultEngine, None)]));
        let new = written(Some(&packed(&off)), &own);
        assert_eq!(new.left, BTreeSet::from([Key::DefaultEngine]));
        assert_eq!(new.file, None);
    }

    /// Firefox only takes it out if somebody turns the extension off there.
    #[test]
    fn the_engine_of_an_extension_goes_with_it() {
        let mut file = firefox();
        let startpage = file["engines"][3]["id"].clone();
        for name in ["defaultEngineId", "privateDefaultEngineId"] {
            file["metaData"][name] = startpage.clone();
            file["metaData"][format!("{name}Hash")] = "3jwl".into();
        }
        file["engines"][1]["_metaData"]["hidden"] = true.into();
        let away = |before: Option<&str>| Away {
            extensions: BTreeSet::from(["a@b".into()]),
            before: before.map(String::from),
        };
        let has = |id: &str| Settings::from([(Key::DefaultEngine, Value::Text(id.into()))]);
        for (whole, before, default) in [
            (has("ddg"), Some("Google"), Some("ddg")),
            (Settings::new(), Some("DuckDuckGo"), Some("ddg")),
            // None of these can be written: Firefox takes it anyway, it is hidden, it is the owner's own, or it isn't there.
            (has("google"), None, None),
            (has("bing"), Some("Bing"), None),
            (has(DOCS), Some("Doma docs"), None),
            (Settings::new(), None, None),
        ] {
            let mut wish = wish(Changes::new());
            wish.plan.whole = whole;
            let new = write(Some(&packed(&file)), &wish, &away(before)).unwrap();
            assert_eq!(new.left, BTreeSet::new());
            let new = parse(&new.file.unwrap()).unwrap();
            assert_eq!(engines(&new).count(), 3);
            assert_eq!(json::text(&new["metaData"], "defaultEngineId"), default);
            let meta = new["metaData"].as_object().unwrap();
            assert!(!meta.contains_key("privateDefaultEngineId"));
            assert!(meta.keys().all(|name| !name.ends_with("Hash")));
            assert!(
                !read(Some(&packed(&new)))
                    .known
                    .unknown
                    .has(&Key::DefaultEngine)
            );
        }
        // The default of the owner stays, whatever else goes.
        file["metaData"]["defaultEngineId"] = DOCS.into();
        let new = write(
            Some(&packed(&file)),
            &wish(Changes::new()),
            &away(Some("Google")),
        );
        let new = parse(&new.unwrap().file.unwrap()).unwrap();
        assert_eq!(new["metaData"]["defaultEngineId"], DOCS);
        assert_eq!(new["metaData"]["defaultEngineIdHash"], "3jwl");
        // Another extension has nothing there, and the file stays.
        let mut other = away(None);
        other.extensions = BTreeSet::from(["c@d".into()]);
        let new = write(Some(&packed(&file)), &wish(Changes::new()), &other);
        assert_eq!(new, Ok(WrittenEngines::default()));
        let new = write(None, &wish(Changes::new()), &away(None));
        assert_eq!(new, Ok(WrittenEngines::default()));
    }

    #[test]
    fn an_engine_from_a_form_has_all_of_it_in_its_address() {
        let mut file = firefox();
        let engine = json!({"id": DOCS, "_name": "Library", "_loadPath": "[user]", "_metaData": {}, "_urls": [
            {"params": [{"name": "kind", "value": "book"}, {"name": "q", "value": "{searchTerms}"}], "rels": [],
             "template": "https://library.example/find"}]});
        file["engines"].as_array_mut().unwrap().push(engine);
        let key = Key::Engine(DOCS.into());
        let found = |file: &Json| read(Some(&packed(file))).known;
        let Some(Value::Engine(library)) = found(&file).settings.get(&key).cloned() else {
            panic!("it isn't there");
        };
        let own = library.own.clone().unwrap();
        assert_eq!(
            own.url,
            "https://library.example/find?kind=book&q={searchTerms}"
        );
        // Another keyword leaves it as it is.
        let mut other = library;
        other.keyword = Some("lib".into());
        let wishes = Changes::from([(key.clone(), Some(Value::Engine(other)))]);
        let new = written(Some(&packed(&file)), &wish(wishes));
        let new = parse(&new.file.unwrap()).unwrap();
        assert_eq!(new["engines"][4]["_urls"], file["engines"][4]["_urls"]);
        // An address isn't all of these.
        let mut sent = file.clone();
        sent["engines"][4]["_urls"][0]["method"] = "POST".into();
        let mut old = file.clone();
        old["engines"][4]["queryCharset"] = "windows-1252".into();
        let mut none = file.clone();
        none["engines"][4]["_urls"] = json!([]);
        for file in [sent, old, none] {
            let known = found(&file);
            assert!(known.unknown.has(&key) && known.settings.is_empty());
        }
    }

    #[test]
    fn a_block_of_firefox_can_be_unpacked() {
        // As LZ4 packs "abcabcabcabcabcabcabcabc, and then 12345".
        let block = b"\x3fabc\x03\x00\x02\xf0\x01, and then 12345";
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(block);
        assert_eq!(
            unpack(&file).unwrap(),
            b"abcabcabcabcabcabcabcabc, and then 12345"
        );
        for size in [0, 1, 14, 15, 16, 269, 270, 271, 5000] {
            let bytes: Vec<u8> = (0..size).map(|at| (at % 251) as u8).collect();
            assert_eq!(unpack(&pack(&bytes).unwrap()).unwrap(), bytes, "{size}");
        }
    }

    #[test]
    fn a_size_that_is_too_large_is_never_unpacked() {
        let mut file = packed(&firefox());
        file[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(unpack(&file), Err(Trouble::TooLarge));
        assert!(
            read(Some(&file))
                .known
                .unknown
                .parts
                .contains(&Part::Search)
        );
        // It says less than it has.
        file[8..12].copy_from_slice(&9u32.to_le_bytes());
        assert_eq!(unpack(&file), Err(Trouble::Damaged));
        let mut other = firefox();
        other["version"] = 15.into();
        assert_eq!(parse(&packed(&other)), Err(Trouble::UnknownForm));
    }

    #[test]
    fn no_byte_makes_it_fall_over() {
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(b"\x3fabc\x03\x00\x02\xf0\x01, and then 12345");
        let small = json!({"version": 14, "engines": [{"id": "a", "_loadPath": "[user]", "_name": "b", "_metaData": {"order": 1},
            "_urls": [{"template": "https://a.example/{searchTerms}"}]}], "metaData": {"useSavedOrder": true}});
        for file in [file, packed(&small)] {
            for at in 0..file.len() {
                for byte in 0..=255 {
                    let mut changed = file.clone();
                    changed[at] = byte;
                    let _ = read(Some(&changed));
                    let _ = write(Some(&changed), &wish(all_kinds()), &Away::default());
                }
            }
        }
    }
}
