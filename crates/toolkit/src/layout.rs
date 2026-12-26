//! Turns a view into boxes with places. Taffy does the arithmetic, in whole pixels of the picture.

use std::collections::HashMap;

use taffy::{
    AlignContent, AlignItems, AvailableSpace, Dimension, Display, FlexDirection, FlexWrap,
    LengthPercentage, LengthPercentageAuto, NodeId, Position, Style, TaffyTree,
    style_helpers::{auto, fr, length, line, minmax, percent},
};

use crate::{
    art::Art,
    control::{MeasureCx, Room, Space, middle_with, px},
    draw::key_of,
    geometry::{Point, Rect, Size},
    look::{Look, Part, State, Type},
    memory::{Keep, Memory},
    style::{Align, Flow, Justify, Lay, Len, Track},
    text::TextEngine,
    view::View,
};

/// How far a scroll view is scrolled, in logical pixels, so that it stays right when the scale changes.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ScrollPos {
    pub x: f64,
    pub y: f64,
}

impl Keep for ScrollPos {
    const NAME: &'static str = "scroll";
}

/// One control in its place.
#[derive(Debug)]
pub(crate) struct Element {
    /// Without its children: those are elements of their own.
    pub view: View,
    /// The same in every picture, as long as it is the same control.
    pub key: u64,
    pub parent: Option<usize>,
    /// The first element after everything inside this one.
    pub end: usize,
    pub lay: Lay,
    pub surface: Option<Part>,
    pub text_style: Type,
    /// It or something around it is disabled.
    pub disabled: bool,
    /// It or something around it is selected, in a box that shows it.
    pub on_selection: bool,
    /// Pixels of the window, after scrolling.
    pub rect: Rect,
    /// Without border and padding.
    pub inner: Rect,
    /// What shows of it at most.
    pub clip: Rect,
    /// For scroll views.
    pub scroll: Option<Scrolled>,
    /// There is a scroll bar below and at the right, as far as the last attempt to lay everything out knows.
    pub has_bar: [bool; 2],
}

/// Where a scroll view is and what it could show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scrolled {
    /// The part of the control that shows content, without what sticks to its top.
    pub port: Rect,
    /// The bar at the right, if it has one. Beside what sticks to the top there is none.
    pub bar: Option<Rect>,
    /// The bar below.
    pub across: Option<Rect>,
    /// The whole content.
    pub content: Size,
    pub at: Point,
}

impl Scrolled {
    /// How much of the content would show without bars.
    pub fn room(&self) -> Size {
        let (down, across) = (self.bar, self.across);
        Size::new(
            self.port.width + down.map_or(0, |bar| bar.width),
            self.port.height + across.map_or(0, |bar| bar.height),
        )
    }

    /// The bars it has, and whether each is the one that goes across.
    pub fn bars(&self) -> impl Iterator<Item = (bool, Rect)> {
        let down = self.bar.map(|bar| (false, bar));
        down.into_iter().chain(self.across.map(|bar| (true, bar)))
    }

    /// The furthest it can go.
    pub fn most(&self) -> Point {
        Point::new(
            (self.content.width - self.port.width).max(0),
            (self.content.height - self.port.height).max(0),
        )
    }
}

/// Where an item can be pointed at: all of it, or only its icon and its name. The rest of its row belongs to the list.
pub(crate) fn hit_of(elements: &[Element], at: usize) -> Rect {
    let own = &elements[at];
    if !own.view.by_name {
        return own.rect;
    }
    let names = elements[at..own.end].iter();
    let names = names.filter(|element| element.view.is_name());
    names
        .map(|element| element.rect.intersect(own.rect))
        .reduce(|all, name| all.union(name))
        .unwrap_or(own.rect)
}

/// Flattens a view: every control in the order it is drawn, parents first.
pub(crate) fn flatten(view: View, look: &Look) -> Vec<Element> {
    let mut elements = Vec::new();
    let mut seen = HashMap::new();
    let root = Inherited {
        text: Type::Body,
        disabled: false,
        on_selection: false,
    };
    add(view, None, 0, root, look, &mut elements, &mut seen);
    elements
}

