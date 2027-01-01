//! Containers: `containers.json`, versions 6 to 9. **A mistake here costs sign-ins:** the cookies of a container hang on its number, and if
//! Firefox can't read the file, it deletes those of all containers.
//!
//! - One of the usual four without a name, with its own color and icon, is absent: its name is in the language of the window. One that is missing
//!   is [`Gone`](Container::Gone). The order is only there if it isn't the one of the numbers.
//! - Only version 9 is written. Firefox brings an older file up to date at its next start, and the wish waits until then. It never gets a newer
//!   number, the inner containers stay behind the others, and `lastUserContextId` never goes down.
//! - All numbers are those of this Firefox. It takes out what the changes say, and the rules see to it that this never is a container with cookies
//!   that only the profile has lost.

use crate::{Trouble, Wish, json};
use doma_firefox::{
    Changes, Container, Key, Known, Part, Settings, USUAL_CONTAINERS, Value, containers_in_order,
};
use serde_json::{Value as Json, json};

const VERSION: i64 = 9;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundContainers {
    pub known: Known,
    /// `lastUserContextId`.
    pub last: Option<u32>,
}

pub fn read(file: Option<&[u8]>) -> FoundContainers {
    match file.map(parse).transpose() {
        Ok(Some(json)) => found(&json),
        Ok(None) => FoundContainers::default(),
        Err(_) => FoundContainers {
            known: Known::unknown(Part::Containers),
            last: None,
        },
    }
}

fn parse(file: &[u8]) -> Result<Json, Trouble> {
    let json = json::read(file)?;
    let is_known = json["version"]
        .as_i64()
        .is_some_and(|version| (6..=VERSION).contains(&version));
    let numbers: Option<Vec<u32>> = json["identities"]
        .as_array()
        .and_then(|all| all.iter().map(number).collect());
    let is_once = numbers.is_some_and(|mut numbers| {
        let long = numbers.len();
        numbers.sort();
        numbers.dedup();
        numbers.len() == long
    });
    let has_form = is_known && is_once && last(&json).is_some();
    has_form.then_some(json).ok_or(Trouble::UnknownForm)
}

fn number(identity: &Json) -> Option<u32> {
    identity["userContextId"]
        .as_u64()
        .and_then(|number| number.try_into().ok())
}

fn last(json: &Json) -> Option<u32> {
    json["lastUserContextId"]
        .as_u64()
        .and_then(|number| number.try_into().ok())
}

fn is_public(identity: &Json) -> bool {
    json::is(identity, "public")
}

fn identities(json: &Json) -> impl Iterator<Item = &Json> {
    json["identities"].as_array().into_iter().flatten()
}

fn usual(number: u32) -> Option<(&'static str, &'static str)> {
    let mut usual = USUAL_CONTAINERS.iter();
    let (_, color, icon) = usual.find(|(usual, ..)| *usual == number)?;
    Some((color, icon))
}

fn found(json: &Json) -> FoundContainers {
    let mut settings = Settings::new();
    let mut order = Vec::new();
    for identity in identities(json).filter(|identity| is_public(identity)) {
        let number = number(identity).unwrap_or_default();
        order.push(number);
        let text = |name| json::text(identity, name).unwrap_or_default();
        let (name, color, icon) = (text("name"), text("color"), text("icon"));
        if name.is_empty() && usual(number) == Some((color, icon)) {
            continue;
        }
        let here = Container::Here {
            name: name.into(),
            color: color.into(),
            icon: icon.into(),
        };
        settings.insert(Key::Container(number), Value::Container(here));
    }
    for (number, ..) in USUAL_CONTAINERS {
        if !order.contains(&number) {
            settings.insert(Key::Container(number), Value::Container(Container::Gone));
        }
    }
    let is_sorted = order.is_sorted();
    if !is_sorted {
        settings.insert(Key::ContainerOrder, Value::Numbers(order));
    }
    let mut known = Known::of(settings);
    // An order without one of them is another one, and nobody has chosen that.
    if !is_sorted && !known.unknown.keys.is_empty() {
        known.settings.remove(&Key::ContainerOrder);
        known.unknown.keys.insert(Key::ContainerOrder);
    }
    FoundContainers {
        known,
        last: last(json),
    }
}

