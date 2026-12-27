//! What the window shows.

use crate::app::CalculatorApp;
use crate::model::{Button, Operation};
use doma_toolkit::*;

/// The window.
pub const MAIN: &str = "calculator";
pub const DISPLAY: &str = "calculator.display";
pub const COPY: &str = "calculator.copy";
pub const PASTE: &str = "calculator.paste";
pub const GROUPING: &str = "calculator.digit-grouping";
pub const ABOUT: &str = "calculator.about";

/// A key of the calculator.
struct Face {
    button: Button,
    id: &'static str,
    /// What is on it.
    text: &'static str,
    /// What it is called, for those who don't see it.
    name: &'static str,
    /// The key of the keyboard, where `text` doesn't say it.
    key: &'static str,
}

const fn face(
    button: Button,
    id: &'static str,
    text: &'static str,
    name: &'static str,
    key: &'static str,
) -> Face {
    Face {
        button,
        id,
        text,
        name,
        key,
    }
}

const fn digit(digit: u8, id: &'static str, text: &'static str) -> Face {
    face(Button::Digit(digit), id, text, text, "")
}

/// Above the others, and wider.
#[rustfmt::skip]
const CLEARING: [Face; 3] = [
    face(Button::Backspace, "calculator.backspace", "Backspace", "Backspace", ""),
    face(Button::ClearEntry, "calculator.clear-entry", "CE", "Clear this number", "Delete"),
    face(Button::Clear, "calculator.clear", "C", "Clear", "Esc"),
];

#[rustfmt::skip]
const MEMORY: [Face; 4] = [
    face(Button::MemoryClear, "calculator.memory-clear", "MC", "Clear the memory", "Ctrl+L"),
    face(Button::MemoryRecall, "calculator.memory-recall", "MR", "Recall from the memory", "Ctrl+R"),
    face(Button::MemoryStore, "calculator.memory-store", "MS", "Store in the memory", "Ctrl+M"),
    face(Button::MemoryAdd, "calculator.memory-add", "M+", "Add to the memory", "Ctrl+P"),
];

#[rustfmt::skip]
const KEYS: [[Face; 5]; 4] = [
    [
        digit(7, "calculator.7", "7"),
        digit(8, "calculator.8", "8"),
        digit(9, "calculator.9", "9"),
        face(Button::Do(Operation::Divide), "calculator.divide", "/", "Divide", ""),
        face(Button::Root, "calculator.root", "sqrt", "Square root", "@"),
    ],
    [
        digit(4, "calculator.4", "4"),
        digit(5, "calculator.5", "5"),
        digit(6, "calculator.6", "6"),
        face(Button::Do(Operation::Multiply), "calculator.multiply", "*", "Multiply", ""),
        face(Button::Percent, "calculator.percent", "%", "Percent of the first number", ""),
    ],
    [
        digit(1, "calculator.1", "1"),
        digit(2, "calculator.2", "2"),
        digit(3, "calculator.3", "3"),
        face(Button::Do(Operation::Subtract), "calculator.subtract", "-", "Subtract", ""),
        face(Button::Reciprocal, "calculator.reciprocal", "1/x", "One divided by this number", "R"),
    ],
    [
        digit(0, "calculator.0", "0"),
        face(Button::Sign, "calculator.sign", "+/-", "Change the sign", "F9"),
        face(Button::Point, "calculator.point", ".", "Decimal sign", ""),
        face(Button::Do(Operation::Add), "calculator.add", "+", "Add", ""),
        face(Button::Equals, "calculator.equals", "=", "Equals", "Enter"),
    ],
];

fn faces() -> impl Iterator<Item = &'static Face> {
    CLEARING.iter().chain(&MEMORY).chain(KEYS.as_flattened())
}

pub fn button_of(id: &str) -> Option<Button> {
    Some(faces().find(|face| face.id == id)?.button)
}

/// The ID of the control for a button.
pub fn id_of(button: Button) -> &'static str {
    let face = faces().find(|face| face.button == button);
    face.map_or("", |face| face.id)
}

fn key(face: &Face, app: &CalculatorApp) -> View {
    let is_number = matches!(
        face.button,
        Button::Digit(_)
            | Button::Point
            | Button::Sign
            | Button::Root
            | Button::Percent
            | Button::Reciprocal
    );
    let control = KeyFace {
        text: match face.button {
            Button::Point => app.notation.mark().to_string(),
            _ => face.text.to_owned(),
        },
        part: if is_number {
            Part::KeyNumber
        } else {
            Part::KeyOperation
        },
        down: app.is_down(face.button),
    };
    let view = View::of(face.id, Kit::Button, control)
        .name(face.name)
        .text(Type::Control)
        // While it is down, its words are lower than those of the others.
        .when(app.is_down(face.button), |key| {
            key.on_purpose(Flaw::Crooked)
        });
    // Only for the short signs, which don't explain themselves.
    if face.key.is_empty() {
        view
    } else {
        view.tooltip(format!("{} ({})", face.name, face.key))
    }
}

