//! Rows that are inside each other: a list whose rows can be opened.

use std::rc::Rc;

use super::items::Lead;
use crate::{
    control::{Control, Input, InputCx, Refusal, click},
    controls::signs,
    draw::DrawCx,
    event::What,
    geometry::{Point, Rect},
    look::{Look, Paint},
    style::{Align, Lay, Len},
    view::{View, row},
};

/// Which rows of a list are inside which others. For [`List::tree`](crate::List::tree). Cheap to clone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Branches {
    /// How deep each row is, and whether it is open, if it can be opened.
    rows: Rc<[(u16, Option<bool>)]>,
    /// For each row a bit for each depth: another row of that depth follows below, in the same row above.
    more: Rc<[u64]>,
}

/// Which bits of `more` each row has.
fn followed(rows: &[(u16, Option<bool>)]) -> Rc<[u64]> {
    let mut more = vec![0; rows.len()];
    let mut below = 0_u64;
    for (at, (depth, _)) in rows.iter().enumerate().rev() {
        let own = 1_u64.checked_shl(u32::from(*depth)).unwrap_or(0);
        // What is deeper belongs to another row.
        below &= (own << 1).wrapping_sub(1);
        more[at] = below;
        below |= own;
    }
    more.into()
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

    /// Whether the rows that are in no other have lines too. A single root needs none, because all others hang on it.
    fn has_roots(&self) -> bool {
        let roots = self.rows.iter().filter(|(depth, _)| *depth == 0);
        roots.take(2).count() > 1
            || self
                .rows
                .first()
                .is_some_and(|(_, open)| *open != Some(true))
    }

    /// The row with its dotted lines at the left, and the box with a plus or minus.
    pub(super) fn indent(&self, view: View, at: usize, list: &str, look: &Look) -> View {
        let open = self.is_open(at);
        let first = usize::from(!self.has_roots());
        let own = self.depth(at);
        let more = self.more.get(at).copied().unwrap_or(0);
        let follows = |depth: usize| more.checked_shr(depth as u32).unwrap_or(0) & 1 == 1;
        let trunk: Vec<bool> = (first..own).map(follows).collect();
        let mut whole = row([]).gap(0.0);
        if own >= first {
            let twig = Twig {
                list: list.to_string(),
                row: at,
                open,
                trunk,
                follows: follows(own),
                // Nothing is above the first of all.
                begins: at == 0,
            };
            let mut twig = View::of("", crate::Role::None, twig).align_self(Align::Stretch);
            if let Some(open) = open {
                twig.id = format!("{}.open", view.id);
                twig.role = accesskit::Role::DisclosureTriangle.into();
                twig.name = if open { "Close" } else { "Open" }.into();
                twig.expanded = Some(open);
            }
            twig.lay.width = Some(Len::Px((own + 1 - first) as f32 * look.size.list.twig));
            whole.children.push(twig);
        }
        let named = view.has_name();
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
        if named {
            inner.lay.min_width = Some(Len::Auto);
        }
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
///     |node| match *node { "apps" => Some(vec!["explorer", "settings"]), _ => None },
///     |node| *node == "apps",
/// );
/// assert_eq!(rows, ["apps", "explorer", "settings", "README"]);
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
    let more = followed(&branches);
    let rows_of = branches.into();
    (
        rows,
        Branches {
            rows: rows_of,
            more,
        },
    )
}

/// The lines that lead to a row, and the box that opens and closes it.
#[derive(Debug, Clone, PartialEq)]
struct Twig {
    list: String,
    row: usize,
    /// `None` if there is nothing to open.
    open: Option<bool>,
    /// For each step above the row: whether its line goes on.
    trunk: Vec<bool>,
    /// The line of the row itself goes on below it.
    follows: bool,
    begins: bool,
}

impl Twig {
    fn turn(&self, open: bool, cx: &mut InputCx) {
        let row = self.row;
        cx.tell_for(self.list.as_str(), What::Expand { row, open });
    }

    /// The last step, where the box is.
    fn last(&self, look: &Look) -> f32 {
        self.trunk.len() as f32 * look.size.list.twig
    }
}

impl Control for Twig {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let Some(open) = self.open else { return false };
        // Only the box opens the row. The keyboard is with the list: left and right.
        let from = cx.px(self.last(cx.look()));
        match input {
            Input::Key(_) => false,
            Input::Press { at, .. } if at.x < from => false,
            _ => click(input, cx, |cx| self.turn(!open, cx)),
        }
    }

    fn interactive(&self) -> bool {
        self.open.is_some()
    }

    fn actions(&self) -> &'static [&'static str] {
        if self.open.is_some() {
            &["expand", "collapse"]
        } else {
            &[]
        }
    }

    fn act(&self, action: &str, _: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        match action {
            "expand" if self.open.is_some() => self.turn(true, cx),
            "collapse" if self.open.is_some() => self.turn(false, cx),
            _ => return Err(Refusal::unsupported(action)),
        }
        Ok(())
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let step = cx.look.size.list.twig;
        let shadow = cx.look.color(Paint::Shadow);
        let (one, middle) = (cx.px(1.0), cx.px(9.0));
        for (at, _) in self.trunk.iter().enumerate().filter(|(_, goes)| **goes) {
            let x = rect.x + cx.px(at as f32 * step) + middle;
            cx.dotted(Rect::new(x, rect.y, one, rect.height), shadow);
        }
        let left = rect.x + cx.px(self.last(cx.look));
        // From the row above to this one, and to the next.
        let across = rect.y + cx.px(8.0);
        let from = if self.begins { across } else { rect.y };
        let to = if self.follows {
            rect.bottom()
        } else {
            across + one
        };
        cx.dotted(
            Rect::from_edges(left + middle, from, left + middle + one, to),
            shadow,
        );
        cx.dotted(
            Rect::from_edges(left + middle, across, left + cx.px(step), across + one),
            shadow,
        );
        if let Some(open) = self.open {
            let sign = if open { signs::MINUS } else { signs::PLUS };
            let at = Point::new(left + cx.px(5.0), rect.y + cx.px(4.0));
            cx.pixels(sign, at, shadow);
        }
    }
}

