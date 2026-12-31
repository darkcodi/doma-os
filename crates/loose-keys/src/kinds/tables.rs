//! Files in TOML: Cargo's and Hetzner's.

use super::{At, Left, Needs, Odd, Taken, UNREADABLE, went};
use crate::outside::{Entry, Sort};
use crate::{Secret, Way};
use toml_edit::{DocumentMut, Item, TableLike};

fn read(text: &str) -> Result<DocumentMut, Odd> {
    // The error of the reader has the line with the key in it.
    text.parse().map_err(|_| Odd(UNREADABLE.into()))
}

/// `[registry] token = "..."` for crates.io, and `[registries.NAME] token = "..."` for others.
pub(super) fn cargo(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut file = read(text)?;
    let mut entries = Vec::new();
    let mut take = |table: &mut dyn TableLike, registry: &str| {
        for name in ["token", "secret-key"] {
            let Some(value) = table
                .get(name)
                .and_then(Item::as_str)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let name_of = match registry {
                "crates-io" => "crates.io",
                other => other,
            };
            entries.push(Entry {
                sort: Sort::Token,
                name: name_of.into(),
                purpose: format!("cargo:{registry}"),
                user: None,
                values: vec![(name.into(), Secret::new(value))],
                public: None,
                note: at.note(),
            });
            table.remove(name);
        }
    };
    if let Some(table) = file.get_mut("registry").and_then(Item::as_table_like_mut) {
        take(table, "crates-io");
    }
    if let Some(registries) = file.get_mut("registries").and_then(Item::as_table_like_mut) {
        let names: Vec<String> = registries.iter().map(|(name, _)| name.into()).collect();
        for name in names {
            if let Some(table) = registries.get_mut(&name).and_then(Item::as_table_like_mut) {
                take(table, &name);
            }
        }
    }
    let left = format!("{}\n{file}", went("#", "The token"));
    Ok(Taken {
        entries,
        left: Left::Text(left),
        needs: Needs::Vault(Way::Cargo),
    })
}

/// `[[contexts]] name = "shop" token = "..."`.
pub(super) fn hetzner(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut file = read(text)?;
    let mut entries = Vec::new();
    let contexts = file
        .get_mut("contexts")
        .and_then(Item::as_array_of_tables_mut);
    for context in contexts.into_iter().flat_map(|all| all.iter_mut()) {
        let name = context
            .get("name")
            .and_then(Item::as_str)
            .unwrap_or("hcloud")
            .to_owned();
        let Some(token) = context
            .get("token")
            .and_then(Item::as_str)
            .filter(|token| !token.is_empty())
        else {
            continue;
        };
        entries.push(Entry {
            sort: Sort::Token,
            name: format!("Hetzner {name}"),
            purpose: format!("hcloud:{name}"),
            user: None,
            values: vec![("HCLOUD_TOKEN".into(), Secret::new(token))],
            public: None,
            note: at.note(),
        });
        context.insert("token", toml_edit::value(""));
    }
    let left = format!("{}\n{file}", went("#", "The token"));
    Ok(Taken {
        entries,
        left: Left::Text(left),
        needs: Needs::Nothing,
    })
}