#[derive(Clone, Copy)]
struct Inherited {
    text: Type,
    disabled: bool,
    on_selection: bool,
}

fn add(
    mut view: View,
    parent: Option<usize>,
    place: usize,
    mut inherited: Inherited,
    look: &Look,
    elements: &mut Vec<Element>,
    seen: &mut HashMap<String, usize>,
) {
    let key = if view.id.is_empty() {
        key_of((parent.map_or(0, |parent| elements[parent].key), place))
    } else {
        let times = seen.entry(view.id.clone()).or_insert(0);
        *times += 1;
        if *times == 2 {
            tracing::warn!(id = view.id, "two controls of a window have the same ID");
        }
        key_of(("id", view.id.as_str(), *times))
    };
    let children = std::mem::take(&mut view.children);
    let base = view
        .control
        .as_ref()
        .map_or_else(Lay::default, |control| control.lay(&view, look));
    let surface = view.surface.or_else(|| {
        view.control
            .as_ref()
            .and_then(|control| control.surface(&view))
    });
    inherited.disabled |= view.disabled;
    if let Some(part) = surface {
        let state = if inherited.disabled {
            State::Disabled
        } else if view.selected {
            State::Selected
        } else {
            State::Rest
        };
        let style = look.surface(part, state).text;
        // A box without words of its own to say about text has the plain style.
        if style != Type::Body {
            inherited.text = style;
        }
        let (rest, selected) = (
            look.surface(part, State::Rest),
            look.surface(part, State::Selected),
        );
        if view.selected && selected.ink != rest.ink {
            inherited.on_selection = true;
        } else if rest.fill != doma_look::Fill::None && rest.fill == selected.fill {
            // It has a ground of its own, whatever it stands on.
            inherited.on_selection = false;
        }
    }
    if let Some(style) = view.text {
        inherited.text = style;
    }
    let at = elements.len();
    elements.push(Element {
        lay: view.lay.over(base),
        view,
        key,
        parent,
        end: 0,
        surface,
        text_style: inherited.text,
        disabled: inherited.disabled,
        on_selection: inherited.on_selection,
        rect: Rect::EMPTY,
        inner: Rect::EMPTY,
        clip: Rect::EMPTY,
        scroll: None,
        has_bar: [false; 2],
    });
    for (place, child) in children.into_iter().enumerate() {
        add(child, Some(at), place, inherited, look, elements, seen);
    }
    elements[at].end = elements.len();
}

/// Everything needed besides the elements.
pub(crate) struct LayoutCx<'a> {
    pub look: &'a Look,
    pub texts: &'a mut TextEngine,
    pub art: &'a mut Art,
    pub memory: &'a mut Memory,
    pub scale: f32,
}

/// Puts every element in its place. `width` and `height` are the room there is; `None` takes what the content
/// needs. Returns the size of the whole.
pub(crate) fn lay_out(
    elements: &mut [Element],
    width: Option<i32>,
    height: Option<i32>,
    cx: &mut LayoutCx,
) -> Size {
    for element in elements.iter_mut() {
        let scroll = element.view.scroll;
        // The bar below is only there while something doesn't fit.
        element.has_bar = [
            false,
            scroll.is_some_and(|scroll| scroll.down && !scroll.when_needed),
        ];
    }
    let mut size = attempt(elements, width, height, cx);
    // Whether a bar is needed only shows once everything has its place. With it there is less room, and that may be
    // the reason for the other one.
    for _ in 0..2 {
        let mut again = false;
        for element in elements.iter_mut() {
            let (Some(scroll), Some(scrolled)) = (element.view.scroll, element.scroll) else {
                continue;
            };
            let most = scrolled.most();
            let needed = [
                element.has_bar[0] || scroll.across && most.x > 0,
                element.has_bar[1] || scroll.down && most.y > 0,
            ];
            again |= needed != element.has_bar;
            element.has_bar = needed;
        }
        if !again {
            break;
        }
        size = attempt(elements, width, height, cx);
    }
    size
}