/// The box with a plus or minus of a tree, for a row of any other list that stands for several. A click tells the app
/// [`What::Activate`]. The keyboard needs another way, such as a menu.
///
/// ```
/// use doma_toolkit::{fold_box, row, text};
/// row([fold_box("events.fold.3", false), text("Connection refused")]).gap(5.0);
/// ```
#[track_caller]
pub fn fold_box(id: impl Into<String>, open: bool) -> View {
    View::of(id, accesskit::Role::DisclosureTriangle, FoldBox(open))
        .name(if open { "Close" } else { "Open" })
        .expanded(open)
}

#[derive(Debug, Clone, PartialEq)]
struct FoldBox(bool);

impl Control for FoldBox {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            width: Some(Len::Px(signs::PLUS.len() as f32)),
            height: Some(Len::Px(look.size.list.name)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Key(_) => false,
            _ => click(input, cx, |cx| cx.tell(What::Activate)),
        }
    }

    fn interactive(&self) -> bool {
        true
    }

    fn focusable(&self) -> bool {
        false
    }

    fn actions(&self) -> &'static [&'static str] {
        &["activate"]
    }

    fn act(&self, action: &str, _: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        match action {
            "activate" => cx.tell(What::Activate),
            _ => return Err(Refusal::unsupported(action)),
        }
        Ok(())
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (rect, shadow) = (cx.rect(), cx.look.color(Paint::Shadow));
        let sign = if self.0 { signs::MINUS } else { signs::PLUS };
        let above = (rect.height - cx.px(sign.len() as f32)) / 2;
        cx.pixels(sign, Point::new(rect.x, rect.y + above), shadow);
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
