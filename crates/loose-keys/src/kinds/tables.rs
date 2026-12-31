//! Files in TOML: Cargo's and Hetzner's.

use super::{At, Left, Needs, Odd, Taken, UNREADABLE, went};
use crate::Secret;
use crate::outside::{Entry, Sort};
use toml_edit::{DocumentMut, Item};

fn read(text: &str) -> Result<DocumentMut, Odd> {
    // The error of the reader has the line with the key in it.
    text.parse().map_err(|_| Odd(UNREADABLE.into()))
}

/// `[registry] token = "..."` for crates.io, and `[registries.NAME] token = "..."` for others. Nothing if nobody can read it.
pub(super) fn cargo(text: &str) -> Option<Vec<Secret>> {
    let file = read(text).ok()?;
    let own = file.get("registry").and_then(Item::as_table_like);
    let others = file.get("registries").and_then(Item::as_table_like);
    let others = others.into_iter().flat_map(|all| all.iter());
    let others = others.filter_map(|(_, one)| one.as_table_like());
    let values = own.into_iter().chain(others).flat_map(|table| {
        let names = ["token", "secret-key"].into_iter();
        names.filter_map(|name| table.get(name)?.as_str())
    });
    let values = values.filter(|value| !value.is_empty());
    Some(values.map(Secret::new).collect())
}

/// `[[contexts]] name = "shop" token = "..."`.
pub(super) fn hetzner(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut file = read(text)?;
    let mut entries = Vec::new();
    let contexts = file
        .get_mut("contexts")
        .and_then(Item::as_array_of_tables_mut);
    let is_one = contexts.as_ref().is_some_and(|all| all.len() == 1);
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
            name: match is_one {
                true => "Hetzner".into(),
                false => format!("Hetzner {name}"),
            },
            purpose: format!("hcloud:{name}"),
            user: None,
            values: vec![("HCLOUD_TOKEN".into(), Secret::new(token))],
            note: at.note(),
            was_in: at.short(),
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
