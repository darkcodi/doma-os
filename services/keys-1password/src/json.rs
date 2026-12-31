//! How `op` writes an item, and how a new one gets there. **What isn't understood is an error and never a guess.**

use doma_keys::one_password::{Draft, Item, Key, Line, MARK, Piece, Sort};
use doma_keys::{Id, Secret};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

pub(crate) fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    let list = value.get(name).and_then(Value::as_array);
    list.map_or(&[], Vec::as_slice)
}

fn time(value: &Value, name: &str) -> Option<Timestamp> {
    text(value, name).parse().ok()
}

fn key(json: &Value) -> Option<Key> {
    Key::new(text(json.get("vault")?, "id"), text(json, "id"))
}

fn version(json: &Value) -> Option<u64> {
    json.get("version")?.as_u64().filter(|version| *version > 0)
}

/// `None` for a state that could be anything, also deleted.
fn is_archived(json: &Value) -> Option<bool> {
    match text(json, "state") {
        "" | "ACTIVE" => Some(false),
        "ARCHIVED" => Some(true),
        _ => None,
    }
}

/// A line of `op item list`.
pub(crate) fn line(json: &Value) -> Option<Line> {
    Some(Line {
        key: key(json)?,
        version: version(json)?,
        vault: text(json.get("vault")?, "name").into(),
        title: text(json, "title").into(),
        is_archived: is_archived(json)?,
        changed: None,
        is_unsure: false,
    })
}

/// `op` says the seconds since 1970, at the beginning of that day.
fn day(seconds: &str) -> Option<String> {
    let at = Timestamp::from_second(seconds.parse().ok()?).ok()?;
    Some(TimeZone::UTC.to_datetime(at).date().to_string())
}

/// `202912` as `12/2029`.
fn month(digits: &str) -> Option<String> {
    let is_number = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| format!("{}/{}", &digits[4..], &digits[..4]))
}

/// And back.
pub(crate) fn from_month(text: &str) -> String {
    match text.split_once('/') {
        Some((month, year)) => format!("{year}{month}"),
        None => text.into(),
    }
}

fn sort(field: &Value, is_ssh: bool) -> Sort {
    match text(field, "purpose") {
        "USERNAME" => return Sort::User,
        "PASSWORD" => return Sort::Password,
        "NOTES" => return Sort::Note,
        _ => {}
    }
    match text(field, "type") {
        _ if is_ssh && text(field, "id") == "public_key" => Sort::PublicKey,
        "STRING" | "EMAIL" | "URL" | "PHONE" | "MENU" | "GENDER" | "CREDIT_CARD_TYPE"
        | "REFERENCE" => Sort::Text,
        "CONCEALED" | "CREDIT_CARD_NUMBER" => Sort::Hidden,
        "OTP" => Sort::Code,
        "DATE" => Sort::Day,
        "MONTH_YEAR" => Sort::Month,
        "ADDRESS" => Sort::Address,
        "SSHKEY" => Sort::PrivateKey,
        _ => Sort::Other,
    }
}

fn piece(field: &Value, is_ssh: bool) -> Piece {
    let sort = sort(field, is_ssh);
    let own = text(field, "value");
    let value = match sort {
        _ if own.is_empty() && sort != Sort::PrivateKey => {
            // What is empty is left out. Of a kind that `op` doesn't know, it never says anything.
            (sort != Sort::Other).then(String::new)
        }
        Sort::Day => Some(day(own).unwrap_or_else(|| own.into())),
        Sort::Month => Some(month(own).unwrap_or_else(|| own.into())),
        Sort::PrivateKey => {
            let file = field.pointer("/ssh_formats/openssh/value");
            file.and_then(Value::as_str).map(Into::into)
        }
        _ => Some(own.into()),
    };
    Piece {
        id: text(field, "id").into(),
        section: field
            .get("section")
            .map(|section| text(section, "label").to_owned())
            .unwrap_or_default(),
        label: text(field, "label").into(),
        sort,
        value: value.map(|text| Secret::from(Zeroizing::new(text))),
    }
}

