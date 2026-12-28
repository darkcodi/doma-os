//! Where the windows of an app were last, and how large. The next one opens there.

use std::collections::BTreeMap;
use std::sync::Arc;

use doma_session_manager::names;
use serde::{Deserialize, Serialize};

use super::display::Spot;
use super::half::Half;
use super::saved::{self, SavedSpot};

/// So many places are kept. After that, the one that hasn't been used for the longest time goes.
const MOST: usize = 1000;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Remembered {
    pub spot: Spot,
    pub maximized: bool,
    pub half: Option<Half>,
    used: u64,
}

type Name = (Arc<str>, Option<Arc<str>>);

/// Places by app and key.
#[derive(Debug, Clone, Default)]
pub(super) struct Places {
    places: BTreeMap<Name, Remembered>,
    clock: u64,
    /// Something is different from what was saved last.
    pub changed: bool,
}

impl Places {
    pub fn get(&self, app: &Arc<str>, key: &Option<Arc<str>>) -> Option<&Remembered> {
        self.places.get(&(app.clone(), key.clone()))
    }

    /// An app without a name can't be told from another one, so nothing is remembered for it.
    pub fn put(
        &mut self,
        app: &Arc<str>,
        key: &Option<Arc<str>>,
        spot: Spot,
        maximized: bool,
        half: Option<Half>,
    ) {
        if app.is_empty() || spot.size.is_empty() {
            return;
        }
        self.clock += 1;
        let place = Remembered {
            spot,
            maximized,
            half,
            used: self.clock,
        };
        let before = self
            .places
            .insert((app.clone(), key.clone()), place.clone());
        let what = |place: Remembered| (place.spot, place.maximized, place.half);
        self.changed |= before.is_none_or(|before| what(before) != what(place));
        if self.places.len() > MOST {
            let oldest = self
                .places
                .iter()
                .min_by_key(|(_, place)| place.used)
                .map(|(name, _)| name.clone());
            if let Some(oldest) = oldest {
                self.places.remove(&oldest);
            }
        }
    }

    /// A folder has another path now, and so has everything in it.
    pub fn rename(&mut self, app: &str, from: &str, to: &str) {
        let old: Vec<_> = self
            .places
            .keys()
            .filter_map(|name| {
                let key = name.1.as_deref()?;
                (&*name.0 == app)
                    .then(|| renamed(key, from, to))
                    .flatten()
                    .map(|new| (name.clone(), new))
            })
            .collect();
        for (name, new) in old {
            if let Some(place) = self.places.remove(&name) {
                self.places.insert((name.0, Some(new.into())), place);
                self.changed = true;
            }
        }
    }

    pub fn save(&self) -> SavedPlaces {
        let mut places: Vec<_> = self.places.iter().collect();
        places.sort_by_key(|(_, place)| place.used);
        SavedPlaces {
            version: saved::VERSION,
            places: places
                .into_iter()
                .map(|((app, key), place)| SavedPlace {
                    app: app.to_string(),
                    key: key.as_deref().map(str::to_owned),
                    spot: SavedSpot::from(&place.spot),
                    maximized: place.maximized,
                    half: place.half,
                })
                .collect(),
        }
    }

    pub fn restore(saved: SavedPlaces) -> Self {
        let mut places = Places::default();
        for place in saved.places {
            places.put(
                &names::present(&place.app).into(),
                &place.key.map(Into::into),
                place.spot.into(),
                place.maximized,
                place.half,
            );
        }
        places.changed = false;
        places
    }
}

/// `key` after `from` was renamed to `to`, if it is that folder or in it.
pub(super) fn renamed(key: &str, from: &str, to: &str) -> Option<String> {
    let rest = key.strip_prefix(from)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
}

/// All remembered places, as they are written to a file. The ones used last come last.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SavedPlaces {
    /// For people who look into the file. No version refuses the file of another one.
    #[serde(deserialize_with = "saved::or_default")]
    pub version: u32,
    #[serde(deserialize_with = "saved::each")]
    pub places: Vec<SavedPlace>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SavedPlace {
    pub app: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "saved::or_default"
    )]
    pub key: Option<String>,
    #[serde(flatten)]
    pub spot: SavedSpot,
    /// Older versions called it `zoomed`.
    #[serde(default, alias = "zoomed", deserialize_with = "saved::or_default")]
    pub maximized: bool,
    /// Versions before this one open the window at its spot.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "saved::or_default"
    )]
    pub half: Option<Half>,
}

#[cfg(test)]
mod tests {
    use super::super::geometry::{Point, Size};
    use super::*;

    fn spot(x: i32) -> Spot {
        Spot {
            display: "Dell".into(),
            offset: Point::new(x, 20),
            size: Size::new(400, 300),
            area: Size::new(1920, 1080),
        }
    }

    fn put(places: &mut Places, key: &str, x: i32) {
        places.put(&"explorer".into(), &Some(key.into()), spot(x), false, None);
    }

    fn x(places: &Places, key: &str) -> Option<i32> {
        places
            .get(&"explorer".into(), &Some(key.into()))
            .map(|place| place.spot.offset.x)
    }

    #[test]
    fn every_folder_has_its_own_place() {
        let mut places = Places::default();
        put(&mut places, "~/Projects", 10);
        put(&mut places, "~/Music", 20);
        put(&mut places, "~/Projects", 30);
        assert_eq!(x(&places, "~/Projects"), Some(30));
        assert_eq!(x(&places, "~/Music"), Some(20));
        assert_eq!(places.get(&"explorer".into(), &None), None);
    }

    #[test]
    fn a_renamed_folder_takes_its_place_along() {
        let mut places = Places::default();
        put(&mut places, "~/Work", 1);
        put(&mut places, "~/Work/sketches", 2);
        put(&mut places, "~/Workroom", 3);
        places.rename("explorer", "~/Work", "~/Projects");
        assert_eq!(x(&places, "~/Projects"), Some(1));
        assert_eq!(x(&places, "~/Projects/sketches"), Some(2));
        assert_eq!(x(&places, "~/Workroom"), Some(3), "only whole names count");
        assert_eq!(x(&places, "~/Work"), None);
    }

    #[test]
    fn the_place_that_was_not_used_for_the_longest_time_goes_first() {
        let mut places = Places::default();
        for n in 0..MOST {
            put(&mut places, &format!("~/{n}"), 0);
        }
        put(&mut places, "~/0", 0);
        put(&mut places, "~/one-more", 0);
        assert_eq!(places.places.len(), MOST);
        assert_eq!(x(&places, "~/0"), Some(0));
        assert_eq!(x(&places, "~/1"), None);
        let again = Places::restore(places.save());
        assert_eq!(again.save(), places.save(), "the order is saved too");
    }

    #[test]
    fn only_a_difference_has_to_be_saved() {
        let mut places = Places::default();
        put(&mut places, "~", 5);
        assert!(std::mem::take(&mut places.changed));
        put(&mut places, "~", 5);
        assert!(!places.changed);
        places.put(&"".into(), &None, spot(1), false, None);
        assert!(!places.changed, "an app without a name has no place");
    }
}