fn attempt(
    elements: &mut [Element],
    width: Option<i32>,
    height: Option<i32>,
    cx: &mut LayoutCx,
) -> Size {
    if elements.is_empty() {
        return Size::ZERO;
    }
    let mut tree: TaffyTree<usize> = TaffyTree::with_capacity(elements.len());
    // `place` rounds, because half a pixel goes up here and not down.
    tree.disable_rounding();
    let mut nodes: Vec<Option<NodeId>> = vec![None; elements.len()];
    // From the back, so that children exist before their parents.
    for at in (0..elements.len()).rev() {
        let children: Vec<NodeId> = children(elements, at)
            .filter_map(|child| nodes[child])
            .collect();
        let mut style = style_of(elements, at, cx);
        if at == 0 {
            // The window decides. A window that fits its content asks here what the content wants.
            if let Some(width) = width {
                style.size.width = length(width as f32);
            }
            if let Some(height) = height {
                style.size.height = length(height as f32);
            }
        }
        let node = if children.is_empty() {
            tree.new_leaf_with_context(style, at)
        } else {
            tree.new_with_children(style, &children)
        };
        nodes[at] = node.ok();
    }
    let Some(root) = nodes[0] else {
        return Size::ZERO;
    };
    let room = |px: Option<i32>| {
        px.map_or(AvailableSpace::MaxContent, |px| {
            AvailableSpace::Definite(px as f32)
        })
    };
    let result = tree.compute_layout_with_measure(
        root,
        taffy::Size {
            width: room(width),
            height: room(height),
        },
        |inputs, _, context, style| {
            let element = context.map(|at| &elements[*at]);
            let mut baseline = None;
            let mut output = taffy::compute_leaf_layout(
                inputs,
                style,
                |_, _| 0.0,
                |known, available| {
                    let Some(element) = element else {
                        return taffy::Size::ZERO;
                    };
                    let Some(control) = &element.view.control else {
                        return taffy::Size::ZERO;
                    };
                    let mut measure = MeasureCx {
                        look: cx.look,
                        texts: cx.texts,
                        art: cx.art,
                        scale: cx.scale,
                        text_style: element.text_style,
                    };
                    let space = Space {
                        width: to_room(known.width, available.width),
                        height: to_room(known.height, available.height),
                    };
                    let size = control.measure(&element.view, space, &mut measure);
                    baseline = control.baseline(&element.view, &mut measure);
                    taffy::Size {
                        width: known.width.unwrap_or(size.width as f32),
                        height: known.height.unwrap_or(size.height as f32),
                    }
                },
            );
            if let Some(baseline) = baseline {
                output.baselines = taffy::Baselines::from_first(Some(baseline as f32));
            }
            output
        },
    );
    if let Err(error) = result {
        tracing::error!("a window can't be laid out: {error}");
        return Size::ZERO;
    }
    place(elements, &tree, &nodes, cx);
    elements[0].rect.size()
}

fn to_room(known: Option<f32>, available: AvailableSpace) -> Room {
    match (known, available) {
        // What is known is the size of the box with its padding, and what is available is without.
        (Some(_), AvailableSpace::Definite(px)) => Room::Exactly(px.round() as i32),
        (Some(px), _) => Room::Exactly(px.round() as i32),
        (None, AvailableSpace::Definite(px)) => Room::AtMost(px.floor() as i32),
        (None, AvailableSpace::MinContent) => Room::Least,
        (None, AvailableSpace::MaxContent) => Room::Any,
    }
}

/// The elements directly inside another one.
pub(crate) fn children(elements: &[Element], of: usize) -> impl Iterator<Item = usize> + '_ {
    let end = elements[of].end;
    let mut next = of + 1;
    std::iter::from_fn(move || {
        (next < end).then(|| {
            let child = next;
            next = elements[child].end;
            child
        })
    })
}

