//! What going to a version does, as one sentence: *Going there removes Blender and its shortcut.*

use doma_changes::words::{and, inside, plain};
use doma_profile::{Difference, Shortcut, app_title};

/// How many things the sentence names before it only counts.
const NAMED: usize = 6;

/// So many choices in Firefox have a line each. More of them are only counted.
const FIREFOX: usize = 3;

/// What stands below a version in History.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Going {
    /// `Going there turns night light off and removes Blender and its shortcut.`
    pub sentence: String,
    /// What no sentence could be made of, one line each.
    pub also: Vec<String>,
}

/// `differences` are what changes on this computer, and `shortcuts` the ones it has now.
pub fn going(differences: &[Difference], shortcuts: &[Shortcut]) -> Going {
    if differences.is_empty() {
        return Going {
            sentence: "Going there changes nothing on this computer.".into(),
            also: Vec::new(),
        };
    }
    let removed: Vec<&str> = differences.iter().filter_map(removed_app).collect();
    // The app that a shortcut opens now, if the shortcut goes with its app.
    let goes_along = |difference: &Difference| -> Option<&str> {
        let keys = difference.key.strip_prefix("shortcut.")?;
        if !difference.text.ends_with(" removed") {
            return None;
        }
        let shortcut = shortcuts.iter().find(|shortcut| shortcut.keys == keys)?;
        let app = shortcut.open.as_deref()?;
        removed.contains(&app).then_some(app)
    };
    let mut does = Vec::new();
    let mut also = Vec::new();
    // What opens something there keeps its own line.
    let in_firefox = |difference: &Difference| {
        !difference.sensitive && difference.key.starts_with("in-firefox.")
    };
    let of_firefox = differences.iter().filter(|one| in_firefox(one)).count();
    if of_firefox > FIREFOX {
        does.push(format!("changes {of_firefox} settings in Firefox"));
    }
    for difference in differences {
        if goes_along(difference).is_some() || of_firefox > FIREFOX && in_firefox(difference) {
            continue;
        }
        let shortcuts_of = |app: &str| {
            differences
                .iter()
                .filter(|d| goes_along(d) == Some(app))
                .count()
        };
        match said(difference, shortcuts) {
            Some(mut verb) => {
                if let Some(app) = removed_app(difference) {
                    verb += match shortcuts_of(app) {
                        0 => "",
                        1 => " and its shortcut",
                        _ => " and its shortcuts",
                    };
                }
                does.push(verb);
            }
            None => also.push(difference.text.clone()),
        }
    }
    if does.len() > NAMED {
        let more = does.len() - (NAMED - 1);
        does.truncate(NAMED - 1);
        does.push(format!("makes {more} more changes"));
    }
    let sentence = match does.is_empty() {
        true => String::new(),
        false => format!("Going there {}.", and(&does)),
    };
    Going { sentence, also }
}

fn removed_app(difference: &Difference) -> Option<&str> {
    let app = difference.key.strip_prefix("software.apps.")?;
    difference.text.contains(" removed").then_some(app)
}