/// What Firefox makes at its first start.
fn new() -> Json {
    let inner = |number: u32, name: &str| json!({"userContextId": number, "public": false, "icon": "", "color": "", "name": name});
    let mut identities: Vec<Json> = USUAL_CONTAINERS
        .iter()
        .map(|(number, color, icon)| {
            json!({"userContextId": number, "public": true, "icon": icon, "color": color})
        })
        .collect();
    identities.push(inner(5, "userContextIdInternal.thumbnail"));
    identities.push(inner(u32::MAX, "userContextIdInternal.webextStorageLocal"));
    json!({"version": VERSION, "lastUserContextId": 5, "identities": identities, "siteAssociations": {}})
}

pub fn write(file: Option<&[u8]>, wish: &Wish) -> Result<Vec<u8>, Trouble> {
    let mut json = match file {
        Some(file) => parse(file)?,
        None => new(),
    };
    if json["version"] != VERSION {
        return Err(Trouble::UnknownForm);
    }
    let changes = &wish.plan.changes;
    let (mut public, inner): (Vec<Json>, Vec<Json>) =
        identities(&json).cloned().partition(is_public);
    let mut last = last(&json).unwrap_or_default();
    let mut gone = Vec::new();
    for (key, value) in changes {
        let Key::Container(number) = key else {
            continue;
        };
        let at = public
            .iter()
            .position(|identity| self::number(identity) == Some(*number));
        let (name, color, icon) = match (value, usual(*number)) {
            (Some(Value::Container(Container::Here { name, color, icon })), _) => {
                (Some(name.as_str()), color.as_str(), icon.as_str())
            }
            // One of the usual four, as it comes.
            (None, Some((color, icon))) => (None, color, icon),
            _ => {
                if let Some(at) = at {
                    public.remove(at);
                    gone.push(*number);
                }
                continue;
            }
        };
        let at = at.unwrap_or_else(|| {
            let at = place_of(*number, &public, wish);
            public.insert(at, json!({"userContextId": number, "public": true}));
            at
        });
        let identity = json::object(&mut public[at])?;
        match name {
            Some(name) => _ = identity.insert("name".into(), name.into()),
            None => _ = identity.shift_remove("name"),
        }
        identity.insert("color".into(), color.into());
        identity.insert("icon".into(), icon.into());
        last = last.max(*number);
    }
    sort(&mut public, changes, wish);
    public.extend(inner);
    json["identities"] = public.into();
    json["lastUserContextId"] = last.into();
    // As Firefox does. Otherwise a website would always open in a container that isn't there.
    if let Some(sites) = json["siteAssociations"].as_object_mut() {
        sites.retain(|_, site| number(site).is_none_or(|number| !gone.contains(&number)));
    }
    Ok(json::write(&json))
}

/// Where a new one goes if nobody has said anything about the order: behind the last one that is before it.
fn place_of(new: u32, public: &[Json], wish: &Wish) -> usize {
    let order = containers_in_order(&wish.plan.whole);
    let before: Vec<u32> = order
        .into_iter()
        .take_while(|number| *number != new)
        .collect();
    let is_before =
        |identity: &Json| number(identity).is_some_and(|number| before.contains(&number));
    let last = public.iter().rposition(is_before);
    last.map_or(0, |last| last + 1)
}

