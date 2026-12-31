//! What `op` makes of an entry that it changes or makes: with arguments, which leave everything else alone, and with JSON, which puts the
//! entry together anew.

use super::shown::{KINDS, TYPES, category, list, text};
use super::{Item, now, number};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The number at the end of the program, and the sentence.
pub(super) type Refused = (u8, String);

fn no<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err((1, why.into()))
}

/// `[section.]field[[type]][=value]`
struct Assignment {
    section: Option<String>,
    field: String,
    kind: Option<String>,
    value: Option<String>,
}

fn parse(argument: &str) -> Option<Assignment> {
    let mut parts = vec![String::new()];
    let mut kind = None;
    let mut letters = argument.char_indices();
    let mut value = None;
    while let Some((at, letter)) = letters.next() {
        match letter {
            '\\' => parts.last_mut()?.push(letters.next()?.1),
            '.' if parts.len() == 1 => parts.push(String::new()),
            '[' => {
                let end = argument[at..].find(']')? + at;
                kind = Some(argument[at + 1..end].to_owned());
                value = match &argument[end + 1..] {
                    "" => None,
                    rest => Some(rest.strip_prefix('=')?.to_owned()),
                };
                break;
            }
            '=' => {
                value = Some(argument[at + 1..].to_owned());
                break;
            }
            letter => parts.last_mut()?.push(letter),
        }
    }
    if kind.is_none() && value.is_none() {
        return None;
    }
    let field = parts.pop()?;
    let section = parts.pop();
    Some(Assignment {
        section,
        field,
        kind,
        value,
    })
    .filter(|new| !new.field.is_empty())
}

/// All arguments, or nothing. The numbers of the sentences count from 1.
pub(super) fn assign(item: &mut Item, arguments: &[String]) -> Result<(), Refused> {
    for (argument, number) in arguments.iter().zip(1..) {
        let Some(new) = parse(argument) else {
            return no(format!(
                "Failed to edit item: assignment statement number {number} is not formatted correctly. Use: \
                 [<section>.]<field>[[fieldType]]=<value>. Nothing changed."
            ));
        };
        one(item, new, number)?;
    }
    Ok(())
}

fn one(item: &mut Item, new: Assignment, number: usize) -> Result<(), Refused> {
    let value = new.value.as_deref().unwrap_or_default();
    if new.section.is_none() && new.kind.is_none() {
        let of_a_login = item.template_uuid == "001";
        match new.field.as_str() {
            "notesPlain" => {
                item.details["notesPlain"] = json!(value);
                return Ok(());
            }
            "password" if of_a_login || item.template_uuid == "005" => {
                set_password(item, value);
                return Ok(());
            }
            "username" if of_a_login => {
                set_login_field(item, "username", "T", value);
                return Ok(());
            }
            _ => {}
        }
    }
    let there = find(item, &new);
    if there.len() > 1 {
        let section = new.section.as_ref().map(|name| format!("{name}."));
        let name = format!("{}{}", section.unwrap_or_default(), new.field);
        let mut why = format!(
            "The item has more than one \"{name}\" field. Include the section name to specify which field to modify: \
             '<section>.<field>=<value>'. Alternatively, specify the field by its id:"
        );
        for (section, field) in there {
            let sections = list(&item.details, "sections");
            let id = text(&list(&sections[section], "fields")[field], "n");
            why += &format!("\n\t- for the field \"{name}\": {id}");
        }
        return no(why);
    }
    let kind = match new.kind.as_deref() {
        None => None,
        Some("delete") => {
            if let Some((section, field)) = there.first().copied() {
                remove(item, section, field);
            }
            return Ok(());
        }
        Some("password") => Some("concealed"),
        Some("text") => Some("string"),
        Some("url") => Some("URL"),
        Some("monthYear") => Some("monthYear"),
        Some("otp") => Some("concealed"),
        Some(same @ ("email" | "date" | "phone")) => Some(same),
        Some(other) => {
            return no(format!(
                "Failed to edit item: assignment statement number {number} is not formatted correctly - \"{other}\" is not a supported \
                 field type. Use: [<section>.]<field>[[fieldType]]=<value>. Nothing changed."
            ));
        }
    };
    let Some((section, at)) = there.first().copied() else {
        let kind = kind.unwrap_or("concealed");
        let value = typed(kind, value, &new.field)?;
        let id = match new.kind.as_deref() {
            Some("otp") => format!("TOTP_{}", super::number()),
            _ => super::number(),
        };
        let field = json!({"k": kind, "n": id, "t": new.field, "v": value});
        let sections = item.details["sections"].as_array_mut();
        let Some(sections) = sections else {
            return no("this entry has no sections");
        };
        let name = new.section.unwrap_or_default();
        let fits = |section: &Value| is(section, "name", "title", &name);
        let at = sections.iter().position(fits).unwrap_or_else(|| {
            let id = format!("Section_{}", super::number());
            sections.push(json!({"name": id, "title": name, "fields": []}));
            sections.len() - 1
        });
        match sections[at]["fields"].as_array_mut() {
            Some(fields) => fields.push(field),
            None => sections[at]["fields"] = json!([field]),
        }
        return Ok(());
    };
    let in_a_section = !text(&item.details["sections"][section], "name").is_empty();
    let field = &mut item.details["sections"][section]["fields"][at];
    let kind = kind.unwrap_or_else(|| text(field, "k")).to_owned();
    let label = text(field, "t").to_owned();
    let was_secret = text(field, "k") == "concealed";
    let old = text(field, "v").to_owned();
    field["k"] = json!(kind);
    if new.value.is_some() {
        field["v"] = typed(&kind, value, &label)?;
    }
    // It only remembers those that come with the kind of entry, such as `credential`. They are in a section without a name.
    if was_secret && !in_a_section && !old.is_empty() && old != value {
        remember(item, &old);
    }
    if item.template_uuid == "002" && !value.is_empty() && new.field == "ccnum" {
        let ends = (value.get(..4), value.get(value.len().saturating_sub(4)..));
        let (first, last) = (ends.0.unwrap_or_default(), ends.1.unwrap_or_default());
        item.overview["ainfo"] = json!(format!("{first} **** {last}"));
    }
    Ok(())
}

