//! A `.env`: its keys move into one entry, and each leaves a reference. `doma keys run` brings them back into the environment.

use super::{
    After, Change, Failed, Open, Places, Plan, Value, Zeroizing, odd, title, values, written,
};
use doma_keys::{NewEntry, Secret, field};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// What looks like a key or a password. A port or a name stays.
    Keys,
    All,
}

/// `.env`, `.env.production`, `shop.env`
fn is_env(name: &str) -> bool {
    name == ".env" || name.starts_with(".env.") || name.ends_with(".env")
}

fn parts(file: &Path) -> Option<(&Path, &str)> {
    let name = file.file_name()?.to_str()?;
    let folder = file.parent()?;
    (file.is_absolute() && is_env(name)).then_some((folder, name))
}

/// Where its entry comes from. `.env` belongs to the project, and `.env.production` has the same names with other values.
pub fn env_origin(file: &Path) -> Option<String> {
    let (folder, name) = parts(file)?;
    let folder = folder.to_str()?;
    Some(match name {
        ".env" => format!("project:{folder}"),
        name => format!("project:{folder}/{name}"),
    })
}

/// The other way round, for an entry that knows the files it was in. **Only a file that has the name of a `.env`:** a program can have put the
/// entry there, and nothing of it may end up in `~/.bashrc`.
pub(super) fn file_of<'a>(
    places: &Places,
    origin: &str,
    was_in: impl Iterator<Item = &'a str>,
) -> Result<PathBuf, Failed> {
    let origin = Path::new(origin);
    let usual = match parts(origin) {
        Some(_) => origin.to_owned(),
        None => origin.join(".env"),
    };
    let known = was_in.map(|file| places.whole(file)).chain([usual]);
    let is_plain = |file: &PathBuf| {
        let mut parts = file.components();
        parts.all(|part| {
            matches!(
                part,
                std::path::Component::Normal(_) | std::path::Component::RootDir
            )
        })
    };
    let mut known = known.filter(|file| parts(file).is_some() && is_plain(file));
    known
        .find(|file| file.parent().is_some_and(Path::is_dir))
        .ok_or_else(|| {
            Failed::Odd(format!(
                "The folder {} isn't there.",
                doma_guard::clean(&origin.to_string_lossy(), 200)
            ))
        })
}

/// `shop`, or `shop.production` for `.env.production`.
fn usual_title(file: &Path) -> Option<String> {
    let (folder, name) = parts(file)?;
    let project = folder.file_name()?.to_string_lossy();
    Some(title(&match name.strip_prefix(".env") {
        Some(rest) => format!("{project}{rest}"),
        None => format!("{project} {name}"),
    }))
}

/// Moves the keys of this file.
pub fn env(places: &Places, file: &Path, which: Which) -> Result<Plan, Failed> {
    let short = places.short(file);
    let (Some(origin), Some((folder, name))) = (env_origin(file), parts(file)) else {
        return odd(format!("{short} isn't a .env file."));
    };
    let open = Open::at(places, file)?;
    if open.before.is_none() {
        return odd(format!("There is no {short}."));
    }
    let text = open.text();
    let found = match which {
        Which::Keys => doma_key_finder::find(name, text.as_bytes()),
        Which::All => Vec::new(),
    };
    let is_key = |value: &Value| {
        let mut found = found.iter().filter(|found| !found.locked);
        which == Which::All || found.any(|found| value.range.contains(&found.range.start))
    };
    let all = values(text);
    let mut own: Vec<(String, Secret)> = Vec::new();
    let mut cuts = Vec::new();
    for value in &all {
        if value.text.is_empty() || value.reference().is_some() || !is_key(value) {
            continue;
        }
        // Of two with the same name, the last one counts. The other one would be lost.
        let last = all.iter().rfind(|other| other.name == value.name);
        if last.is_some_and(|last| last.text != value.text) {
            return odd(format!(
                "“{}” stands twice in {short}, with two values. Leave only the one that counts, and try it again.",
                value.name
            ));
        }
        if last.is_some_and(|last| last.range == value.range) {
            own.push((value.name.clone(), Secret::from(value.text.clone())));
        }
        cuts.push((value.range.clone(), value.name.clone()));
    }
    if own.is_empty() {
        return Ok(Plan::default());
    }
    let title = usual_title(file).unwrap_or_default();
    let folder = folder.to_string_lossy();
    let count = own.len();
    let entry = NewEntry::project(&title, &folder, own)
        .with(field::FROM, &origin)
        .moved_from(&short);
    let says = match count {
        1 => format!("A reference takes the place of the value in {short}."),
        count => format!("References take the place of {count} values in {short}."),
    };
    Ok(Plan {
        entries: vec![entry],
        changes: vec![Change {
            path: open.path,
            before: open.before,
            after: After::References(cuts),
            says,
        }],
        notes: vec![
            "Start the project with “doma keys run --” and its command, so that it gets them."
                .into(),
        ],
        ..Plan::default()
    })
}

/// Puts the values of an entry back into this file. What somebody has written there in the meantime stays.
pub fn env_back(
    places: &Places,
    file: &Path,
    entry: &str,
    own: &[(String, Secret)],
) -> Result<Plan, Failed> {
    let short = places.short(file);
    if parts(file).is_none() {
        return odd(format!("{short} isn't a .env file."));
    }
    if let Some((name, _)) = own.iter().find(|(name, _)| !crate::env::is_name(name)) {
        let name = doma_guard::clean(name, 60);
        return odd(format!("“{name}” can't be a name in a .env file."));
    }
    // The entry can have another name by now than when its values moved.
    let usual = usual_title(file);
    let is_ours = |of: &str| of == entry || usual.as_deref() == Some(of);
    let open = Open::at(places, file)?;
    let text = open.text();
    let there = values(text);
    let mut new = Zeroizing::new(String::with_capacity(text.len() * 4 + 4096));
    let mut at = 0;
    for value in &there {
        let Some((of, name)) = value.reference().filter(|(of, _)| is_ours(of)) else {
            continue;
        };
        let Some((_, back)) = own.iter().find(|(own, _)| own == name) else {
            return odd(format!("“{of}” in Doma Keys has no {name} any more."));
        };
        new.push_str(&text[at..value.range.start]);
        new.push_str(&written(back.reveal()));
        at = value.range.end;
    }
    new.push_str(&text[at..]);
    for (name, back) in own {
        let is_there = |value: &Value| {
            let of = value.reference().filter(|(of, _)| is_ours(of));
            value.name == *name || of.is_some_and(|(_, own)| own == name)
        };
        if !there.iter().any(is_there) {
            if !new.is_empty() && !new.ends_with('\n') {
                new.push('\n');
            }
            new.push_str(name);
            new.push('=');
            new.push_str(&written(back.reveal()));
            new.push('\n');
        }
    }
    Ok(Plan {
        changes: open
            .change(new, format!("The values are in {short} again."))
            .into_iter()
            .collect(),
        ..Plan::default()
    })
}
