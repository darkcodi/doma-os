//! The menu of a window: what is in it, where, and how it looks. It looks like the menus of the apps, but the compositor draws
//! it, so that it also works for an app that hangs.

use doma_look::{Paint, Part, State, Type};
use doma_screens::protocol::Node;
use doma_toolkit::{self as toolkit, Op, TextSpec, px, surface};

use super::{Dress, pen::Pen, style::Style};
use crate::wm::{Point, Rect, Size, WindowId};

/// What a line of the menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Restore,
    Move,
    Size,
    /// To the other display.
    Go,
    Minimize,
    Maximize,
    Pin(bool),
    /// The folder with its program.
    Explorer,
    /// What the app is and what it may do. Control Panel shows it.
    Properties,
    Close,
}

impl Choice {
    fn name(self) -> &'static str {
        match self {
            Choice::Restore => "Restore",
            Choice::Move => "Move",
            Choice::Size => "Size",
            Choice::Go => "Move to the other display",
            Choice::Minimize => "Minimize",
            Choice::Maximize => "Maximize",
            Choice::Pin(true) => "Pin to taskbar",
            Choice::Pin(false) => "Unpin from taskbar",
            Choice::Explorer => "Open in Explorer",
            Choice::Properties => "Properties",
            Choice::Close => "Close",
        }
    }

    /// For the tests and for agents.
    fn id(self) -> String {
        match self {
            Choice::Go => "other-display".into(),
            Choice::Explorer => "show".into(),
            Choice::Pin(true) => "pin".into(),
            Choice::Pin(false) => "unpin".into(),
            _ => self.name().to_lowercase(),
        }
    }

    /// The letter that chooses it while the menu is open.
    pub fn letter(self) -> char {
        match self {
            Choice::Restore => 'r',
            Choice::Move => 'm',
            Choice::Size => 's',
            Choice::Go => 'o',
            Choice::Minimize => 'n',
            Choice::Maximize => 'x',
            Choice::Pin(true) => 'p',
            Choice::Pin(false) => 'u',
            Choice::Explorer => 'e',
            Choice::Properties => 'i',
            Choice::Close => 'c',
        }
    }

    fn keys(self) -> &'static str {
        match self {
            Choice::Close => "Alt+F4",
            _ => "",
        }
    }

    fn style(self) -> Type {
        match self {
            // What a double-click on the icon does.
            Choice::Close => Type::ControlStrong,
            _ => Type::Control,
        }
    }
}

/// What is in the menu about the app, below what can be done with every window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Offers {
    /// Whether it is pinned, for a button in the taskbar.
    pub pinned: Option<bool>,
    pub explorer: bool,
    pub properties: bool,
}

/// One line, or the separator above the last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    /// `None` is the separator.
    pub choice: Option<Choice>,
    /// It isn't possible now.
    pub off: bool,
    /// Counted from the corner of the menu.
    area: Rect,
}

/// An open menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub window: WindowId,
    /// Its corner on the desktop.
    pub at: Point,
    pub size: Size,
    pub(super) lines: Vec<Line>,
    /// The chosen line, under the pointer or after an arrow key.
    pub hot: Option<usize>,
}

impl Menu {
    pub(super) fn new(
        dress: &Dress,
        minimized: bool,
        offers: Offers,
        style: &Style,
        pen: &mut Pen,
    ) -> Menu {
        let away = dress.maximized || minimized;
        let all = [
            (Choice::Restore, !(away || dress.half)),
            (Choice::Move, away),
            (Choice::Size, away || !dress.can_resize),
            (Choice::Go, minimized),
            (Choice::Minimize, minimized),
            (Choice::Maximize, dress.maximized || !dress.can_maximize),
        ];
        // A dialog has no more buttons in its title either.
        let some = all
            .into_iter()
            .filter(|(choice, _)| !dress.dialog || *choice == Choice::Move)
            .filter(|(choice, _)| dress.can_go || *choice != Choice::Go)
            .map(|(choice, off)| (Some(choice), off));
        // About the app, below a line of its own.
        let pin = offers.pinned.map(|was| Choice::Pin(!was));
        let more: Vec<Choice> = pin
            .into_iter()
            .chain(offers.explorer.then_some(Choice::Explorer))
            .chain(offers.properties.then_some(Choice::Properties))
            .collect();
        let line = (!more.is_empty()).then_some((None, true));
        let more = more.into_iter().map(|choice| (Some(choice), false));
        let choices = some
            .chain(line)
            .chain(more)
            .chain([(None, true), (Some(Choice::Close), false)]);

        let sizes = &style.look.size.menu;
        let whole = |size: f32| size.round() as i32;
        let (side, item, separator) = (
            whole(sizes.padding),
            whole(sizes.item),
            whole(sizes.separator),
        );
        let mut wide =
            |text: &str, how: Type| pen.text(&TextSpec::new(text, how), 1.0).size().width;
        let (mut words, mut keys) = (0, 0);
        let mut y = side;
        let mut lines = Vec::new();
        for (choice, off) in choices {
            if let Some(choice) = choice {
                words = words.max(wide(choice.name(), choice.style()));
                keys = keys.max(wide(choice.keys(), choice.style()));
            }
            let height = if choice.is_some() { item } else { separator };
            let area = Rect::new(side, y, 0, height);
            lines.push(Line { choice, off, area });
            y += height;
        }
        let around = sizes.mark + sizes.keys_gap + sizes.keys_right + sizes.arrow + sizes.right;
        let width = whole(around) + words + keys;
        for line in &mut lines {
            line.area.width = width;
        }
        Menu {
            window: dress.window,
            at: Point::default(),
            size: Size::new(width + 2 * side, y + side),
            lines,
            hot: None,
        }
    }