fn is(value: &Value, id: &str, label: &str, name: &str) -> bool {
    text(value, id) == name || text(value, label) == name
}

/// Where the fields are that somebody means.
fn find(item: &Item, new: &Assignment) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for (section, at) in list(&item.details, "sections").iter().zip(0..) {
        let name = new.section.as_deref();
        if name.is_some_and(|name| !is(section, "name", "title", name)) {
            continue;
        }
        for (field, place) in list(section, "fields").iter().zip(0..) {
            if is(field, "n", "t", &new.field) {
                found.push((at, place));
            }
        }
    }
    found
}

/// A section without fields goes, too.
fn remove(item: &mut Item, section: usize, field: usize) {
    let Some(sections) = item.details["sections"].as_array_mut() else {
        return;
    };
    if let Some(fields) = sections[section]["fields"].as_array_mut() {
        fields.remove(field);
        if fields.is_empty() {
            sections.remove(section);
        }
    }
}

/// The value as 1Password keeps it.
fn typed(kind: &str, value: &str, label: &str) -> Result<Value, Refused> {
    match kind {
        "date" if value.is_empty() => Ok(Value::Null),
        "date" => day(value).map(|day| json!(day)),
        "monthYear" => {
            let digits: String = value.chars().filter(|c| *c != '/').collect();
            match digits.parse::<u32>() {
                Ok(month) if digits.len() == 6 => Ok(json!(month)),
                _ => no("values for field type monthYear must be YYYYMM or YYYY/MM"),
            }
        }
        "address" => no(format!(
            "Nothing changed. Couldn't set the value for \"{label}\" because address fields aren't supported yet."
        )),
        kind if TYPES.iter().all(|(own, _)| *own != kind) => no(format!(
            "Nothing changed. Couldn't set the value for \"{label}\" because unknown field types aren't supported yet."
        )),
        _ => Ok(json!(value)),
    }
}

fn day(value: &str) -> Result<i64, Refused> {
    if let Ok(seconds) = value.parse::<i64>() {
        return Ok(seconds);
    }
    let day = value.parse::<Date>().ok();
    let start = day.and_then(|day| day.at(0, 0, 0, 0).to_zoned_datetime(TimeZone::UTC).ok());
    match start {
        Some(start) => Ok(start.timestamp().as_second()),
        None => no("values for field type date must be YYYY-MM-DD or epoch time format"),
    }
}

fn remember(item: &mut Item, old: &str) {
    if !item.details["passwordHistory"].is_array() {
        item.details["passwordHistory"] = json!([]);
    }
    let seconds = jiff::Timestamp::now().as_second();
    if let Some(earlier) = item.details["passwordHistory"].as_array_mut() {
        earlier.push(json!({"value": old, "time": seconds}));
    }
}

/// The old one goes to the earlier ones.
pub(super) fn set_password(item: &mut Item, value: &str) {
    let old = if item.template_uuid == "005" {
        let old = text(&item.details, "password").to_owned();
        item.details["password"] = json!(value);
        old
    } else {
        set_login_field(item, "password", "P", value)
    };
    if !old.is_empty() && old != value {
        remember(item, &old);
        item.overview["pgrng"] = json!(false);
        item.overview["pbe"] = json!(0);
    }
    item.overview["ps"] = json!(20);
}

