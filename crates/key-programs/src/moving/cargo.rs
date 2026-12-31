//! Cargo: its tokens stand in `credentials.toml`, and its settings in `config.toml` say who else has some.

use super::{After, Change, Failed, Open, Places, Plan, Uses, odd, title};

use crate::cargo::{CRATES_IO, PROGRAM, entry, server};
use doma_keys::Secret;
use std::path::PathBuf;
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, Value};
use zeroize::Zeroizing;

const PROVIDERS: &str = "global-credential-providers";
/// Cargo's own way with its file. The last one of a list is asked first.
const ITS_FILE: &str = "cargo:token";

/// The one of the two names that Cargo reads.
fn file(places: &Places, name: &str) -> PathBuf {
    let old = places.cargo.join(name);
    match old.exists() {
        true => old,
        false => old.with_extension("toml"),
    }
}

fn parse(places: &Places, open: &Open) -> Result<DocumentMut, Failed> {
    // The error of the reader has the line with the token in it.
    open.text().parse().map_err(|_| {
        Failed::Odd(format!(
            "{} isn't written as Cargo writes it. It stays as it is.",
            places.short(&open.path)
        ))
    })
}

/// The registries with a token of their own in Cargo's file.
fn registries(file: &DocumentMut) -> Vec<String> {
    let mut found = Vec::new();
    let has = |table: Option<&Item>| {
        let token = table
            .and_then(Item::as_table_like)
            .and_then(|table| table.get("token"));
        token
            .and_then(Item::as_str)
            .is_some_and(|token| !token.is_empty())
    };
    if has(file.get("registry")) {
        found.push(CRATES_IO.to_owned());
    }
    if let Some(all) = file.get("registries").and_then(Item::as_table_like) {
        for (name, table) in all.iter() {
            if has(Some(table)) && !found.iter().any(|own| own == name) {
                found.push(name.into());
            }
        }
    }
    found
}

fn table<'a>(file: &'a mut DocumentMut, registry: &str) -> Vec<&'a mut dyn TableLike> {
    let mut found: Vec<&mut dyn TableLike> = Vec::new();
    for (name, item) in file.iter_mut() {
        let Some(own) = item.as_table_like_mut() else {
            continue;
        };
        match name.get() {
            "registry" if registry == CRATES_IO => found.push(own),
            "registries" => {
                let inside = own.get_mut(registry).and_then(Item::as_table_like_mut);
                found.extend(inside);
            }
            _ => {}
        }
    }
    found
}

/// Moves the tokens of all registries whose server is known.
pub fn cargo(places: &Places) -> Result<Plan, Failed> {
    let credentials = Open::at(places, &file(places, "credentials"))?;
    let name = places.short(&credentials.path);
    let mut text = parse(places, &credentials)?;
    let settings = parse(places, &Open::at(places, &file(places, "config"))?)?;
    let mut plan = Plan::default();
    for registry in registries(&text) {
        let said = title(&registry);
        let own = settings
            .get("registries")
            .and_then(|all| all.get(&registry));
        let index = own.and_then(|own| own.get("index")).and_then(Item::as_str);
        let index = match registry.as_str() {
            CRATES_IO => Some("sparse+https://index.crates.io/".to_owned()),
            // As Cargo reads it.
            other => index.map(Into::into).or_else(|| {
                let other = other.to_uppercase().replace('-', "_");
                std::env::var(format!("CARGO_REGISTRIES_{other}_INDEX")).ok()
            }),
        };
        let Some(index) = index else {
            plan.notes.push(format!(
                "The token of {said} stays in {name}, because the settings of Cargo don't say which server it is for."
            ));
            continue;
        };
        let of_the_registry = match registry.as_str() {
            CRATES_IO => settings.get("registry"),
            _ => own,
        };
        if of_the_registry.is_some_and(|own| own.get("credential-provider").is_some()) {
            plan.notes.push(format!(
                "The token of {said} stays in {name}, because the settings of Cargo name another program for it."
            ));
            continue;
        }
        let mut token = None;
        for table in table(&mut text, &registry) {
            let own = table.remove("token");
            token = token.or(own.as_ref().and_then(Item::as_str).map(Secret::new));
        }
        let Some(token) = token else { continue };
        plan.entries
            .push(entry(&registry, server(&index), token).moved_from(&name));
    }
    if plan.entries.is_empty() {
        return Ok(plan);
    }
    plan.changes.extend(cargo_asks_doma(places)?.changes);
    tidy(&mut text);
    let says = match plan.entries.len() {
        1 => format!("The token goes out of {name}."),
        count => format!("{count} tokens go out of {name}."),
    };
    let left = text.to_string();
    plan.changes.push(Change {
        path: credentials.path,
        before: credentials.before,
        after: match left.trim().is_empty() {
            true => After::Gone,
            false => After::Text(Zeroizing::new(left)),
        },
        says,
    });
    Ok(plan)
}

/// Takes away what is empty now.
fn tidy(file: &mut DocumentMut) {
    if let Some(all) = file.get_mut("registries").and_then(Item::as_table_like_mut) {
        let is_empty = |item: &Item| item.as_table_like().is_some_and(TableLike::is_empty);
        let empty: Vec<String> = all
            .iter()
            .filter(|(_, own)| is_empty(own))
            .map(|(name, _)| name.into())
            .collect();
        for name in empty {
            all.remove(&name);
        }
    }
    for name in ["registries", "registry"] {
        let own = file.get(name).and_then(Item::as_table_like);
        if own.is_some_and(TableLike::is_empty) {
            file.remove(name);
        }
    }
}