/// The answer to `op item get`, in the words of Doma. `None` if it can't be one.
pub(crate) fn item(json: &Value) -> Option<Item> {
    let category = text(json, "category");
    let is_ssh = category == "SSH_KEY";
    let fields = list(json, "fields");
    let mut sites: Vec<&Value> = list(json, "urls").iter().collect();
    // The main one first, and the others as they are.
    sites.sort_by_key(|site| site.get("primary") != Some(&Value::Bool(true)));
    let sites = sites.into_iter().map(|site| text(site, "href").to_owned());
    let earlier = fields
        .iter()
        .filter(|field| text(field, "purpose") == "PASSWORD")
        .filter_map(|field| field.get("password_details"))
        .flat_map(|details| list(details, "history"));
    let texts = |list: &[Value]| -> Vec<String> {
        let texts = list.iter().filter_map(Value::as_str);
        texts.map(str::to_owned).collect()
    };
    Some(Item {
        key: key(json)?,
        version: version(json)?,
        made: time(json, "created_at")?,
        changed: time(json, "updated_at")?,
        is_archived: is_archived(json)?,
        is_favorite: json.get("favorite") == Some(&Value::Bool(true)),
        is_from_app: false,
        vault: text(json.get("vault")?, "name").into(),
        category: Some(category).filter(|it| !it.is_empty())?.into(),
        title: text(json, "title").into(),
        websites: sites.filter(|site| !site.is_empty()).collect(),
        tags: texts(list(json, "tags")),
        pieces: fields.iter().map(|field| piece(field, is_ssh)).collect(),
        earlier: earlier.filter_map(Value::as_str).map(Secret::new).collect(),
        files: list(json, "files")
            .iter()
            .map(|file| text(file, "name").to_owned())
            .collect(),
    })
}

/// How `op` calls this kind in the JSON of a new item, and behind the name of a new field.
pub(crate) fn kind(sort: Sort) -> (&'static str, &'static str) {
    match sort {
        Sort::Password | Sort::Hidden => ("CONCEALED", "password"),
        Sort::Code => ("OTP", "otp"),
        Sort::Day => ("DATE", "date"),
        Sort::Month => ("MONTH_YEAR", "monthYear"),
        _ => ("STRING", "text"),
    }
}

/// The value as `op` takes it.
pub(crate) fn value(sort: Sort, text: &str) -> String {
    match sort {
        Sort::Month => from_month(text),
        _ => text.into(),
    }
}

/// `Card/PIN` is the field *PIN* in the section *Card*.
pub(crate) fn place(name: &str) -> (Option<&str>, &str) {
    match name.split_once('/') {
        Some((section, label)) if !section.is_empty() && !label.is_empty() => {
            (Some(section), label)
        }
        _ => (None, name),
    }
}

/// A login that isn't there yet, with the number of its entry.
pub(crate) fn draft(mark: &Id, draft: &Draft) -> Value {
    let mut sections: Vec<Value> = Vec::new();
    let mut fields = Vec::new();
    let mut put = |id: &str, name: &str, sort: Sort, text: &str| {
        let purpose = match sort {
            Sort::User => "USERNAME",
            Sort::Password => "PASSWORD",
            Sort::Note => "NOTES",
            _ => "",
        };
        let (section, label) = place(name);
        let mut field = Map::new();
        field.insert("id".into(), json!(id));
        field.insert("type".into(), json!(kind(sort).0));
        field.insert("label".into(), json!(label));
        field.insert("value".into(), json!(value(sort, text)));
        if !purpose.is_empty() {
            field.insert("purpose".into(), json!(purpose));
        }
        if let Some(name) = section {
            let known = sections.iter().find(|one| text_of(one) == name);
            let id = known.map(text_id).unwrap_or_else(|| {
                let id = format!("section{}", sections.len() + 1);
                sections.push(json!({ "id": id, "label": name }));
                id
            });
            field.insert("section".into(), json!({ "id": id }));
        }
        fields.push(Value::Object(field));
    };
    let own = [
        ("username", Sort::User),
        ("password", Sort::Password),
        ("notesPlain", Sort::Note),
    ];
    for (id, sort) in own {
        let piece = draft.pieces.iter().find(|piece| piece.sort == sort);
        let text = piece.and_then(|piece| piece.value.as_ref());
        put(id, id, sort, text.map(Secret::reveal).unwrap_or_default());
    }
    let others = draft.pieces.iter().filter(|piece| {
        let is_own = own.iter().any(|(_, sort)| *sort == piece.sort);
        !is_own && piece.value.as_ref().is_some_and(|text| !text.is_empty())
    });
    for (piece, number) in others.zip(1..) {
        let text = piece.value.as_ref().map(Secret::reveal).unwrap_or_default();
        put(&format!("doma{number}"), &piece.label, piece.sort, text);
    }
    put(MARK, MARK, Sort::Text, mark.as_str());
    let sites = draft.websites.iter().enumerate();
    let sites = sites.map(|(at, site)| match at {
        0 => json!({ "primary": true, "label": "website", "href": site }),
        _ => json!({ "label": "website", "href": site }),
    });
    json!({
        "title": draft.title, "category": "LOGIN", "tags": draft.tags, "urls": sites.collect::<Vec<_>>(),
        "sections": sections, "fields": fields,
    })
}