/// What a difference does, as the end of "Going there …".
///
/// A difference comes with its key and a text such as `Printing off`, which `doma_profile::differences` made. A sentence
/// needs a verb instead. Whatever is sensitive keeps its own words, so that nothing gets lost in a sentence.
fn said(difference: &Difference, shortcuts: &[Shortcut]) -> Option<String> {
    if difference.sensitive {
        return None;
    }
    let (key, text) = (difference.key.as_str(), plain(&difference.text));
    if let Some(app) = key.strip_prefix("software.apps.") {
        return Some(match removed_app(difference) {
            Some(_) => format!("removes {}", app_title(app)),
            None => format!("brings back {}", app_title(app)),
        });
    }
    if key.starts_with("services.") {
        for on in ["on", "off"] {
            if let Some(service) = text.strip_suffix(&format!(" {on}")) {
                return Some(format!("turns {} {on}", inside(service)));
            }
        }
        let service = text.strip_suffix(": back to the default")?;
        return Some(format!("puts {} back to the default", inside(service)));
    }
    if let Some(keys) = key.strip_prefix("shortcut.") {
        if let Some(keys) = text.strip_suffix(" removed") {
            return Some(format!("removes the shortcut {keys}"));
        }
        if let Some(keys) = text.strip_suffix(" does nothing") {
            return Some(format!("turns the shortcut {keys} off"));
        }
        let (name, app) = text.split_once(" opens ")?;
        return Some(
            match shortcuts.iter().any(|shortcut| shortcut.keys == keys) {
                true => format!("changes {name} to open {app}"),
                false => format!("adds {name} for {app}"),
            },
        );
    }
    if key.starts_with("open-with.") {
        let (files, app) = text.split_once(" open with ")?;
        return Some(format!("opens {} with {app}", inside(files)));
    }
    match key {
        "appearance.wallpaper" => {
            let picture = text.strip_prefix("Wallpaper: ")?;
            Some(match picture.contains('.') {
                true => format!("changes the wallpaper to {picture}"),
                // Only how it fits has changed.
                false => format!("shows the wallpaper {picture}"),
            })
        }
        "night-light.on" => Some(match text.ends_with(" off") {
            true => "turns night light off".into(),
            false => "turns night light on".into(),
        }),
        "night-light.warmth" => Some(format!(
            "sets night light to {}",
            text.strip_prefix("Night light: ")?
        )),
        "night-light.from" => Some(format!(
            "starts night light at {}",
            text.strip_prefix("Night light from ")?
        )),
        "night-light.to" => Some(format!(
            "ends night light at {}",
            text.strip_prefix("Night light until ")?
        )),
        "lock" => Some(match text.starts_with("Earlier") {
            true => "puts back an older system".into(),
            false => "puts in a newer system".into(),
        }),
        "build" => Some(format!("puts in {text}")),
        _ if key.starts_with("system.") => {
            let (what, value) = text.split_once(": ")?;
            Some(format!("changes the {} to {value}", inside(what)))
        }
        _ => None,
    }
}

