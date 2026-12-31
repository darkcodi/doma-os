//! Which files only some programs may open, as the profile has it: `protected-files.toml` in the folder of one computer.
//!
//! ```toml
//! [ssh-keys]
//! refuse = ["openssh*:bin/ssh-add"]
//!
//! ["~/Documents"]
//! allow = ["libreoffice:*"]
//! ```
//!
//! It has only what differs from Doma's own list, so most computers don't have it. It is a file of its own for the same reason as the
//! [answers about apps](crate::answers): an older Doma refuses keys that it doesn't know. **What counts is with the guard** (`crates/guard`),
//! which asks the owner before anything in here opens something.

use crate::tree::{Kind, Name, Store, Tree};
use doma_guard::files::{Change, Program, Rules};
use doma_profile::{Activation, Difference};
use std::collections::BTreeSet;
use toml_edit::{DocumentMut, Item, TableLike, Value};

/// Relative to the folder of the computer.
pub const PROTECTED: &str = "protected-files.toml";
/// The key of a difference in it.
pub const KEY: &str = "protected-files";
/// More than any list has. Somebody else can have written the file.
pub const LARGEST: usize = 1 << 18;

const ABOUT: &str = "# Which files only some programs may open. Doma writes this.\n";

/// `None`: it is no TOML, or too much of it. Then it says nothing, and takes nothing away.
pub fn read(text: &str) -> Option<Rules> {
    if text.len() > LARGEST {
        return None;
    }
    let file: DocumentMut = text.parse().ok()?;
    let mut rules = Rules::default();
    for (key, item) in file.iter() {
        match (key, item.as_bool(), item.as_table_like()) {
            ("on", Some(on), _) => rules.on = on,
            (thing, None, Some(lines)) => _ = rules.things.insert(thing.into(), change(lines)),
            // From a newer Doma.
            _ => {}
        }
    }
    Some(rules)
}

fn change(lines: &dyn TableLike) -> Change {
    let programs = |name: &str| -> BTreeSet<Program> {
        let all = lines.get(name).and_then(Item::as_array).into_iter();
        let all = all.flatten().filter_map(Value::as_str);
        all.map(Program::from).collect()
    };
    Change {
        open: lines.get("open").and_then(Item::as_bool).unwrap_or(false),
        allow: programs("allow"),
        refuse: programs("refuse"),
    }
}

fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

/// The whole file. Empty if there is nothing to say, and then it isn't there.
pub fn write(rules: &Rules) -> String {
    if *rules == Rules::default() {
        return String::new();
    }
    let mut text = String::from(ABOUT);
    if !rules.on {
        text += "\non = false\n";
    }
    for (thing, change) in &rules.things {
        let name = toml_edit::Key::new(thing.as_str());
        text += &format!("\n[{}]\n", name.display_repr());
        if change.open {
            text += "open = true\n";
        }
        for (name, programs) in [("allow", &change.allow), ("refuse", &change.refuse)] {
            if !programs.is_empty() {
                let all: Vec<String> = programs
                    .iter()
                    .map(|one| quoted(&one.to_string()))
                    .collect();
                text += &format!("{name} = [{}]\n", all.join(", "));
            }
        }
    }
    text
}

/// What getting from one state to the other changes. `None` if it is no list on one of the sides.
pub(crate) fn difference(store: &Store, name: &Name, from: &Tree, to: &Tree) -> Option<Difference> {
    let rules = |tree: &Tree| match tree.get(name) {
        None => Some(Rules::default()),
        Some(entry) if entry.kind == Kind::Link => None,
        Some(entry) => read(&store.text(name, entry).ok()?),
    };
    said(&rules(from)?, &rules(to)?)
}

fn said(old: &Rules, new: &Rules) -> Option<Difference> {
    let steps = old.steps_to(new);
    // What opens something is said first, because only three are.
    let (opens, closes): (Vec<_>, Vec<_>) = steps.iter().partition(|step| old.opens(step));
    let sensitive = !opens.is_empty();
    let mut words: Vec<String> = opens
        .iter()
        .chain(&closes)
        .map(|step| step.words())
        .collect();
    let more = words.len().saturating_sub(3);
    words.truncate(3);
    if more > 0 {
        words.push(format!("{more} more"));
    }
    (!words.is_empty()).then(|| Difference {
        key: KEY.into(),
        text: format!("{NAME}: {}", words.join(", ")),
        activation: Activation::Immediate,
        sensitive,
        computers: Vec::new(),
    })
}

/// What a version with this change is called. No folder is in it.
pub(crate) const NAME: &str = "Protected files";

/// The words of a question about a part of the file that both sides have changed, by its key there: `"~/Documents".allow`.
pub(crate) fn label(key: &str) -> String {
    match key {
        "on" => "Whether your files are protected".into(),
        key => {
            let thing = key.strip_prefix('"').and_then(|key| key.split_once('"'));
            let thing = thing
                .or(key.split_once('.'))
                .map_or(key, |(thing, _)| thing);
            let what = doma_guard::files::in_words(thing);
            format!("Which programs may open {what}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_guard::files::Step;

    const TEXT: &str = r#"# Which files only some programs may open. Doma writes this.

on = false

[ssh-keys]
refuse = ["openssh*:bin/ssh-add"]

[telegram]
open = true

["~/Documents"]
allow = ["libreoffice:*", "restic:bin/restic"]
"#;

    #[test]
    fn a_file_says_the_same_again() {
        let rules = read(TEXT).unwrap();
        assert!(!rules.on && rules.things["telegram"].open);
        assert_eq!(rules.programs("~/Documents").len(), 2);
        assert_eq!(rules.programs("ssh-keys").len(), 2);
        let again = write(&rules);
        assert_eq!(read(&again).unwrap(), rules);
        // The folder comes last, as `~` does.
        assert_eq!(again, TEXT);
        assert_eq!(write(&Rules::default()), "");
        assert_eq!(read("").unwrap(), Rules::default());
    }

    #[test]
    fn nonsense_says_nothing() {
        for text in ["[", "on = ", &"#".repeat(LARGEST + 1)] {
            assert!(read(text).is_none());
        }
        // What a newer Doma has in there stays out, and so does what is no program.
        let odd = read("later = 3\non = \"no\"\n[ssh-keys]\nallow = [3, \"rm -rf /\"]\nask = 1\n");
        let odd = odd.unwrap();
        assert!(odd.on);
        let allow = &odd.things["ssh-keys"].allow;
        assert_eq!(allow.len(), 1);
        assert!(allow.iter().all(|one| matches!(one, Program::Other(_))));
        let name = "~/a\"]\nx = 1";
        let mut rules = Rules::default();
        rules.things.insert(name.into(), Change::default());
        assert_eq!(read(&write(&rules)).unwrap(), rules);
    }

    #[test]
    fn a_change_says_what_it_opens_first() {
        let old = Rules::default();
        let mut new = old.clone();
        for step in [
            Step::Add {
                folder: "~/Documents".into(),
                programs: Default::default(),
            },
            Step::Open {
                thing: "telegram".into(),
            },
        ] {
            assert!(new.apply(&step));
        }
        let change = said(&old, &new).unwrap();
        assert_eq!(
            change.text,
            "Protected files: open your Telegram to every program, protect ~/Documents"
        );
        assert!(change.sensitive);
        let back = said(&new, &old).unwrap();
        assert!(back.sensitive, "the folder is open again");
        assert!(said(&old, &old).is_none());
        assert_eq!(label("\"~/a.b\".allow"), "Which programs may open ~/a.b");
        assert_eq!(
            label("ssh-keys.refuse"),
            "Which programs may open your SSH keys"
        );
    }
}