fn text_of(section: &Value) -> &str {
    text(section, "label")
}

fn text_id(section: &Value) -> String {
    text(section, "id").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_field_has_the_form_of_doma() {
        let json = json!({
            "id": "i1", "title": "Card", "version": 3, "vault": { "id": "v1", "name": "Personal" }, "category": "CREDIT_CARD",
            "favorite": true, "tags": ["one"], "created_at": "2024-01-01T10:00:00Z", "updated_at": "2026-12-30T10:00:00.5Z",
            "urls": [{ "href": "https://b.example" }, { "primary": true, "href": "https://a.example" }],
            "files": [{ "name": "plan.pdf" }],
            "fields": [
                { "id": "password", "type": "CONCEALED", "purpose": "PASSWORD", "label": "password", "value": "now",
                  "password_details": { "history": ["two", "one"] } },
                { "id": "until", "type": "MONTH_YEAR", "label": "expiry date", "value": "202912" },
                { "id": "born", "type": "DATE", "label": "born", "value": "1799625600", "section": { "id": "s", "label": "Me" } },
                { "id": "x", "type": "UNKNOWN", "label": "hologram" },
                { "id": "y", "type": "STRING", "label": "empty" },
            ],
        });
        let item = item(&json).unwrap();
        assert_eq!(item.websites, ["https://a.example", "https://b.example"]);
        assert_eq!(item.earlier, ["two", "one"].map(Secret::new));
        assert_eq!((item.files.len(), item.is_favorite), (1, true));
        let told: Vec<(Sort, Option<&str>)> = item
            .pieces
            .iter()
            .map(|piece| (piece.sort, piece.value.as_ref().map(Secret::reveal)))
            .collect();
        let expected = [
            (Sort::Password, Some("now")),
            (Sort::Month, Some("12/2029")),
            (Sort::Day, Some("2027-01-11")),
            (Sort::Other, None),
            (Sort::Text, Some("")),
        ];
        assert_eq!(told, expected);
        assert_eq!(item.pieces[2].section, "Me");
        for (name, odd) in [
            ("version", json!(0)),
            ("vault", json!({ "id": "../x" })),
            ("state", json!("DELETED")),
            ("updated_at", json!("yesterday")),
        ] {
            let mut json = json.clone();
            json[name] = odd;
            assert_eq!(super::item(&json), None, "{name}");
        }
    }

    #[test]
    fn a_new_one_says_whose_it_is() {
        let mark = Id::parse("0123456789abcdef0123456789abcdef").unwrap();
        let piece = |label: &str, sort, value: &str| Piece {
            id: String::new(),
            section: String::new(),
            label: label.into(),
            sort,
            value: Some(Secret::new(value)),
        };
        let json = draft(
            &mark,
            &Draft {
                title: "Shop".into(),
                websites: vec!["https://a.example".into(), "https://b.example".into()],
                tags: vec!["home".into()],
                pieces: vec![
                    piece("user", Sort::User, "sam"),
                    piece("Card/PIN", Sort::Hidden, "1234"),
                    piece("Card/until", Sort::Month, "12/2029"),
                    piece("nothing", Sort::Text, ""),
                ],
            },
        );
        assert_eq!(
            json["sections"],
            json!([{ "id": "section1", "label": "Card" }])
        );
        let fields = list(&json, "fields");
        assert_eq!(fields.len(), 6);
        assert_eq!(
            (text(&fields[0], "value"), text(&fields[1], "value")),
            ("sam", "")
        );
        assert_eq!(fields[3]["section"]["id"], "section1");
        assert_eq!(fields[4]["value"], "202912");
        assert_eq!(
            (text(&fields[5], "id"), text(&fields[5], "value")),
            (MARK, mark.as_str())
        );
    }
}
