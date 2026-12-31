//! What happens to kinds of files and links: `handlers.json`. The file has no number for its form, so each entry that doesn't look as expected
//! is unknown by itself.
//!
//! - The first of `handlers` is the chosen one, and the others are on offer. A path or a command is no app that another computer has, so such an
//!   entry is unknown.
//! - A link that goes back to how it was keeps what is on offer. Firefox puts Gmail in only once.
//! - PDF, WebP, AVIF and JPEG XL need a line in `prefs.js`, or a new Firefox writes over what is here.

use crate::prefs::Prefs;
use crate::{Contents, File, Lines, Trouble, Wish, Written, json};
use doma_firefox::{Does, Handler, Key, Known, OPENED_BY_FIREFOX, Part, Settings, Value, limits};
use serde_json::{Map, Value as Json, json};

const SAVE: i64 = 0;
const ASK: i64 = 1;
const APP: i64 = 2;
const FIREFOX: i64 = 3;
const SYSTEM: i64 = 4;

pub fn read(file: Option<&[u8]>) -> Known {
    let Some(file) = file else {
        return Known::default();
    };
    let Ok(json) = parse(file) else {
        return Known::unknown(Part::Kinds);
    };
    let mut settings = Settings::new();
    let mut unknown = Vec::new();
    let files = json["mimeTypes"].as_object().into_iter().flatten();
    let files = files.map(|(kind, entry)| (Key::File(kind.clone()), entry));
    let links = json["schemes"].as_object().into_iter().flatten();
    let links = links.map(|(kind, entry)| (Key::Link(kind.clone()), entry));
    for (key, entry) in files.chain(links) {
        // Only what is on offer. Nobody has chosen yet.
        if json::is(entry, "stubEntry") {
            continue;
        }
        match does(entry) {
            Some(does) => {
                let endings = endings(entry);
                settings.insert(key, Value::Kind(Handler { does, endings }));
            }
            None => unknown.push(key),
        }
    }
    let mut known = Known::of(settings);
    known.unknown.keys.extend(unknown);
    known
}

/// Firefox ignores the whole file without `defaultHandlersVersion`.
fn parse(file: &[u8]) -> Result<Json, Trouble> {
    let json = json::read(file)?;
    let is_fine = |name: &str| json.get(name).is_none_or(Json::is_object);
    let has_form =
        json["defaultHandlersVersion"].is_object() && is_fine("mimeTypes") && is_fine("schemes");
    has_form.then_some(json).ok_or(Trouble::UnknownForm)
}

