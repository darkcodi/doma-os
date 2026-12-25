//! Rows that are inside each other: a list whose rows can be opened.

use std::rc::Rc;

use super::items::Lead;
use crate::{
    control::{Control, Input, InputCx, Refusal, click},
    draw::DrawCx,
    event::What,
    look::{Look, Paint},
    style::{Align, Lay, Len},
    view::{View, row},
};

/// How far a row is to the right of the one it is in.
const INDENT: f32 = 16.0;

/// Which rows of a list are inside which others. For [`List::tree`](crate::List::tree). Cheap to clone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Branches {
    /// How deep each row is, and whether it is open, if it can be opened.
    rows: Rc<[(u16, Option<bool>)]>,
}

impl Branches {
    /// Whether this row is open. `None` if there is nothing to open.
    pub fn is_open(&self, row: usize) -> Option<bool> {
        self.rows.get(row)?.1
    }

    pub fn depth(&self, row: usize) -> usize {
        self.rows
            .get(row)
            .map_or(0, |(depth, _)| usize::from(*depth))
    }

    /// The row this one is in.
    pub fn parent(&self, row: usize) -> Option<usize> {
        let depth = self.rows.get(row)?.0;
        self.rows[..row]
            .iter()
            .rposition(|(other, _)| *other < depth)
    }

    pub(super) fn lead(&self, row: Option<usize>) -> Lead {
        let Some(row) = row else {
            return Lead::default();
        };
        Lead {
            open: self.is_open(row),
            parent: self.parent(row),
        }
    }

    /// The row with room at its left, and the triangle.
    pub(super) fn indent(&self, view: View, at: usize, list: &str, look: &Look) -> View {
        let open = self.is_open(at);
        let deep = self.depth(at) as f32 * INDENT + look.size.list.item_padding / 2.0;
        let mut whole = row([]).gap(0.0);
        whole.children.push(View::new().width(deep).rigid());
        whole.children.push(match open {
            Some(open) => {
                let triangle = Triangle {
                    list: list.to_string(),
                    row: at,
                    open,
                };
                View::of(
                    format!("{}.open", view.id),
                    accesskit::Role::DisclosureTriangle,
                    triangle,
                )
                .name(if open { "Close" } else { "Open" })
                .expanded(open)
                .align_self(Align::Stretch)
            }
            None => View::new().width(INDENT).rigid(),
        });
        let mut inner = view;
        // The row is what is found and selected. What the app made is only its content.
        for field in [&mut whole.id, &mut whole.name] {
            field.clear();
        }
        whole.id = std::mem::take(&mut inner.id);
        whole.name = std::mem::take(&mut inner.name);
        whole.role = std::mem::take(&mut inner.role);
        whole.value = inner.value.take();
        whole.surface = inner.surface.take();
        whole.tooltip = inner.tooltip.take();
        whole.selected = std::mem::take(&mut inner.selected);
        whole.has_menu = std::mem::take(&mut inner.has_menu);
        whole.disabled = inner.disabled;
        whole.busy = std::mem::take(&mut inner.busy);
        whole.drop_target = std::mem::take(&mut inner.drop_target);
        whole.lay.height = inner.lay.height.take();
        whole.expanded = open;
        whole.child(inner.grow())
    }
}

/// Lists the rows of a tree that show: every root, and what is in those that are open, however deep.
///
/// `inside` returns what is in a node, or `None` if it can't have anything in it. It is only asked about open nodes and
/// whether there is something to open, so keep what you know in your state and don't read the disk here.
///
/// ```
/// # use doma_toolkit::*;
/// let (rows, branches) = tree_rows(
///     ["apps", "README"],
///     |node| match *node { "apps" => Some(vec!["files", "settings"]), _ => None },
///     |node| *node == "apps",
/// );
/// assert_eq!(rows, ["apps", "files", "settings", "README"]);
/// assert_eq!(branches.parent(2), Some(0));
/// ```
pub fn tree_rows<K>(
    roots: impl IntoIterator<Item = K>,
    inside: impl Fn(&K) -> Option<Vec<K>>,
    is_open: impl Fn(&K) -> bool,
) -> (Vec<K>, Branches) {
    let mut rows = Vec::new();
    let mut branches = Vec::new();
    // What is still to come, the next one last.
    let mut waiting: Vec<(K, u16)> = roots.into_iter().map(|root| (root, 0)).collect();
    waiting.reverse();
    while let Some((node, depth)) = waiting.pop() {
        let within = inside(&node);
        let open = within.is_some().then(|| is_open(&node));
        if open == Some(true) {
            let deeper = depth.saturating_add(1);
            let within = within.into_iter().flatten().rev();
            waiting.extend(within.map(|node| (node, deeper)));
        }
        branches.push((depth, open));
        rows.push(node);
    }
    (
        rows,
        Branches {
            rows: branches.into(),
        },
    )
}

/// Opens and closes a row.
#[derive(Debug, Clone, PartialEq)]
struct Triangle {
    list: String,
    row: usize,
    open: bool,
}

impl Triangle {
    fn turn(&self, open: bool, cx: &mut InputCx) {
        let row = self.row;
        cx.tell_for(self.list.as_str(), What::Expand { row, open });
    }
}

impl Control for Triangle {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            width: Some(Len::Px(INDENT)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        // The keyboard is with the list: left and right.
        !matches!(input, Input::Key(_)) && click(input, cx, |cx| self.turn(!self.open, cx))
    }

    fn interactive(&self) -> bool {
        true
    }

    fn actions(&self) -> &'static [&'static str] {
        &["expand", "collapse"]
    }

    fn act(&self, action: &str, _: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        match action {
            "expand" => self.turn(true, cx),
            "collapse" => self.turn(false, cx),
            _ => return Err(Refusal::unsupported(action)),
        }
        Ok(())
    }

    fn draw(&self, cx: &mut DrawCx) {
        let color = if cx.mood().on_selection {
            cx.color(Paint::Ink)
        } else {
            cx.look.color(Paint::Arrow)
        };
        let name = if self.open { "down" } else { "right" };
        let place = cx.rect();
        cx.sign(name, color, place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branches(open: &[&str]) -> (Vec<&'static str>, Branches) {
        tree_rows(
            ["a", "b", "c"],
            |node| match *node {
                "a" => Some(vec!["a1", "a2"]),
                "a2" => Some(vec!["a21"]),
                "b" => Some(Vec::new()),
                _ => None,
            },
            |node| open.contains(node),
        )
    }

    #[test]
    fn only_what_is_open_shows() {
        assert_eq!(branches(&[]).0, ["a", "b", "c"]);
        assert_eq!(branches(&["a"]).0, ["a", "a1", "a2", "b", "c"]);
        // Open, but in something that is closed.
        assert_eq!(branches(&["a2"]).0, ["a", "b", "c"]);
        assert_eq!(
            branches(&["a", "a2", "b"]).0,
            ["a", "a1", "a2", "a21", "b", "c"]
        );
    }

    #[test]
    fn a_row_knows_what_it_is_in() {
        let (_, all) = branches(&["a", "a2"]);
        assert_eq!(all.parent(3), Some(2));
        assert_eq!(all.parent(2), Some(0));
        assert_eq!(all.parent(4), None);
        assert_eq!((all.depth(3), all.depth(4)), (2, 0));
        assert_eq!(all.is_open(0), Some(true));
        assert_eq!(all.is_open(1), None);
        assert_eq!(all.is_open(4), Some(false));
        assert_eq!(all.is_open(99), None);
    }
}