pub fn edit_menu(app: &CalculatorApp) -> Vec<MenuItem> {
    vec![
        MenuItem::new(COPY, "Copy")
            .keys("Ctrl+C")
            .enabled(app.model.copy().is_some()),
        MenuItem::new(PASTE, "Paste").keys("Ctrl+V"),
    ]
}

pub fn main_view(app: &CalculatorApp, cx: &ViewCx) -> View {
    let size = &cx.look().size.calculator;
    let [wide, high] = size.key;
    let menus = menu_bar([
        Menu::new("calculator.menu.edit", "Edit", edit_menu(app)),
        Menu::new(
            "calculator.menu.view",
            "View",
            [MenuItem::new(GROUPING, "Digit grouping").checked(app.grouping)],
        ),
        Menu::help("calculator"),
    ]);

    let text = app.model.display(app.grouping);
    let display = View::of(DISPLAY, Kit::Status, Words::right(&text))
        .name("Result")
        .value(text)
        .surface(Part::Field)
        .text(Type::Clock)
        .paddings(
            0.0,
            cx.look().size.field.padding,
            0.0,
            cx.look().size.field.padding,
        )
        .height(size.display)
        .with_menu();

    let memory = app.model.memory();
    let sign = if memory.is_some() { "M" } else { "" };
    let sign = View::of("calculator.memory", Kit::Status, Words::middle(sign))
        .name("Memory")
        .value(memory.unwrap_or_default())
        .surface(Part::Panel)
        .text(Type::Control)
        .size(size.sign, size.sign);

    let one = |face: &Face| key(face, app).size(wide, high).rigid();
    let left = [row([sign]).justify(Justify::Center).size(wide, high)]
        .into_iter()
        .chain(MEMORY.iter().map(one));
    let top = row(CLEARING
        .iter()
        .map(|face| key(face, app).height(high).grow()))
    .gap(size.gap);
    let right = [top].into_iter().chain(
        KEYS.iter()
            .map(|keys| row(keys.iter().map(one)).gap(size.gap)),
    );
    let keys =
        row([column(left).gap(size.gap), column(right).gap(size.gap)]).gap(size.beside_memory);

    column([
        menus,
        column([display, keys])
            .gap(size.above)
            .padding(size.padding),
    ])
}

/// A key. It works as every button does, but a click doesn't give it the keyboard, and `Return` doesn't use it: that one is
/// always for `=`.
#[derive(Debug, Clone, PartialEq)]
struct KeyFace {
    text: String,
    part: Part,
    /// Its key on the keyboard was pressed just now.
    down: bool,
}

impl Control for KeyFace {
    fn draw(&self, cx: &mut DrawCx) {
        let mood = cx.mood();
        let state = if self.down {
            State::Pressed
        } else {
            mood.state()
        };
        let mut place = cx.rect();
        cx.surface_as(self.part, state, place);
        if mood.shows_focus {
            cx.focus_ring(self.part, place);
        }
        if state == State::Pressed {
            let down = cx.px(1.0);
            place = place.translate(down, down);
        }
        let ink = cx.look.surface(self.part, state).ink;
        let words = cx.lay_out(&self.text);
        let at = Point::new(place.centered(words.size()).x, cx.middle(place, &words));
        cx.text_in(&words, at, ink);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let is_return = matches!(input, Input::Key(press) if press.key == Key::Return);
        !is_return && click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn focus_by_click(&self) -> bool {
        false
    }

    fn has_focus_ring(&self) -> bool {
        false
    }
}

/// Words that aren't the name of what shows them.
#[derive(Debug, Clone, PartialEq)]
struct Words {
    text: String,
    right: bool,
}

impl Words {
    fn right(text: &str) -> Words {
        Words {
            text: text.into(),
            right: true,
        }
    }

    fn middle(text: &str) -> Words {
        Words {
            text: text.into(),
            right: false,
        }
    }
}

impl Control for Words {
    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let spec = TextSpec::new(self.text.as_str(), cx.text_style());
        cx.text(&spec).size()
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        let words = cx.lay_out(&self.text);
        let wide = words.size().width;
        let x = if self.right {
            place.right() - wide
        } else {
            place.centered(words.size()).x
        };
        let y = cx.middle(cx.rect(), &words);
        cx.text(&words, Point::new(x, y));
    }
}