fn style_of(elements: &[Element], at: usize, cx: &LayoutCx) -> Style {
    let element = &elements[at];
    let lay = &element.lay;
    let scale = cx.scale;
    let dimension = |len: Option<Len>| -> Dimension {
        match len.unwrap_or_default() {
            Len::Auto => auto(),
            Len::Px(logical) => length(px(logical, scale) as f32),
            Len::Part(part) => percent(part),
        }
    };
    let side = |len: Option<Len>| -> LengthPercentageAuto {
        match len.unwrap_or_default() {
            Len::Auto => auto(),
            Len::Px(logical) => length(px(logical, scale) as f32),
            Len::Part(part) => percent(part),
        }
    };
    let fixed = |len: Option<Len>| -> LengthPercentage {
        match len.unwrap_or_default() {
            Len::Auto => length(0.0),
            Len::Px(logical) => length(px(logical, scale) as f32),
            Len::Part(part) => percent(part),
        }
    };
    let margin = |len: Option<Len>| -> LengthPercentageAuto {
        // A margin that isn't set is none, and one that is `Auto` takes the room that is left.
        len.map_or(length(0.0), |len| side(Some(len)))
    };
    // What is in a box begins after its lines. A padding that somebody sets is counted from the edge of the box, so it
    // says by itself how much of them it leaves free. Only what scrolls never covers them.
    let scrolls = element.view.scroll.is_some();
    let lines = element.surface.map_or([0.0; 4], |part| {
        let lines = cx.look.surface(part, State::Rest).lines();
        std::array::from_fn(|at| {
            if scrolls || lay.padding[at].is_none() {
                lines[at] * px(1.0, scale) as f32
            } else {
                0.0
            }
        })
    });
    let padding = |at: usize| match lay.padding[at] {
        Some(Len::Px(logical)) => length((px(logical, scale) as f32 - lines[at]).max(0.0)),
        other => fixed(other),
    };
    let flow = lay.flow.unwrap_or_default();
    let scroll = element.view.scroll;
    let mut style = Style {
        display: match flow {
            Flow::Grid | Flow::Stack => Display::Grid,
            Flow::Row | Flow::Column => Display::Flex,
        },
        flex_direction: match flow {
            Flow::Row => FlexDirection::Row,
            _ => FlexDirection::Column,
        },
        flex_wrap: if lay.wrap == Some(true) {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        },
        size: taffy::Size {
            width: dimension(lay.width),
            height: dimension(lay.height),
        },
        min_size: taffy::Size {
            width: side(lay.min_width),
            height: side(lay.min_height),
        },
        max_size: taffy::Size {
            width: side(lay.max_width),
            height: side(lay.max_height),
        },
        padding: taffy::Rect {
            top: padding(0),
            right: padding(1),
            bottom: padding(2),
            left: padding(3),
        },
        margin: taffy::Rect {
            top: margin(lay.margin[0]),
            right: margin(lay.margin[1]),
            bottom: margin(lay.margin[2]),
            left: margin(lay.margin[3]),
        },
        border: taffy::Rect {
            top: length(lines[0]),
            right: length(lines[1]),
            bottom: length(lines[2]),
            left: length(lines[3]),
        },
        flex_grow: lay.grow.unwrap_or(0.0),
        flex_shrink: lay.shrink.unwrap_or(1.0),
        // What is placed freely is placed in its own parent, not in the window.
        position: Position::Relative,
        ..Style::default()
    };
    let (gap, line_gap) = (fixed(lay.gap), fixed(lay.line_gap));
    style.gap = match flow {
        Flow::Column => taffy::Size {
            width: line_gap,
            height: gap,
        },
        _ => taffy::Size {
            width: gap,
            height: line_gap,
        },
    };
    if let Some(grow) = lay.grow
        && grow > 0.0
    {
        // Shares of the room that is left are of all of it, not of what content leaves over.
        style.flex_basis = if lay.width.is_none() && lay.height.is_none() {
            length(0.0)
        } else {
            auto()
        };
        if lay.min_width.is_none() {
            style.min_size.width = length(0.0);
        }
        if lay.min_height.is_none() {
            style.min_size.height = length(0.0);
        }
    }
    if let Some(align) = lay.align {
        style.align_items = to_align(align);
    }
    if let Some(align) = lay.align_self {
        style.align_self = Some(to_align(align));
    }
    if let Some(justify) = lay.justify {
        style.justify_content = match justify {
            Justify::Start => AlignContent::START,
            Justify::Center => AlignContent::CENTER,
            Justify::End => AlignContent::END,
            Justify::Between => AlignContent::SPACE_BETWEEN,
        };
    }
    match flow {
        Flow::Grid => {
            style.grid_template_columns = lay
                .columns
                .iter()
                .map(|track| match *track {
                    Track::Is(Len::Px(logical)) => length(px(logical, scale) as f32),
                    Track::Is(Len::Part(part)) => percent(part),
                    Track::Is(Len::Auto) | Track::Fit => auto(),
                    Track::Share(share, least) => taffy::GridTemplateComponent::Single(minmax(
                        match least {
                            Len::Px(logical) => length(px(logical, scale) as f32),
                            Len::Part(part) => percent(part),
                            Len::Auto => length(0.0),
                        },
                        fr(share),
                    )),
                })
                .collect();
        }
        Flow::Stack => {
            style.grid_template_columns = vec![taffy::GridTemplateComponent::Single(minmax(
                length(0.0),
                fr(1.0),
            ))];
            style.grid_template_rows = style.grid_template_columns.clone();
        }
        _ => {}
    }
    if scroll.is_some() {
        // A bar takes room, which is what this says.
        let [x, y] = elements[at].has_bar.map(|has_bar| match has_bar {
            true => taffy::Overflow::Scroll,
            false => taffy::Overflow::Hidden,
        });
        style.overflow = taffy::Point { x, y };
        style.scrollbar_width = px(cx.look.size.scroll.width, scale) as f32;
    } else if lay.clip {
        style.overflow = taffy::Point {
            x: taffy::Overflow::Hidden,
            y: taffy::Overflow::Hidden,
        };
    }
    if let Some([left, top, right, bottom]) = lay.place {
        style.position = Position::Absolute;
        style.inset = taffy::Rect {
            left: side(Some(left)),
            top: side(Some(top)),
            right: side(Some(right)),
            bottom: side(Some(bottom)),
        };
    }
    if let Some(parent) = element.parent.map(|parent| &elements[parent]) {
        if parent.lay.flow == Some(Flow::Stack) {
            style.grid_row = line(1);
            style.grid_column = line(1);
        }
        // What scrolls keeps its size instead of being squeezed into the window, also a paragraph, which gives way elsewhere.
        let below = parent.lay.flow.unwrap_or_default() == Flow::Column;
        let shrinks = if below {
            element.view.lay.shrink
        } else {
            lay.shrink
        };
        if parent.view.scroll.is_some() && shrinks.is_none() {
            style.flex_shrink = 0.0;
        }
    }
    style
}

