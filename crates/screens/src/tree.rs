//! The tree of controls: walking it, pointing at one of them, and telling two trees apart.

use crate::protocol::{Node, Rect};
use std::collections::BTreeMap;

/// Where a control is: the index at each level below the root. Empty for the root itself.
pub type Path = Vec<usize>;

impl Rect {
    /// Whether it has no area.
    pub fn is_empty(&self) -> bool {
        // Written this way so that a size that isn't a number is empty too.
        !(self.width > 0.0 && self.height > 0.0)
    }

    /// Whether a point is inside. The right and lower edge belong to the neighbors.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    /// The part that both have.
    pub fn intersection(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Rect {
            x,
            y,
            width: ((self.x + self.width).min(other.x + other.width) - x).max(0.0),
            height: ((self.y + self.height).min(other.y + other.height) - y).max(0.0),
        }
    }

    /// The smallest rectangle around both. An empty one doesn't count.
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }

    /// The same size in another place.
    pub fn moved(&self, dx: f64, dy: f64) -> Rect {
        Rect {
            x: self.x + dx,
            y: self.y + dy,
            ..*self
        }
    }

    /// Larger by this much on every side.
    pub fn grown(&self, by: f64) -> Rect {
        Rect {
            x: self.x - by,
            y: self.y - by,
            width: self.width + 2.0 * by,
            height: self.height + 2.0 * by,
        }
    }

    /// The point in the middle.
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

impl Node {
    /// This control without the ones inside it.
    pub fn alone(&self) -> Node {
        Node {
            children: Vec::new(),
            // Everything else is copied field by field, so that no tree is cloned only to be thrown away.
            id: self.id.clone(),
            role: self.role.clone(),
            name: self.name.clone(),
            value: self.value.clone(),
            bounds: self.bounds,
            focused: self.focused,
            disabled: self.disabled,
            selected: self.selected,
            checked: self.checked,
            expanded: self.expanded,
            actions: self.actions.clone(),
            source: self.source.clone(),
            key: self.key.clone(),
        }
    }

    /// `folder "Sample"`, `button "Install" (software.install)`. For messages.
    pub fn title(&self) -> String {
        let role = if self.role.is_empty() {
            "control"
        } else {
            &self.role
        };
        match (self.name.is_empty(), self.id.is_empty()) {
            (false, true) => format!("{role} \"{}\"", self.name),
            (false, false) => format!("{role} \"{}\" ({})", self.name, self.id),
            (true, false) => format!("{role} {}", self.id),
            (true, true) => role.to_owned(),
        }
    }

    /// The control at this place below here.
    pub fn at(&self, path: &[usize]) -> Option<&Node> {
        path.iter()
            .try_fold(self, |node, index| node.children.get(*index))
    }

    /// Calls `visit` for this control and everything in it, in drawing order.
    pub fn walk<'a>(&'a self, visit: &mut impl FnMut(&[usize], &'a Node)) {
        // Trees come from apps. Depth is limited by the JSON parser, and a loop needs no stack at all.
        let mut path = Vec::new();
        let mut open = vec![(self, 0)];
        visit(&path, self);
        while let Some((node, next)) = open.last_mut() {
            let Some(child) = node.children.get(*next) else {
                open.pop();
                path.pop();
                continue;
            };
            path.push(*next);
            *next += 1;
            visit(&path, child);
            open.push((child, 0));
        }
    }

    /// How many controls there are, this one included.
    pub fn count(&self) -> usize {
        let mut count = 0;
        self.walk(&mut |_, _| count += 1);
        count
    }

    /// The first control with this ID.
    pub fn by_id(&self, id: &str) -> Option<&Node> {
        let mut found = None;
        self.walk(&mut |_, node| {
            if found.is_none() && node.id == id {
                found = Some(node);
            }
        });
        found
    }
}

/// Names every control so that it can be found again in a later tree of the same window: by its ID, or by its role,
/// name and place among its like.
pub(crate) fn keyed(root: &Node) -> BTreeMap<String, &Node> {
    let mut keys = BTreeMap::new();
    let mut open = vec![(root, key_of(root, "", 0))];
    while let Some((node, key)) = open.pop() {
        let mut alike: BTreeMap<(&str, &str, &str), usize> = BTreeMap::new();
        for child in &node.children {
            let nth = alike
                .entry((&child.id, &child.role, &child.name))
                .and_modify(|n| *n += 1)
                .or_insert(0);
            open.push((child, key_of(child, &key, *nth)));
        }
        keys.entry(key).or_insert(node);
    }
    keys
}

fn key_of(node: &Node, parent: &str, nth: usize) -> String {
    // An ID is unique in its window, so the control is the same one even in another place.
    let own = if node.id.is_empty() {
        format!("{parent}/{}:{}", node.role, node.name)
    } else {
        format!("#{}", node.id)
    };
    if nth == 0 {
        own
    } else {
        format!("{own}[{nth}]")
    }
}