fn does(entry: &Json) -> Option<Does> {
    if json::is(entry, "ask") {
        return Some(Does::Ask);
    }
    match entry["action"].as_i64()? {
        SAVE => Some(Does::Save),
        ASK => Some(Does::Ask),
        FIREFOX => Some(Does::Firefox),
        SYSTEM => Some(Does::System),
        APP => {
            let first = entry["handlers"].as_array()?.first()?;
            if first.get("path").is_some() || first.get("command").is_some() {
                return None;
            }
            match (json::text(first, "id"), json::text(first, "uriTemplate")) {
                (Some(app), None) => Some(Does::App(app.into())),
                (None, Some(url)) => Some(Does::Website {
                    name: json::text(first, "name")?.into(),
                    url: url.into(),
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A website can say what its files end in. Nobody chooses these, so an odd one is no reason to leave the choice out.
fn endings(entry: &Json) -> Vec<String> {
    let endings = entry["extensions"].as_array().into_iter().flatten();
    let is_fine = |ending: &&str| {
        let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"_+-.".contains(&c);
        (1..=20).contains(&ending.len()) && ending.bytes().all(is_fine)
    };
    let endings = endings.filter_map(Json::as_str).filter(is_fine);
    endings.take(limits::LIST).map(String::from).collect()
}

/// `Err` if nothing of it can be written. A choice that Firefox doesn't have for such a kind stays as it was.
pub fn write(file: Option<&[u8]>, prefs: &Prefs, wish: &Wish) -> Result<Written, Trouble> {
    let mut json = match file {
        Some(file) => parse(file)?,
        None => {
            json!({"defaultHandlersVersion": {}, "mimeTypes": {}, "schemes": {}, "isDownloadsImprovementsAlreadyMigrated": false})
        }
    };
    let mut lines = Lines::new();
    for (key, value) in &wish.plan.changes {
        let (group, kind) = match key {
            Key::File(kind) => ("mimeTypes", kind),
            Key::Link(kind) => ("schemes", kind),
            _ => continue,
        };
        let is_link = group == "schemes";
        let all = json::inside(&mut json, group)?;
        let own = OPENED_BY_FIREFOX.iter().find(|(own, _)| own == kind);
        match (value, own) {
            (Some(Value::Kind(handler)), _) => {
                if is_link && matches!(handler.does, Does::Save | Does::Firefox) {
                    continue;
                }
                let entry = all.entry(kind).or_insert_with(|| json!({}));
                choose(json::object(entry)?, handler, is_link, kind == "mailto");
            }
            (_, Some((_, ending))) => {
                all.insert(
                    kind.clone(),
                    json!({"action": FIREFOX, "extensions": [ending]}),
                );
            }
            _ => take_back(all, kind, is_link),
        }
        if let Some((_, ending)) = own {
            let (mark, done) = match *ending {
                "pdf" => ("pdfjs.migrationVersion".into(), Value::Number(2)),
                ending => (
                    format!("browser.download.viewableInternally.typeWasRegistered.{ending}"),
                    Value::Flag(true),
                ),
            };
            if !prefs.contains_key(&mark) {
                lines.insert(mark, Some(done));
            }
        }
    }
    Ok(Written {
        contents: Contents::from([(File::Handlers, json::write(&json))]),
        lines,
        ..Written::default()
    })
}

fn choose(entry: &mut Map<String, Json>, handler: &Handler, is_link: bool, is_mail: bool) {
    entry.shift_remove("stubEntry");
    match handler.does {
        Does::Ask => _ = entry.insert("ask".into(), true.into()),
        _ => _ = entry.shift_remove("ask"),
    }
    let mut first = Json::Null;
    let action = match &handler.does {
        Does::Save => SAVE,
        Does::Firefox => FIREFOX,
        Does::System => SYSTEM,
        // As Firefox writes it. A link has no action for that.
        Does::Ask if is_link => APP,
        Does::Ask => ASK,
        Does::App(app) => {
            first = json!({"name": app.trim_end_matches(".desktop"), "id": app});
            APP
        }
        Does::Website { name, url } => {
            first = json!({"name": name, "uriTemplate": url});
            APP
        }
    };
    entry.insert("action".into(), action.into());
    let where_to = |handler: &Json| {
        let names = ["id", "uriTemplate", "path", "command"];
        names
            .into_iter()
            .find_map(|name| handler.get(name).cloned())
    };
    let mut handlers = vec![first.clone()];
    let offers = entry.get("handlers").and_then(Json::as_array);
    let offers = offers.into_iter().flatten().filter(|one| !one.is_null());
    handlers.extend(
        offers
            .filter(|one| where_to(one) != where_to(&first))
            .cloned(),
    );
    // Firefox puts Gmail into this list and doesn't start without one.
    if handlers.len() > 1 || !first.is_null() || is_mail {
        entry.insert("handlers".into(), handlers.into());
    } else {
        entry.shift_remove("handlers");
    }
    if !handler.endings.is_empty() {
        entry.insert("extensions".into(), handler.endings.clone().into());
    }
}

/// As Firefox comes: nothing chosen, and for a link the websites that are on offer.
fn take_back(all: &mut Map<String, Json>, kind: &str, is_link: bool) {
    let handlers = all.get(kind).and_then(|entry| entry["handlers"].as_array());
    let websites = handlers.into_iter().flatten().filter(|one| {
        json::text(one, "uriTemplate").is_some_and(|url| url.starts_with("https://"))
    });
    let mut offers = vec![Json::Null];
    offers.extend(websites.cloned());
    match is_link && offers.len() > 1 {
        true => _ = all.insert(kind.into(), json!({"stubEntry": true, "handlers": offers})),
        false => _ = all.shift_remove(kind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::look::Plan;
    use doma_firefox::{Changes, apply};

    const GMAIL: &str = "https://mail.google.com/mail/?extsrc=mailto&url=%s";

    /// As Firefox 162 writes it after its first start.
    fn firefox() -> Json {
        json!({"defaultHandlersVersion": {}, "mimeTypes": {
            "application/pdf": {"action": 3, "extensions": ["pdf"]},
            "image/webp": {"action": 3, "extensions": ["webp"]},
            "image/avif": {"action": 3, "extensions": ["avif"]},
            "image/jxl": {"action": 3, "extensions": ["jxl"]}},
          "schemes": {"mailto": {"stubEntry": true, "handlers": [null, {"name": "Gmail", "uriTemplate": GMAIL}]}},
          "isDownloadsImprovementsAlreadyMigrated": false})
    }

    fn kind(does: Does, endings: &[&str]) -> Option<Value> {
        let endings = endings.iter().map(|one| one.to_string()).collect();
        Some(Value::Kind(Handler { does, endings }))
    }

    fn website(name: &str, url: &str) -> Does {
        Does::Website {
            name: name.into(),
            url: url.into(),
        }
    }

    fn some() -> Changes {
        let file = |kind: &str| Key::File(kind.into());
        let link = |kind: &str| Key::Link(kind.into());
        Changes::from([
            (file("application/pdf"), kind(Does::Save, &["pdf"])),
            (file("image/webp"), kind(Does::Ask, &["webp"])),
            (file("application/zip"), kind(Does::System, &["zip"])),
            (
                file("text/csv"),
                kind(Does::App("doma-notepad.desktop".into()), &["csv"]),
            ),
            (link("mailto"), kind(website("Gmail", GMAIL), &[])),
            (
                link("magnet"),
                kind(Does::App("not-there.desktop".into()), &[]),
            ),
            (link("webcal"), kind(Does::Ask, &[])),
        ])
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

    fn written(file: Option<&[u8]>, changes: Changes) -> (Vec<u8>, Lines) {
        let written = write(file, &Prefs::new(), &wish(changes)).unwrap();
        (written.contents[&File::Handlers].clone(), written.lines)
    }

    #[test]
    fn a_firefox_that_nobody_has_touched_says_nothing() {
        assert_eq!(read(Some(&json::write(&firefox()))), Known::default());
        assert_eq!(read(None), Known::default());
    }

    #[test]
    fn what_was_wished_is_what_is_read() {
        let mut wanted = Settings::new();
        apply(&mut wanted, &some());
        for file in [None, Some(json::write(&firefox()))] {
            let (new, lines) = written(file.as_deref(), some());
            assert_eq!(read(Some(&new)).settings, wanted);
            assert_eq!(lines["pdfjs.migrationVersion"], Some(Value::Number(2)));
            assert_eq!(lines.len(), 2);
            assert!(written(Some(&new), some()).0 == new, "it changes for ever");
            let nothing: Changes = some().into_keys().map(|key| (key, None)).collect();
            let (back, _) = written(Some(&new), nothing);
            assert_eq!(read(Some(&back)), Known::default());
            // The offer is still there, or Gmail would be gone for good.
            let back = parse(&back).unwrap();
            assert_eq!(back["schemes"]["mailto"], firefox()["schemes"]["mailto"]);
            assert_eq!(back["schemes"].as_object().unwrap().len(), 1);
            assert_eq!(
                back["mimeTypes"]["application/pdf"],
                json!({"action": 3, "extensions": ["pdf"]})
            );
        }
    }

    #[test]
    fn what_is_on_offer_stays_behind_the_chosen_one() {
        let mail = Key::Link("mailto".into());
        let other = kind(website("Mail", "https://mail.example/?to=%s"), &[]);
        let file = json::write(&firefox());
        let (new, _) = written(Some(&file), Changes::from([(mail.clone(), other)]));
        let ask = Changes::from([(mail.clone(), kind(Does::Ask, &[]))]);
        let (new, _) = written(Some(&new), ask);
        let json = parse(&new).unwrap();
        let names: Vec<&Json> = json["schemes"]["mailto"]["handlers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| &one["name"])
            .collect();
        assert_eq!(names, [&Json::Null, &"Mail".into(), &"Gmail".into()]);
        assert_eq!(json["schemes"]["mailto"]["action"], 2);
        // A new Firefox needs the list, also when nothing is in it.
        let (new, _) = written(None, Changes::from([(mail, kind(Does::System, &[]))]));
        assert_eq!(
            parse(&new).unwrap()["schemes"]["mailto"]["handlers"],
            json!([null])
        );
    }

    #[test]
    fn a_program_is_no_app_and_the_rest_is_known() {
        let mut file = firefox();
        let own = |app: Json| json!({"action": 2, "handlers": [app], "extensions": ["x"]});
        for (name, entry) in [
            (
                "a/path",
                own(json!({"name": "jq", "path": "/nix/store/x/bin/jq"})),
            ),
            ("a/command", own(json!({"name": "x", "command": "sh -c x"}))),
            (
                "a/both",
                own(json!({"name": "x", "id": "x.desktop", "command": "sh"})),
            ),
            ("a/none", own(Json::Null)),
            ("a/number", json!({"action": 9})),
            ("a/text", "save".into()),
            ("a/sly", own(json!({"name": "x", "id": "../../x.desktop"}))),
            (
                "a/http",
                own(json!({"name": "x", "uriTemplate": "http://a.example/%s"})),
            ),
            (
                "text/csv",
                json!({"action": 0, "extensions": ["csv", "<b>", 3]}),
            ),
        ] {
            file["mimeTypes"][name] = entry;
        }
        let known = read(Some(&json::write(&file)));
        let csv = Key::File("text/csv".into());
        let save = kind(Does::Save, &["csv"]).unwrap();
        assert_eq!(known.settings, Settings::from([(csv, save)]));
        assert_eq!(known.unknown.keys.len(), 8);
        // They stay as they are.
        let new = parse(&written(Some(&json::write(&file)), some()).0).unwrap();
        assert_eq!(new["mimeTypes"]["a/path"], file["mimeTypes"]["a/path"]);
    }

    #[test]
    fn a_choice_that_a_link_does_not_have_changes_nothing() {
        let mail = Key::Link("mailto".into());
        let file = json::write(&firefox());
        for does in [Does::Save, Does::Firefox] {
            let (new, _) = written(
                Some(&file),
                Changes::from([(mail.clone(), kind(does, &[]))]),
            );
            assert_eq!(new, file);
        }
    }

    #[test]
    fn a_line_that_is_there_stays() {
        let prefs = Prefs::from([("pdfjs.migrationVersion".into(), Value::Number(3))]);
        let written = write(None, &prefs, &wish(some())).unwrap();
        assert_eq!(written.lines.len(), 1);
    }

    #[test]
    fn a_file_that_nobody_knows_is_unknown_and_stays() {
        let mut without = firefox();
        without["defaultHandlersVersion"] = Json::Null;
        let mut other = firefox();
        other["schemes"] = json!([]);
        for file in [json::write(&without), json::write(&other), b"{".to_vec()] {
            assert_eq!(read(Some(&file)), Known::unknown(Part::Kinds));
            assert!(write(Some(&file), &Prefs::new(), &wish(some())).is_err());
        }
    }

    #[test]
    fn no_byte_makes_it_fall_over() {
        let file = json::write(&firefox());
        for at in 0..file.len() {
            for byte in (0..=255).step_by(3) {
                let mut changed = file.clone();
                changed[at] = byte;
                let _ = read(Some(&changed));
                let _ = write(Some(&changed), &Prefs::new(), &wish(some()));
            }
        }
    }
}