fn to_align(align: Align) -> AlignItems {
    match align {
        Align::Start => AlignItems::START,
        Align::Center => AlignItems::CENTER,
        Align::End => AlignItems::END,
        Align::Stretch => AlignItems::STRETCH,
        Align::Baseline => AlignItems::BASELINE,
    }
}

/// How much wider something is because it reaches over a scroll bar: the names of columns, and in them the last cell if it
/// takes what is left.
fn above_bar(elements: &[Element], at: usize, thick: i32) -> i32 {
    let own = &elements[at];
    let sticks = |at: usize| {
        let parent = elements[at].parent.map(|parent| &elements[parent]);
        elements[at].view.sticky && parent.is_some_and(|parent| parent.has_bar[1])
    };
    let is_last = |parent: usize| elements[parent].end == own.end && own.lay.grow.is_some();
    let reaches = sticks(at)
        || own
            .parent
            .is_some_and(|parent| sticks(parent) && is_last(parent));
    if reaches { thick } else { 0 }
}

/// Something in the middle of its row: how far it is from the top of its parent, and whether half a logical pixel was left over.
/// See [`middle`](crate::middle). Taffy knows nothing of the scale, and only at 100% are its numbers right as they are.
fn in_its_row(
    elements: &[Element],
    tree: &TaffyTree<usize>,
    nodes: &[Option<NodeId>],
    at: usize,
    scale: f32,
    half: bool,
) -> Option<(f32, bool)> {
    let parent = elements[at].parent?;
    let (own, above) = (&elements[at].lay, &elements[parent].lay);
    let is_middle = own.align_self.or(above.align) == Some(Align::Center);
    if scale == 1.0 || !is_middle || own.place.is_some() {
        return None;
    }
    let layout = |at: usize| tree.layout(nodes[at]?).ok();
    let (own, around) = (layout(at)?, layout(parent)?);
    let edges = |rect: &taffy::Rect<f32>| rect.top - rect.bottom;
    // As high as somebody has said, or at least as high and not higher.
    let has_own_height = match (above.height, above.min_height) {
        (Some(Len::Px(_)), _) => true,
        (_, Some(Len::Px(least))) => (around.size.height - px(least, scale) as f32).abs() < 0.1,
        _ => false,
    };
    let is_even = (edges(&around.border) + edges(&around.padding)).abs() < 0.1;
    let (top, room) = if above.flow? == Flow::Row && is_even && has_own_height {
        (0.0, around.size.height)
    } else if matches!(above.flow?, Flow::Row | Flow::Grid) {
        // Its row is as high as the highest thing in it. If there is more room than that, all of it was rounded.
        let middle = |top: f32, height: f32| top + height / 2.0;
        let own = middle(own.location.y, own.size.height);
        children(elements, parent)
            .filter_map(layout)
            .map(|other| (other.location.y, other.size.height))
            .filter(|(top, height)| (middle(*top, *height) - own).abs() < 1.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))?
    } else {
        return None;
    };
    let height = own.size.height;
    // Something else, such as a margin, may have moved it.
    if (own.location.y - top - (room - height) / 2.0).abs() > 0.1 {
        return None;
    }
    let (above, half) = middle_with(room.round() as i32, height.round() as i32, scale, half);
    Some((top + above as f32, half))
}