    /// Where it is on the desktop.
    pub fn area(&self) -> Rect {
        Rect::at(self.at, self.size)
    }

    /// Hangs it from this spot on a display: to the lower right, or where there is room.
    pub fn place(&mut self, at: Point, display: Rect) {
        let size = self.size;
        let below = at.y + size.height <= display.bottom();
        let y = if below { at.y } else { at.y - size.height };
        self.at = Point::new(
            at.x.min(display.right() - size.width).max(display.x),
            y.min(display.bottom() - size.height).max(display.y),
        );
    }

    /// The line at a spot on the desktop, if it can be chosen.
    pub fn line_at(&self, at: Point) -> Option<usize> {
        let at = at.minus(self.at);
        self.lines
            .iter()
            .position(|line| !line.off && line.area.contains(at))
    }

    /// The next line that can be chosen, or the one before.
    pub fn next(&self, back: bool) -> Option<usize> {
        let count = self.lines.len();
        let before = match self.hot {
            Some(hot) => hot,
            None if back => 0,
            None => count - 1,
        };
        (1..=count)
            .map(|by| (before + if back { count - by } else { by }) % count)
            .find(|at| !self.lines[*at].off)
    }

    /// The line that this letter chooses.
    pub fn line_of(&self, letter: char) -> Option<usize> {
        let ours = |line: &Line| line.choice.is_some_and(|choice| choice.letter() == letter);
        self.lines.iter().position(|line| !line.off && ours(line))
    }

    pub fn choice(&self, at: usize) -> Option<Choice> {
        self.lines.get(at)?.choice
    }

    pub(super) fn draw(
        &self,
        style: &Style,
        scale: f32,
        pen: &mut Pen,
    ) -> (toolkit::Size, Vec<Op>) {
        let edge = |logical: i32| (logical as f32 * scale).round() as i32;
        let look = &style.look;
        let sizes = &look.size.menu;
        let size = toolkit::Size::new(edge(self.size.width), edge(self.size.height));
        let mut ops = Vec::new();
        let whole = toolkit::Rect::from_size(size);
        surface(
            look.surface(Part::Menu, State::Rest),
            whole,
            scale,
            &mut ops,
        );
        for (at, line) in self.lines.iter().enumerate() {
            let area = toolkit::Rect::from_edges(
                edge(line.area.x),
                edge(line.area.y),
                edge(line.area.right()),
                edge(line.area.bottom()),
            );
            let Some(choice) = line.choice else {
                let side = px(sizes.separator_side, scale);
                let line = px(1.0, scale);
                let top = area.y + px(sizes.separator_line, scale);
                let across =
                    toolkit::Rect::new(area.x + side, top, area.width - 2 * side, 2 * line);
                let ground = look.surface(Part::Separator, State::Rest);
                surface(ground, across, scale, &mut ops);
                continue;
            };
            let state = match line.off {
                true => State::Disabled,
                false if self.hot == Some(at) => State::Selected,
                false => State::Rest,
            };
            let ground = look.surface(Part::MenuItem, state);
            surface(ground, area, scale, &mut ops);
            let mut write = |words: &str, from_right: bool| {
                let text = pen.text(&TextSpec::new(words, choice.style()), scale);
                let y = area.y + (area.height - text.size().height).div_euclid(2);
                let x = if from_right {
                    let after = sizes.keys_right + sizes.arrow + sizes.right;
                    area.right() - px(after, scale) - text.size().width
                } else {
                    area.x + px(sizes.mark, scale)
                };
                let one = px(1.0, scale);
                let below = line.off.then_some((one, look.color(Paint::Light)));
                for (by, ink) in below.into_iter().chain([(0, ground.ink)]) {
                    ops.push(Op::Text {
                        text: text.clone(),
                        at: toolkit::Point::new(x + by, y + by),
                        ink,
                        tones: Vec::new(),
                    });
                }
            };
            write(choice.name(), false);
            if !choice.keys().is_empty() {
                write(choice.keys(), true);
            }
        }
        (size, ops)
    }

    /// Its lines as controls of the window, counted from the corner of its content.
    pub fn controls(&self, app: &str, content: Point) -> Vec<Node> {
        let lines = self.lines.iter().enumerate();
        lines
            .filter_map(|(at, line)| {
                let choice = line.choice?;
                let name = choice.name();
                let area = line
                    .area
                    .moved(self.at)
                    .moved(Point::default().minus(content));
                Some(Node {
                    id: format!("window.{app}.menu.{}", choice.id()),
                    role: "menu-item".into(),
                    name: name.into(),
                    bounds: doma_screens::protocol::Rect {
                        x: f64::from(area.x),
                        y: f64::from(area.y),
                        width: f64::from(area.width),
                        height: f64::from(area.height),
                    },
                    selected: self.hot == Some(at),
                    disabled: line.off,
                    actions: match line.off {
                        true => Vec::new(),
                        false => vec!["click".to_owned()],
                    },
                    ..Node::default()
                })
            })
            .collect()
    }
}