/// Controls in `after` that are new or different, without the ones inside them.
pub fn changed_controls(before: &Node, after: &Node) -> Vec<Node> {
    let old = keyed(before);
    let new = keyed(after);
    new.iter()
        .filter(|(key, node)| !old.get(*key).is_some_and(|o| same_alone(o, node)))
        .map(|(_, node)| node.alone())
        .collect()
}

/// Equal, apart from what is inside.
pub(crate) fn same_alone(a: &Node, b: &Node) -> bool {
    a.id == b.id
        && a.role == b.role
        && a.name == b.name
        && a.value == b.value
        && a.bounds == b.bounds
        && a.focused == b.focused
        && a.disabled == b.disabled
        && a.selected == b.selected
        && a.checked == b.checked
        && a.expanded == b.expanded
        && a.actions == b.actions
        && a.source == b.source
        && a.key == b.key
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, role: &str, name: &str, children: Vec<Node>) -> Node {
        Node {
            id: id.into(),
            role: role.into(),
            name: name.into(),
            children,
            ..Node::default()
        }
    }

    #[test]
    fn walking_visits_everything_once_in_order() {
        let tree = node(
            "a",
            "",
            "",
            vec![
                node("b", "", "", vec![node("c", "", "", vec![])]),
                node("d", "", "", vec![]),
            ],
        );
        let mut seen = Vec::new();
        tree.walk(&mut |path, node| seen.push((path.to_vec(), node.id.clone())));
        assert_eq!(
            seen,
            [
                (vec![], "a".to_owned()),
                (vec![0], "b".into()),
                (vec![0, 0], "c".into()),
                (vec![1], "d".into())
            ]
        );
        assert_eq!(tree.at(&[0, 0]).unwrap().id, "c");
        assert_eq!(tree.at(&[0, 1]), None);
        assert_eq!(tree.count(), 4);
        assert_eq!(tree.by_id("d").unwrap().id, "d");
    }

    #[test]
    fn a_change_names_only_the_control_itself() {
        let before = node(
            "w",
            "window",
            "Home",
            vec![
                node("", "folder", "Sample", vec![]),
                node("explorer.persistence", "status", "", vec![]),
            ],
        );
        let mut after = before.clone();
        after.children[1].value = Some("persistent".into());
        let changed = changed_controls(&before, &after);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].id, "explorer.persistence");
        assert_eq!(changed_controls(&before, &before), []);
    }

    #[test]
    fn a_control_that_moves_in_the_tree_is_still_the_same() {
        let a = node("explorer.list", "list", "", vec![]);
        let before = node("w", "window", "", vec![a.clone()]);
        let after = node("w", "window", "", vec![node("", "menu", "", vec![]), a]);
        let changed = changed_controls(&before, &after);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].role, "menu");
    }

    #[test]
    fn twins_are_told_apart_by_their_order() {
        let twin = node("", "folder", "Projects", vec![]);
        let before = node("w", "window", "", vec![twin.clone(), twin.clone()]);
        let mut after = before.clone();
        after.children[1].selected = true;
        let changed = changed_controls(&before, &after);
        assert_eq!(changed.len(), 1);
        assert!(changed[0].selected);
    }

    #[test]
    fn rectangles() {
        let r = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            r(0.0, 0.0, 10.0, 10.0).intersection(&r(5.0, 5.0, 10.0, 10.0)),
            r(5.0, 5.0, 5.0, 5.0)
        );
        assert!(
            r(0.0, 0.0, 1.0, 1.0)
                .intersection(&r(5.0, 5.0, 1.0, 1.0))
                .is_empty()
        );
        assert!(r(0.0, 0.0, f64::NAN, 1.0).is_empty());
        assert!(r(0.0, 0.0, 10.0, 10.0).contains(0.0, 9.9));
        assert!(!r(0.0, 0.0, 10.0, 10.0).contains(10.0, 0.0));
        assert_eq!(
            r(0.0, 0.0, 1.0, 1.0).union(&r(4.0, 4.0, 1.0, 1.0)),
            r(0.0, 0.0, 5.0, 5.0)
        );
    }

    #[test]
    fn a_very_deep_tree_is_walked_without_a_deep_stack() {
        let mut tree = node("leaf", "", "", vec![]);
        for _ in 0..50_000 {
            tree = node("", "group", "", vec![tree]);
        }
        assert_eq!(tree.count(), 50_001);
        assert!(tree.by_id("leaf").is_some());
        // Dropping it recurses inside the standard library, so take it apart here.
        while let Some(child) = tree.children.pop() {
            tree = child;
        }
    }
}