/// How long the content of a scroll view is. Each row in it is a whole number of pixels, and so is the room for all of them. At
/// 125%, ten rows can be a few pixels longer than a room that was made for ten rows. That is no reason for a scroll bar.
fn fitting(content: i32, room: i32, scale: f32) -> i32 {
    let rounded = if scale == 1.0 { 0 } else { px(2.0, scale) };
    if (room..=room + rounded).contains(&content) {
        room
    } else {
        content
    }
}

/// Adds up the places, and moves what is scrolled.
fn place(
    elements: &mut [Element],
    tree: &TaffyTree<usize>,
    nodes: &[Option<NodeId>],
    cx: &mut LayoutCx,
) {
    // Where each one is from the corner of the window, before rounding.
    let mut exact = vec![(0.0, 0.0); elements.len()];
    // Which ones are half a logical pixel lower than that.
    let mut halves = vec![false; elements.len()];
    for at in 0..elements.len() {
        let Some(layout) = nodes[at].and_then(|node| tree.layout(node).ok()) else {
            continue;
        };
        // Something in the middle of an odd number of pixels is further up and left, as in the design.
        let whole = |px: f32| (px - 0.01).round() as i32;
        let (from_x, from_y) = elements[at]
            .parent
            .map_or((0.0, 0.0), |parent| exact[parent]);
        let left = elements[at].parent.is_some_and(|parent| halves[parent]);
        let (down, half) = in_its_row(elements, tree, nodes, at, cx.scale, left)
            .unwrap_or((layout.location.y, left));
        halves[at] = half;
        let (x, y) = (from_x + layout.location.x, from_y + down);
        exact[at] = (x, y);
        let (origin, clip) = match elements[at].parent {
            None => (
                Point::default(),
                Rect::new(0, 0, whole(layout.size.width), whole(layout.size.height)),
            ),
            Some(parent) => {
                let parent = &elements[parent];
                let mut origin = parent.rect.origin();
                let mut clip = parent.clip;
                if let Some(scrolled) = &parent.scroll {
                    if elements[at].view.sticky {
                        // It goes on above the bar.
                        let right = scrolled
                            .bar
                            .map_or(scrolled.port.right(), |bar| bar.right());
                        let port = scrolled.port;
                        let place = Rect::from_edges(port.x, parent.rect.y, right, port.y);
                        clip = clip.intersect(place);
                        origin = origin.offset(-scrolled.at.x, 0);
                    } else {
                        clip = clip.intersect(scrolled.port);
                        origin = origin.offset(-scrolled.at.x, -scrolled.at.y);
                        origin.y += parent
                            .view
                            .scroll
                            .and_then(|scroll| scroll.part)
                            .map_or(0, |part| part.start);
                    }
                } else if parent.lay.clip {
                    clip = clip.intersect(parent.rect);
                }
                (origin, clip)
            }
        };
        let mut rect = Rect::new(
            origin.x + whole(x) - whole(from_x),
            origin.y + whole(y) - whole(from_y),
            whole(x + layout.size.width) - whole(x),
            whole(y + layout.size.height) - whole(y),
        );
        let more = above_bar(elements, at, px(cx.look.size.scroll.width, cx.scale));
        rect.width += more;
        let inside = rect.inset_by(
            whole(layout.border.left),
            whole(layout.border.top),
            whole(layout.border.right),
            whole(layout.border.bottom),
        );
        let scroll = elements[at].view.scroll.map(|scroll| {
            let thick = px(cx.look.size.scroll.width, cx.scale);
            let [across, down] = elements[at].has_bar;
            let taken = |has_bar: bool, room: i32| if has_bar { thick.min(room) } else { 0 };
            let mut port = Rect::from_edges(
                inside.x,
                inside.y,
                inside.right() - taken(down, inside.width),
                inside.bottom() - taken(across, inside.height),
            );
            // What sticks to the top isn't part of what scrolls.
            let stuck: i32 = children(elements, at)
                .filter(|child| elements[*child].view.sticky)
                .filter_map(|child| tree.layout(nodes[child]?).ok())
                .map(|layout| whole(layout.size.height))
                .sum();
            port.y += stuck.min(port.height);
            port.height -= stuck.min(port.height);
            let bar =
                down.then(|| Rect::from_edges(port.right(), port.y, inside.right(), port.bottom()));
            let across = across
                .then(|| Rect::from_edges(port.x, port.bottom(), port.right(), inside.bottom()));
            let content = Size::new(
                fitting(
                    whole(layout.scroll_width()) + port.width,
                    port.width,
                    cx.scale,
                ),
                match scroll.part {
                    Some(part) => part.total + whole(layout.padding.top + layout.padding.bottom),
                    None => whole(layout.scroll_height()) + port.height,
                },
            );
            let content = Size::new(
                content.width,
                fitting(content.height, port.height, cx.scale),
            );
            let mut scrolled = Scrolled {
                port,
                bar,
                across,
                content,
                at: Point::default(),
            };
            let (key, id) = (elements[at].key, elements[at].view.id.clone());
            let kept = cx
                .memory
                .peek_kept::<ScrollPos>(key, &id)
                .unwrap_or_default();
            let scale = f64::from(cx.scale);
            let most = scrolled.most();
            scrolled.at = Point::new(
                ((kept.x * scale).round() as i32).clamp(0, most.x),
                ((kept.y * scale).round() as i32).clamp(0, most.y),
            );
            scrolled
        });
        let element = &mut elements[at];
        element.rect = rect;
        element.inner = inside.inset_by(
            whole(layout.padding.left),
            whole(layout.padding.top),
            whole(layout.padding.right) + if element.view.sticky { more } else { 0 },
            whole(layout.padding.bottom),
        );
        element.clip = clip;
        element.scroll = scroll;
    }
}