fn look(places: &Places, name: &str) -> Option<(DocumentMut, Open)> {
    let open = Open::at(places, &file(places, name)).ok()?;
    Some((parse(places, &open).ok()?, open))
}

/// Whether Cargo's own file has a token for this registry.
pub(crate) fn cargo_has_a_token(registry: &str) -> bool {
    let file = Places::of_the_owner().and_then(|places| look(&places, "credentials"));
    file.is_some_and(|(text, _)| registries(&text).iter().any(|own| own == registry))
}

/// For **Status**.
pub fn cargo_is(places: &Places) -> Uses {
    if let Some((text, open)) = look(places, "credentials")
        && !registries(&text).is_empty()
    {
        return Uses::AFile(places.short(&open.path));
    }
    let settings = look(places, "config").map(|(text, _)| text);
    let list = settings
        .as_ref()
        .and_then(|text| text.get("registry")?.get(PROVIDERS)?.as_array());
    let asks = list.is_some_and(|list| list.iter().any(|one| one.as_str() == Some(PROGRAM)));
    if asks { Uses::DomaKeys } else { Uses::Nothing }
}

/// Only the setting that has Cargo ask Doma Keys, for every registry. For one that isn't in there, Cargo goes on to its own file.
pub fn cargo_asks_doma(places: &Places) -> Result<Plan, Failed> {
    let config = Open::at(places, &file(places, "config"))?;
    let name = places.short(&config.path);
    let mut text = parse(places, &config)?;
    let registry = text
        .entry("registry")
        .or_insert_with(|| Item::Table(Table::new()));
    let Some(registry) = registry.as_table_like_mut() else {
        return odd(format!("{name} isn't written as Cargo reads it."));
    };
    match registry.get_mut(PROVIDERS) {
        None => {
            let ours: Array = [ITS_FILE, PROGRAM].into_iter().collect();
            registry.insert(PROVIDERS, Item::Value(Value::Array(ours)));
        }
        Some(list) => match list.as_array_mut() {
            Some(list) if list.iter().any(|one| one.as_str() == Some(PROGRAM)) => {
                return Ok(Plan::default());
            }
            Some(list) => list.push(PROGRAM),
            None => {
                return odd(format!(
                    "{name} has something else than a list as {PROVIDERS}."
                ));
            }
        },
    }
    let says = format!("Cargo asks Doma Keys for tokens: {PROVIDERS} in {name}.");
    let text = Zeroizing::new(text.to_string());
    Ok(Plan {
        changes: config.change(text, says).into_iter().collect(),
        ..Plan::default()
    })
}

/// The origins of all entries that belong to Cargo, out of those that Doma Keys has.
pub fn cargo_origins(names: &[doma_keys::Name]) -> Vec<String> {
    let from = names.iter().map(|name| name.from.clone());
    from.filter(|from| from.starts_with("cargo:")).collect()
}

/// Puts the tokens of these registries back into Cargo's file. One that has another token there already keeps it, because that is newer.
pub fn cargo_back(places: &Places, tokens: &[(&str, Secret)]) -> Result<Plan, Failed> {
    let credentials = Open::at(places, &file(places, "credentials"))?;
    let name = places.short(&credentials.path);
    let mut text = parse(places, &credentials)?;
    let there = registries(&text);
    let mut plan = Plan::default();
    for (registry, token) in tokens {
        if there.iter().any(|own| own == registry) {
            plan.notes.push(format!(
                "{name} has a token for {} already, and keeps it.",
                title(registry)
            ));
            continue;
        }
        let new = || Item::Table(Table::new());
        let broken = || Failed::Odd(format!("{name} isn't written as Cargo writes it."));
        let own = match *registry {
            CRATES_IO => text.entry("registry").or_insert_with(new),
            other => {
                let all = text.entry("registries").or_insert_with(|| {
                    let mut all = Table::new();
                    all.set_implicit(true);
                    Item::Table(all)
                });
                let all = all.as_table_like_mut().ok_or_else(broken)?;
                all.entry(other).or_insert_with(new)
            }
        };
        let own = own.as_table_like_mut().ok_or_else(broken)?;
        own.insert("token", toml_edit::value(token.reveal()));
    }
    let text = Zeroizing::new(text.to_string());
    let says = format!("The tokens are in {name} again.");
    plan.changes.extend(credentials.change(text, says));

    let config = Open::at(places, &file(places, "config"))?;
    let name = places.short(&config.path);
    let mut text = parse(places, &config)?;
    if let Some(registry) = text.get_mut("registry").and_then(Item::as_table_like_mut)
        && let Some(list) = registry.get_mut(PROVIDERS).and_then(Item::as_array_mut)
    {
        list.retain(|one| one.as_str() != Some(PROGRAM));
        let is_usual = list.iter().all(|one| one.as_str() == Some(ITS_FILE));
        if is_usual {
            registry.remove(PROVIDERS);
        }
        tidy(&mut text);
    }
    let says = format!("Cargo doesn't ask Doma Keys any more: {name}.");
    let text = Zeroizing::new(text.to_string());
    plan.changes.extend(config.change(text, says));
    Ok(plan)
}