fn set_login_field(item: &mut Item, what: &str, kind: &str, value: &str) -> String {
    if !item.details["fields"].is_array() {
        item.details["fields"] = json!([]);
    }
    let Some(fields) = item.details["fields"].as_array_mut() else {
        return String::new();
    };
    let there = fields
        .iter_mut()
        .find(|field| text(field, "designation") == what);
    let Some(field) = there else {
        fields.push(json!({"designation": what, "name": what, "type": kind, "value": value}));
        return String::new();
    };
    let old = text(field, "value").to_owned();
    field["value"] = json!(value);
    old
}

/// The first address, and everything behind it stays.
pub(super) fn set_site(item: &mut Item, site: &str) {
    let first = json!({"l": "", "u": site});
    match item.overview["URLs"].as_array_mut() {
        Some(sites) if !sites.is_empty() => sites[0] = first,
        _ => item.overview["URLs"] = json!([first]),
    }
    item.overview["url"] = json!(site);
}

/// After every change: what stands below the name in a list.
pub(super) fn tidy(item: &mut Item) {
    if item.template_uuid == "001" {
        for (what, kind) in [("username", "T"), ("password", "P")] {
            let there = list(&item.details, "fields").iter();
            if !there
                .into_iter()
                .any(|field| text(field, "designation") == what)
            {
                set_login_field(item, what, kind, "");
            }
        }
    }
    let more = match item.template_uuid.as_str() {
        "001" => {
            let fields = list(&item.details, "fields");
            let user = fields.iter().find(|f| text(f, "designation") == "username");
            match user.map_or("", |field| text(field, "value")) {
                "" => "—".to_owned(),
                user => user.to_owned(),
            }
        }
        "003" => text(&item.details, "notesPlain")
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned(),
        "112" => String::new(),
        // The time when it was made, in the words of the program.
        "005" => {
            let made = item
                .created_at
                .parse::<jiff::Timestamp>()
                .unwrap_or_default();
            made.strftime("%a %b %e %H:%M:%S UTC %Y").to_string()
        }
        _ => text(&item.overview, "ainfo").to_owned(),
    };
    item.overview["ainfo"] = json!(more);
    // It writes down everything that it knows, also if nothing was there.
    for (name, value) in [("pbe", json!(0)), ("pgrng", json!(false))] {
        if item.overview[name].is_null() {
            item.overview[name] = value;
        }
    }
    for (name, value) in [
        ("notesPlain", json!("")),
        ("passwordHistory", json!([])),
        ("sections", json!([])),
    ] {
        if item.details[name].is_null() {
            item.details[name] = value;
        }
    }
}

/// Whether `op` would send it. It refuses an entry with anything that it doesn't know, also if only the title changes.
pub(super) fn check(item: &Item) -> Result<(), String> {
    let mut wrong = Vec::new();
    for (section, at) in list(&item.details, "sections").iter().zip(0..) {
        for (field, place) in list(section, "fields").iter().zip(0..) {
            let kind = text(field, "k");
            let path = format!("details.sections[{at}].fields[{place}]");
            if kind != "file" && TYPES.iter().all(|(own, _)| *own != kind) {
                wrong.push(format!("{path} has unsupported field type: {kind}"));
            } else if kind == "address" && !field["v"].is_object() && !field["v"].is_null() {
                wrong.push(format!(
                    "{path}.v has invalid type: \"string\". Requires one of [object] value"
                ));
            }
        }
    }
    if wrong.is_empty() {
        return Ok(());
    }
    let count = wrong.len();
    let wrong = wrong
        .iter()
        .zip(1..)
        .map(|(what, number)| format!("{{{number}. {what}}}"));
    let wrong = wrong.collect::<Vec<_>>().join(", ");
    Err(format!(
        "Couldn't validate the item: \"[ItemValidator] has found {count} errors, 0 warnings: \\nErrors:{wrong}\""
    ))
}

/// A new entry from JSON.
pub(super) fn made(json: &Value, vault: &str) -> Result<Item, Refused> {
    let wanted = text(json, "category").to_uppercase();
    let Some((template, _)) = KINDS.iter().find(|(number, _)| category(number) == wanted) else {
        let known: Vec<&str> = KINDS.iter().map(|(_, name)| *name).collect();
        return no(format!(
            "\"\" is not a recognized item category, must be one of: {}",
            known.join(", ")
        ));
    };
    let mut item = Item {
        // Whatever `id` the JSON has.
        uuid: number(),
        vault: vault.into(),
        template_uuid: (*template).into(),
        item_version: 1,
        trashed: "N".into(),
        fave_index: 0,
        created_at: now(),
        updated_at: now(),
        overview: json!({"title": "Untitled"}),
        details: json!({}),
    };
    from_json(&mut item, json)?;
    Ok(item)
}

