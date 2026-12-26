//! The menus of tray icons, `com.canonical.dbusmenu`.

use crate::model::plain;
use crate::model::tray::ItemEntry;
use std::collections::HashMap;
use zbus::{OwnedVariant, Variant};

/// One line with everything below it: its number, what it is like, and its children.
pub type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

/// No menu for people is deeper or longer, and one that is could keep the taskbar busy.
const DEEPEST: u32 = 6;
const MOST: usize = 400;

/// The lines of a menu, and the submenus that the app fills in only when it is told that they open.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Read {
    pub entries: Vec<ItemEntry>,
    pub empty: Vec<i32>,
}

pub fn read((_, _, children): &Layout) -> Read {
    let mut read = Read::default();
    let mut left = MOST;
    read.entries = lines(
        children.iter().map(|child| &**child),
        0,
        &mut left,
        &mut read.empty,
    );
    read
}

fn lines<'a>(
    children: impl Iterator<Item = &'a Variant<'a>>,
    depth: u32,
    left: &mut usize,
    empty: &mut Vec<i32>,
) -> Vec<ItemEntry> {
    let mut entries: Vec<ItemEntry> = Vec::new();
    for child in children {
        if *left == 0 {
            break;
        }
        let Some(entry) = line(child, depth, left, empty) else {
            continue;
        };
        *left = left.saturating_sub(1);
        // Hidden lines often leave two separators beside each other, or one at the beginning.
        if entry.separator && entries.last().is_none_or(|last| last.separator) {
            continue;
        }
        entries.push(entry);
    }
    if entries.last().is_some_and(|last| last.separator) {
        entries.pop();
    }
    entries
}

fn line(
    value: &Variant<'_>,
    depth: u32,
    left: &mut usize,
    empty: &mut Vec<i32>,
) -> Option<ItemEntry> {
    let Variant::Structure(line) = inner(value) else {
        return None;
    };
    let [
        Variant::I32(id),
        Variant::Dict(about),
        Variant::Array(children),
    ] = line.fields()
    else {
        return None;
    };
    let about: HashMap<&str, &Variant<'_>> = about
        .iter()
        .filter_map(|(key, value)| match key {
            Variant::Str(key) => Some((key.as_str(), inner(value))),
            _ => None,
        })
        .collect();
    let text = |key: &str| match about.get(key) {
        Some(Variant::Str(text)) => Some(text.as_str()),
        _ => None,
    };
    // Everything that isn't said is true.
    let yes = |key: &str| !matches!(about.get(key), Some(Variant::Bool(false)));
    if !yes("visible") {
        return None;
    }
    if text("type") == Some("separator") {
        return Some(ItemEntry {
            id: *id,
            separator: true,
            ..ItemEntry::default()
        });
    }
    let toggle = text("toggle-type").filter(|kind| !kind.is_empty());
    let on = matches!(about.get("toggle-state"), Some(Variant::I32(1)));
    let children = if depth < DEEPEST {
        lines(children.inner().iter(), depth + 1, left, empty)
    } else {
        Vec::new()
    };
    if children.is_empty() && text("children-display") == Some("submenu") {
        empty.push(*id);
    }
    Some(ItemEntry {
        id: *id,
        text: label(text("label").unwrap_or_default()),
        separator: false,
        enabled: yes("enabled"),
        checked: toggle.map(|_| on),
        radio: toggle == Some("radio"),
        children,
    })
}

/// What is in a variant, however many are around it.
fn inner<'a, 'v>(mut value: &'a Variant<'v>) -> &'a Variant<'v> {
    while let Variant::Variant(more) = value {
        value = more;
    }
    value
}

/// `_Quit` → `Quit`, with `__` for a real one.
fn label(text: &str) -> String {
    let mut out = String::new();
    let mut letters = text.chars().peekable();
    while let Some(c) = letters.next() {
        if c != '_' {
            out.push(c);
        } else if letters.next_if_eq(&'_').is_some() {
            out.push('_');
        }
    }
    plain(&out, 80)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Structure;

    type About<'a> = Vec<(&'a str, Variant<'a>)>;

    fn entry<'a>(id: i32, about: About<'a>, children: Vec<Variant<'a>>) -> Variant<'a> {
        let about: HashMap<&str, Variant<'_>> = about.into_iter().collect();
        Variant::new(Structure::from((id, about, children)))
    }

    fn layout(children: Vec<Variant<'_>>) -> Layout {
        let children = children
            .into_iter()
            .map(|child| child.try_into().unwrap())
            .collect();
        (0, HashMap::new(), children)
    }

    fn text(text: &str) -> (&str, Variant<'_>) {
        ("label", Variant::from(text))
    }

    fn separator<'a>() -> Variant<'a> {
        entry(9, vec![("type", Variant::from("separator"))], vec![])
    }

    #[test]
    fn reads_a_menu_with_everything_in_it() {
        let more = vec![entry(
            4,
            vec![
                text("Away"),
                ("toggle-type", Variant::from("radio")),
                ("toggle-state", Variant::from(1)),
            ],
            vec![],
        )];
        let read = read(&layout(vec![
            separator(),
            entry(1, vec![text("_Open snake__case")], vec![]),
            entry(
                2,
                vec![text("Hidden"), ("visible", Variant::from(false))],
                vec![],
            ),
            separator(),
            separator(),
            entry(
                3,
                vec![
                    text("Status"),
                    ("children-display", Variant::from("submenu")),
                ],
                more,
            ),
            entry(
                5,
                vec![
                    text("Accounts"),
                    ("children-display", Variant::from("submenu")),
                ],
                vec![],
            ),
            entry(
                6,
                vec![
                    text("Quit"),
                    ("enabled", Variant::from(false)),
                    ("toggle-type", Variant::from("checkmark")),
                    ("toggle-state", Variant::from(-1)),
                ],
                vec![],
            ),
            separator(),
        ]));
        let lines: Vec<_> = read
            .entries
            .iter()
            .map(|e| {
                (
                    e.id,
                    if e.separator { "-" } else { e.text.as_str() },
                    e.enabled,
                    e.checked,
                    e.children.len(),
                )
            })
            .collect();
        assert_eq!(
            lines,
            [
                (1, "Open snake_case", true, None, 0),
                (9, "-", false, None, 0),
                (3, "Status", true, None, 1),
                (5, "Accounts", true, None, 0),
                (6, "Quit", false, Some(false), 0),
            ]
        );
        assert_eq!(read.entries[2].children[0].checked, Some(true));
        assert!(read.entries[2].children[0].radio);
        assert_eq!(read.empty, [5]);
    }

    #[test]
    fn a_menu_without_end_is_cut_off() {
        let long = read(&layout(
            (0..5000)
                .map(|id| entry(id, vec![text("x")], vec![]))
                .collect(),
        ));
        assert_eq!(long.entries.len(), MOST);

        let mut deep = entry(0, vec![text("last")], vec![]);
        for id in 1..20 {
            deep = entry(id, vec![text("x")], vec![deep]);
        }
        let read = read(&layout(vec![deep]));
        let mut depth = 0;
        let mut at = &read.entries;
        while let Some(first) = at.first() {
            depth += 1;
            at = &first.children;
        }
        assert_eq!(depth, DEEPEST + 1);
    }

    #[test]
    fn what_is_not_a_line_is_left_out() {
        let read = read(&layout(vec![
            Variant::from("text"),
            Variant::new(Structure::from((1, 2, 3))),
            entry(1, vec![("label", Variant::from(7))], vec![Variant::from(3)]),
        ]));
        assert_eq!(read.entries.len(), 1);
        assert_eq!(read.entries[0].text, "");
    }
}