/// `Firefox would become older, and may not open its newer data.`
pub fn older(apps: &[String]) -> Option<String> {
    let mut names: Vec<String> = apps.iter().map(|app| app_title(app)).collect();
    names.dedup();
    let one = names.len() == 1;
    let names = match names.len() {
        0 => return None,
        1..=4 => and(&names),
        more => format!("{} and {} more apps", names[..3].join(", "), more - 3),
    };
    Some(match one {
        true => format!("{names} would become older, and may not open its newer data."),
        false => format!("{names} would become older, and may not open their newer data."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_profile::{Setup, differences};
    use serde_json::json;

    fn setup(json: serde_json::Value) -> Setup {
        let mut all = json!({ "schema": 1, "name": "Studio", "build": "1.0" });
        for (key, value) in json.as_object().unwrap() {
            all[key] = value.clone();
        }
        serde_json::from_value(all).unwrap()
    }

    fn sentence(from: serde_json::Value, to: serde_json::Value) -> Going {
        let (from, to) = (setup(from), setup(to));
        going(&differences(&from, &to), &from.shortcuts)
    }

    #[test]
    fn it_reads_like_the_design() {
        let studio = json!({
            "software": { "apps": ["firefox", "blender"] },
            "shortcut": [{ "keys": "Super+B", "open": "blender" }],
        });
        let before = json!({ "software": { "apps": ["firefox"] } });
        assert_eq!(
            sentence(studio.clone(), before.clone()).sentence,
            "Going there removes Blender and its shortcut."
        );
        assert_eq!(
            sentence(before.clone(), studio).sentence,
            "Going there brings back Blender and adds Super + B for Blender."
        );
        assert_eq!(
            sentence(before.clone(), before).sentence,
            "Going there changes nothing on this computer."
        );
    }

    #[test]
    fn every_ordinary_setting_has_a_verb() {
        let from = json!({
            "appearance": { "wallpaper": { "file": "assets/harbor.jpg" } },
            "night-light": { "on": true },
            "services": { "printing": true },
            "shortcut": [{ "keys": "Super+E", "open": "explorer" }, { "keys": "Super+T", "open": "settings" }],
        });
        let to = json!({
            "appearance": { "wallpaper": { "file": "assets/default.jpg" } },
            "night-light": { "on": false },
            "services": { "printing": false },
            "shortcut": [{ "keys": "Super+E", "open": "software" }],
        });
        let there = sentence(from, to);
        assert_eq!(
            there.sentence,
            "Going there turns printing off, changes Super + E to open Software, removes the shortcut Super + T, \
             changes the wallpaper to default.jpg and turns night light off."
        );
        assert_eq!(there.also, Vec::<String>::new());

        let there = sentence(
            json!({}),
            json!({ "system": { "language": "de_AT.UTF-8", "kernel": "latest" } }),
        );
        assert_eq!(
            there.sentence,
            "Going there changes the kernel to latest and changes the language to German (AT)."
        );
        let there = sentence(
            json!({}),
            json!({ "open-with": { "text/plain": "terminal" } }),
        );
        assert_eq!(
            there.sentence,
            "Going there opens text files with Terminal."
        );
        let there = sentence(
            json!({}),
            json!({ "night-light": { "warmth": 2700, "from": "21:00", "to": "06:00" } }),
        );
        assert_eq!(
            there.sentence,
            "Going there sets night light to 2700 K, starts night light at 21:00 and ends night light at 06:00."
        );
    }

    #[test]
    fn what_is_sensitive_keeps_its_own_words() {
        let there = sentence(
            json!({}),
            json!({ "shortcut": [{ "keys": "Super+X", "run": "rm -rf ~" }] }),
        );
        assert_eq!(there.sentence, "");
        assert_eq!(there.also, ["Super + X runs rm -rf ~"]);
    }

    #[test]
    fn many_choices_in_firefox_are_counted_and_what_opens_something_isnt() {
        let choice = |text: &str, sensitive| Difference {
            key: format!("in-firefox.{text}"),
            text: format!("Firefox: {text}"),
            activation: doma_profile::Activation::Immediate,
            sensitive,
            computers: Vec::new(),
        };
        let mut all = vec![choice("Blocker removed (a@b)", true)];
        all.extend(["zoom 125%", "menu bar off", "theme Dark"].map(|text| choice(text, false)));
        let there = going(&all, &[]);
        assert_eq!((there.sentence.as_str(), there.also.len()), ("", 4));
        all.push(choice("toolbar", false));
        let there = going(&all, &[]);
        assert_eq!(there.sentence, "Going there changes 4 settings in Firefox.");
        assert_eq!(there.also, ["Firefox: Blocker removed (a@b)"]);
    }

    #[test]
    fn a_long_way_is_counted() {
        let apps: Vec<String> = (0..30).map(|i| format!("app{i}")).collect();
        let there = sentence(json!({ "software": { "apps": apps } }), json!({}));
        assert!(
            there
                .sentence
                .ends_with("removes App4 and makes 25 more changes."),
            "{}",
            there.sentence
        );
    }

    #[test]
    fn older_apps_are_named() {
        let names =
            |apps: &[&str]| older(&apps.iter().map(|app| app.to_string()).collect::<Vec<_>>());
        assert_eq!(names(&[]), None);
        assert_eq!(
            names(&["firefox"]).unwrap(),
            "Firefox would become older, and may not open its newer data."
        );
        assert_eq!(
            names(&["firefox", "gimp"]).unwrap(),
            "Firefox and GIMP would become older, and may not open their newer data."
        );
        assert_eq!(
            names(&["firefox", "gimp", "krita", "vlc", "mpv"]).unwrap(),
            "Firefox, GIMP, Krita and 2 more apps would become older, and may not open their newer data."
        );
    }
}