/// Those that the order doesn't name are only in this Firefox. They stay behind the others.
fn sort(public: &mut [Json], changes: &Changes, wish: &Wish) {
    let of = |identity: &Json| number(identity).unwrap_or(u32::MAX);
    match changes.get(&Key::ContainerOrder) {
        Some(Some(_)) => {
            let order = containers_in_order(&wish.plan.whole);
            public.sort_by_key(|identity| {
                let number = of(identity);
                let place = order.iter().position(|wanted| *wanted == number);
                place.unwrap_or(usize::MAX)
            });
        }
        Some(None) => public.sort_by_key(of),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::apply;
    use doma_firefox::look::Plan;

    fn here(name: &str, color: &str, icon: &str) -> Option<Value> {
        Some(Value::Container(Container::Here {
            name: name.into(),
            color: color.into(),
            icon: icon.into(),
        }))
    }

    fn wish(before: &Settings, changes: Changes) -> Wish {
        let mut whole = before.clone();
        apply(&mut whole, &changes);
        let plan = Plan {
            changes,
            whole,
            ..Plan::default()
        };
        Wish {
            plan,
            ..Wish::default()
        }
    }

    fn some() -> Changes {
        Changes::from([
            (Key::Container(1), here("Zuhause", "cyan", "fruit")),
            (Key::Container(3), Some(Value::Container(Container::Gone))),
            (Key::Container(6), here("Doma ä", "purple", "tree")),
            (Key::Container(9), here("Vereine", "red", "circle")),
            (
                Key::ContainerOrder,
                Some(Value::Numbers(vec![6, 1, 2, 4, 9])),
            ),
        ])
    }

    fn order(file: &[u8]) -> Vec<u32> {
        let json = parse(file).unwrap();
        identities(&json).filter_map(number).collect()
    }

    #[test]
    fn the_usual_four_say_nothing() {
        let found = read(Some(&json::write(&new())));
        assert_eq!((found.known, found.last), (Known::default(), Some(5)));
        assert_eq!(read(None), FoundContainers::default());
        // As Firefox 153 has them.
        let old = json!({"version": 6, "lastUserContextId": 5, "identities": [
            {"userContextId": 1, "public": true, "icon": "fingerprint", "color": "blue", "l10nId": "user-context-personal"},
            {"userContextId": 2, "public": true, "icon": "briefcase", "color": "orange", "l10nId": "user-context-work"},
            {"userContextId": 3, "public": true, "icon": "dollar", "color": "green", "l10nId": "user-context-banking"},
            {"userContextId": 4, "public": true, "icon": "cart", "color": "pink", "l10nId": "user-context-shopping"},
            {"userContextId": 5, "public": false, "icon": "", "color": "", "name": "userContextIdInternal.thumbnail"}]});
        let old = json::write(&old);
        assert_eq!(read(Some(&old)).known, Known::default());
        assert_eq!(
            write(Some(&old), &wish(&Settings::new(), some())),
            Err(Trouble::UnknownForm)
        );
    }

    #[test]
    fn what_was_wished_is_what_is_read() {
        let changes = some();
        let wish_one = wish(&Settings::new(), changes.clone());
        let new = write(None, &wish_one).unwrap();
        let found = read(Some(&new));
        assert_eq!(found.known.settings, wish_one.plan.whole);
        assert_eq!(found.last, Some(9));
        assert_eq!(order(&new), [6, 1, 2, 4, 9, 5, u32::MAX]);
        assert_eq!(write(Some(&new), &wish_one).unwrap(), new);
        let nothing = changes.keys().map(|key| (key.clone(), None)).collect();
        let back = write(Some(&new), &wish(&wish_one.plan.whole, nothing)).unwrap();
        let found = read(Some(&back));
        assert_eq!(found.known, Known::default());
        assert_eq!(
            found.last,
            Some(9),
            "the next one would get the cookies of 9"
        );
        assert_eq!(order(&back), [1, 2, 3, 4, 5, u32::MAX]);
    }

    #[test]
    fn one_that_comes_back_has_its_old_place() {
        let gone = Changes::from([(Key::Container(2), Some(Value::Container(Container::Gone)))]);
        let without = write(None, &wish(&Settings::new(), gone)).unwrap();
        assert_eq!(order(&without), [1, 3, 4, 5, u32::MAX]);
        let before = read(Some(&without)).known.settings;
        let back = Changes::from([(Key::Container(2), None), (Key::Container(1), None)]);
        let back = write(Some(&without), &wish(&before, back)).unwrap();
        assert_eq!(order(&back), [1, 2, 3, 4, 5, u32::MAX]);
        assert_eq!(read(Some(&back)).known, Known::default());
    }

    #[test]
    fn what_nobody_has_asked_for_stays() {
        let mut file = new();
        file["later"] = 3.into();
        file["identities"][0]["later"] = "x".into();
        file["identities"].as_array_mut().unwrap().insert(
            4,
            json!({"userContextId": 7, "public": true, "name": "Only here", "color": "red", "icon": "pet"}),
        );
        file["siteAssociations"] = json!({"bank.example": {"userContextId": 3, "includeSubdomains": false},
            "work.example": {"userContextId": 2, "includeSubdomains": true}});
        let written = write(Some(&json::write(&file)), &wish(&Settings::new(), some())).unwrap();
        let new = parse(&written).unwrap();
        assert_eq!(new["later"], 3);
        assert_eq!(new["identities"][1]["later"], "x");
        assert_eq!(order(&written), [6, 1, 2, 4, 9, 7, 5, u32::MAX]);
        assert!(new["siteAssociations"].get("bank.example").is_none());
        assert_eq!(new["siteAssociations"]["work.example"]["userContextId"], 2);
    }

    #[test]
    fn a_file_that_nobody_knows_is_unknown_and_stays() {
        let with = |name: &str, value: Json| {
            let mut file = new();
            file[name] = value;
            json::write(&file)
        };
        let twice =
            json!([{"userContextId": 1, "public": true}, {"userContextId": 1, "public": true}]);
        for file in [
            with("version", 10.into()),
            with("version", 5.into()),
            with("version", "9".into()),
            with("lastUserContextId", Json::Null),
            with("identities", json!({})),
            with("identities", json!([{"public": true}])),
            with("identities", json!([{"userContextId": -1}])),
            with("identities", twice),
            b"".to_vec(),
            b"[]".to_vec(),
        ] {
            let found = read(Some(&file));
            assert_eq!(found.known, Known::unknown(Part::Containers));
            assert!(write(Some(&file), &wish(&Settings::new(), some())).is_err());
        }
    }

    /// An extension can make a container with any name.
    #[test]
    fn a_strange_name_is_unknown_and_the_others_are_not() {
        let mut file = new();
        let all = file["identities"].as_array_mut().unwrap();
        for (number, name) in [(6, "a\u{202e}b".into()), (7, "x".repeat(300_000))] {
            all.push(json!({"userContextId": number, "public": true, "name": name, "color": "red", "icon": "pet"}));
        }
        all.push(json!({"userContextId": 8, "public": true, "name": "Fine", "color": "toolbar", "icon": "pet"}));
        let known = read(Some(&json::write(&file))).known;
        assert_eq!(
            known.settings,
            Settings::from([(Key::Container(8), here("Fine", "gray", "pet").unwrap())])
        );
        assert!(known.unknown.has(&Key::Container(6)) && known.unknown.has(&Key::Container(7)));
        assert!(!known.unknown.has(&Key::ContainerOrder), "nobody moved one");
        // Its place is a part of the order, so nobody can say that one either.
        file["identities"].as_array_mut().unwrap().rotate_right(3);
        let known = read(Some(&json::write(&file))).known;
        assert!(known.unknown.has(&Key::ContainerOrder));
        assert_eq!(known.settings.len(), 1);
    }

    #[test]
    fn no_byte_makes_it_fall_over() {
        let file = json::write(&new());
        for at in 0..file.len() {
            for byte in (0..=255).step_by(3) {
                let mut changed = file.clone();
                changed[at] = byte;
                let _ = read(Some(&changed));
                let _ = write(Some(&changed), &wish(&Settings::new(), some()));
            }
        }
    }
}
