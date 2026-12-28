//! Looking into a setup with the schema in hand, so that a new setting needs no change here.

use crate::limits::sha256;
use crate::{Error, store};
use doma_profile::{Activation, Entry, Kind, NeedsSystem, Schema, Scope, Setup};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

fn at<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    key.split('.').try_fold(value, |value, key| value.get(key))
}

/// Calls `found` for every path of an asset in a setup or a single TOML file.
pub(crate) fn assets(settings: &mut Value, found: &mut dyn FnMut(&mut String)) {
    for entry in &Schema::current().profile {
        let mut value = Some(&mut *settings);
        for key in entry.key.split('.') {
            value = value.and_then(|value| value.get_mut(key));
        }
        if let Some(value) = value {
            assets_in(&entry.value, value, found);
        }
    }
}

fn assets_in(kind: &Kind, value: &mut Value, found: &mut dyn FnMut(&mut String)) {
    match (kind, value) {
        (Kind::Text { format }, Value::String(path)) if format.names_file(path) => found(path),
        (Kind::List { of, .. }, Value::Array(items)) => {
            items.iter_mut().for_each(|item| assets_in(of, item, found));
        }
        (Kind::Map { of, .. }, Value::Object(items)) => {
            items
                .values_mut()
                .for_each(|item| assets_in(of, item, found));
        }
        (Kind::Table { fields, .. }, Value::Object(table)) => {
            for field in fields {
                if let Some(value) = table.get_mut(&field.key) {
                    assets_in(&field.value, value, found);
                }
            }
        }
        _ => {}
    }
}

/// Gives every asset a place in `assets/` and writes that into the setup. Returns where each one comes from.
///
/// In a profile, an asset can be in `hosts/thinkpad/assets/`. The name of a computer has no business in a snapshot, and
/// the same picture shouldn't give another ID because of it.
pub(crate) fn place_assets(setup: &mut Setup) -> Result<BTreeMap<String, String>, Error> {
    let odd = |error| Error::Source(format!("Doma can't write down the setup: {error}."));
    let mut value = serde_json::to_value(&*setup).map_err(odd)?;
    let mut places: BTreeMap<String, String> = BTreeMap::new();
    assets(&mut value, &mut |path| {
        if let Some((place, _)) = places.iter().find(|(_, from)| *from == path) {
            *path = place.clone();
            return;
        }
        let name = Path::new(path.as_str());
        let part =
            |part: Option<&std::ffi::OsStr>| part.map(|part| part.to_string_lossy().into_owned());
        let stem = part(name.file_stem()).unwrap_or_else(|| "file".into());
        let ending = part(name.extension()).map_or(String::new(), |ending| format!(".{ending}"));
        let mut place = format!("assets/{stem}{ending}");
        let mut number = 2;
        // Two folders can each have a `harbor.jpg`.
        while places.contains_key(&place) {
            place = format!("assets/{stem}-{number}{ending}");
            number += 1;
        }
        places.insert(place.clone(), std::mem::replace(path, place));
    });
    *setup = serde_json::from_value(value).map_err(odd)?;
    Ok(places)
}

/// The settings that `wanted` picks, by their key.
fn pick(setup: &Setup, wanted: impl Fn(&Entry) -> bool) -> Result<Value, Error> {
    let setup = serde_json::to_value(setup)
        .map_err(|error| Error::Source(format!("Doma can't write down the setup: {error}.")))?;
    let picked: Map<String, Value> = Schema::current()
        .profile
        .iter()
        .filter(|entry| wanted(entry))
        .filter_map(|entry| Some((entry.key.clone(), at(&setup, &entry.key)?.clone())))
        .collect();
    Ok(picked.into())
}

/// Settings that belong to the setup itself, and not to the person who uses it.
pub(crate) fn of_the_desktop(setup: &Setup) -> Result<Value, Error> {
    pick(setup, |entry| {
        // Both lists are about the files of one person, although they go along in a share.
        entry.scope == Scope::System
            && !matches!(entry.key.as_str(), "keep.folders" | "keep.files" | "files")
    })
}

/// Settings that only a build can put into effect, and the assets they name.
pub(crate) fn of_the_system(setup: &Setup) -> Result<(Value, Vec<String>), Error> {
    let needs_build =
        |entry: &Entry| matches!(entry.activation, Activation::Rebuild | Activation::Reboot);
    let mut picked = pick(setup, needs_build)?;
    // Most apps don't, but a few do.
    let apps = setup.system_apps(NeedsSystem::own());
    if !apps.is_empty() {
        picked["software.apps"] = apps.into();
    }
    let mut named = Vec::new();
    for entry in Schema::current().profile.iter().filter(|e| needs_build(e)) {
        if let Some(value) = picked.get(&entry.key) {
            assets_in(&entry.value, &mut value.clone(), &mut |path| {
                named.push(path.clone());
            });
        }
    }
    Ok((picked, named))
}

/// A hash of some JSON, whatever the order of its keys.
pub(crate) fn key(value: Value) -> String {
    sha256(store::canonical(value).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(wallpaper: &str, certificates: &[&str]) -> Setup {
        serde_json::from_value(serde_json::json!({
            "schema": 1,
            "name": "Amber",
            "build": "1.0",
            "appearance": { "wallpaper": { "file": wallpaper } },
            "network": { "certificates": certificates }
        }))
        .unwrap()
    }

    #[test]
    fn assets_get_a_place_without_the_names_of_computers() {
        let mut one = setup(
            "hosts/thinkpad/assets/a.pem",
            &["ca/a.pem", "a.pem", "ca/a.pem", "b"],
        );
        let places = place_assets(&mut one).unwrap();
        assert_eq!(one.appearance.wallpaper.unwrap().file, "assets/a.pem");
        assert_eq!(
            one.network.certificates,
            [
                "assets/a-2.pem",
                "assets/a-3.pem",
                "assets/a-2.pem",
                "assets/b"
            ]
        );
        let expected = [
            ("assets/a-2.pem", "ca/a.pem"),
            ("assets/a-3.pem", "a.pem"),
            ("assets/a.pem", "hosts/thinkpad/assets/a.pem"),
            ("assets/b", "b"),
        ];
        assert_eq!(places, expected.map(|(a, b)| (a.into(), b.into())).into());
    }

    /// A name of Doma's own in a snapshot can't be taken by an asset.
    #[test]
    fn every_asset_ends_up_in_its_folder() {
        for path in [
            "setup.json",
            "snapshot.json",
            "doma-source/flake.nix",
            ".jpg",
            "a..jpg",
        ] {
            let mut one = setup(path, &[]);
            let places = place_assets(&mut one).unwrap();
            let place = one.appearance.wallpaper.unwrap().file;
            assert_eq!(places[&place], path);
            assert_eq!(
                Path::new(&place).parent(),
                Some(Path::new("assets")),
                "{place}"
            );
        }
    }
}