/// Puts the details together anew. **What JSON doesn't have is gone, such as a passkey.** The overview only changes where JSON says something,
/// so it goes on saying that there is a passkey.
pub(super) fn from_json(item: &mut Item, json: &Value) -> Result<(), Refused> {
    let is_login = item.template_uuid == "001";
    let mut details = Map::new();
    let mut earlier = item.details["passwordHistory"].clone();
    if !earlier.is_array() {
        earlier = json!([]);
    }
    let old = {
        let own = list(&item.details, "fields").iter();
        let mut own = own.filter(|field| text(field, "designation") == "password");
        let login = own.next().map(|field| text(field, "value").to_owned());
        login.unwrap_or_else(|| text(&item.details, "password").to_owned())
    };
    details.insert("notesPlain".into(), json!(""));
    // By its number, and the one without a number first.
    let mut sections: BTreeMap<usize, (String, String, Vec<Value>)> = BTreeMap::new();
    sections.insert(0, Default::default());
    for (section, at) in list(json, "sections").iter().zip(1..) {
        let about = (
            text(section, "id").to_owned(),
            text(section, "label").to_owned(),
        );
        sections.insert(at, (about.0, about.1, Vec::new()));
    }
    let mut login = Vec::new();
    let mut secret = None;
    for field in list(json, "fields") {
        let value = text(field, "value");
        match text(field, "purpose") {
            "USERNAME" => login.push(json!({
                "designation": "username", "name": "username", "type": "T", "value": value,
            })),
            "PASSWORD" => {
                secret = Some(value.to_owned());
                if is_login {
                    login.push(json!({
                        "designation": "password", "name": "password", "type": "P", "value": value,
                    }));
                } else {
                    details.insert("password".into(), json!(value));
                }
            }
            "NOTES" => {
                details.insert("notesPlain".into(), json!(value));
            }
            _ => {
                let shown = text(field, "type");
                let own = TYPES.iter().find(|(_, name)| *name == shown);
                let kind = match (shown, own) {
                    ("OTP", _) => "concealed",
                    // Only the app can bring in a key. This one is a line of text and no key.
                    ("SSHKEY", _) | ("", _) => "string",
                    (_, Some((own, _))) => own,
                    (other, None) => return no(format!("{other} is not a supported field type")),
                };
                let id = match (text(field, "id"), shown) {
                    ("", "OTP") => format!("TOTP_{}", number()),
                    ("", _) => number(),
                    (id, "OTP") if !id.starts_with("TOTP_") => format!("TOTP_{id}"),
                    (id, _) => id.to_owned(),
                };
                let mut new = json!({"k": kind, "n": id, "t": text(field, "label")});
                if !value.is_empty() {
                    new["v"] = match kind {
                        "address" => json!(value),
                        kind => typed(kind, value, text(field, "label"))?,
                    };
                }
                let place = text(&field["section"], "id");
                let at = sections.iter().find(|(_, (id, ..))| id == place);
                let at = at.map_or(0, |(at, _)| *at);
                if let Some((.., fields)) = sections.get_mut(&at) {
                    fields.push(new);
                }
            }
        }
    }
    if is_login {
        details.insert("fields".into(), json!(login));
    }
    details.insert("passwordHistory".into(), earlier);
    let sections = sections.into_values().map(|(id, title, fields)| {
        let mut section = json!({"name": id, "title": title});
        if !fields.is_empty() {
            section["fields"] = json!(fields);
        }
        section
    });
    details.insert("sections".into(), Value::Array(sections.collect()));
    item.details = Value::Object(details);
    if let Some(secret) = secret.filter(|secret| *secret != old) {
        if !old.is_empty() {
            remember(item, &old);
        }
        let _ = secret;
        item.overview["ps"] = json!(20);
    }
    item.overview["pbe"] = json!(0);
    item.overview["pgrng"] = json!(false);
    if let Some(title) = json.get("title").and_then(Value::as_str) {
        item.overview["title"] = json!(title);
    }
    if json["tags"].is_array() {
        item.overview["tags"] = json["tags"].clone();
    }
    // `favorite` does nothing in there, though the answer says that it did.
    if !list(json, "urls").is_empty() {
        let mut sites = list(json, "urls").to_vec();
        sites.sort_by_key(|site| site["primary"] != json!(true));
        let sites = sites
            .iter()
            .map(|site| json!({"l": text(site, "label"), "u": text(site, "href")}));
        let sites: Vec<Value> = sites.collect();
        item.overview["url"] = sites[0]["u"].clone();
        item.overview["URLs"] = json!(sites);
    }
    Ok(())
}
