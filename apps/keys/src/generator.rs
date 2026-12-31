//! **Generator…**: a new password by length, digits and signs, with [`doma_keys::generate`]. Package 9.

use crate::part::{self, Msg, Part as Window, Stays};
use doma_keys::{Recipe, Secret, generate};
use doma_toolkit::*;
use std::time::Duration;

const KEY: &str = "generator";

/// So long a copied value stays in the clipboard.
const COPIED: Duration = Duration::from_secs(60);
const SHORTEST: f64 = 8.0;
const LONGEST: f64 = 64.0;

pub struct Generator {
    recipe: Recipe,
    new: Secret,
    trouble: &'static str,
    /// The one that shows is on the clipboard.
    is_copied: bool,
    /// How often something was copied. The minute of an earlier one means nothing.
    copies: u32,
}

pub fn open() -> Option<Box<dyn Window>> {
    let mut generator = Generator {
        recipe: Recipe::default(),
        new: Secret::default(),
        trouble: "",
        is_copied: false,
        copies: 0,
    };
    generator.make();
    Some(Box::new(generator))
}

impl Generator {
    fn make(&mut self) {
        // What is on the clipboard is another one from now on.
        self.is_copied = false;
        match generate(&self.recipe) {
            Ok(new) => (self.new, self.trouble) = (new, ""),
            Err(_) => self.trouble = "This computer has no random numbers right now. Try again.",
        }
    }

    fn copy(&mut self, cx: &mut Cx<Msg>) {
        // Somebody closes this window next, and then pastes.
        part::copy(cx, "New password", self.new.clone());
        self.is_copied = true;
        self.copies += 1;
        let after = Msg::Done {
            to: KEY,
            what: self.copies,
            done: Box::new(()),
        };
        cx.after(COPIED, after);
    }
}

impl Window for Generator {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        let width = Look::built_in().size.keys_parts.generator;
        WindowSpec::dialog(KEY, "Generator", "keys", width).icon("key")
    }

    fn view(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.keys_parts;
        let length = self.recipe.length as f64;
        let shown = label("generator.password", self.new.reveal())
            .wrapped()
            .text(Type::Mono)
            .align_self(Align::Center);
        let password = row([shown.grow()])
            .surface(Part::Sunk)
            .padding(8.0)
            .height(sizes.password);
        let says = match (self.trouble, self.is_copied) {
            ("", true) => "It is in the clipboard for one minute.",
            ("", false) => "It is kept nowhere until you use it.",
            (trouble, _) => trouble,
        };
        dialog(
            "key",
            [
                text("New password:"),
                password.margins(4.0, 0.0, 10.0, 0.0),
                row([
                    text("Length:"),
                    slider("generator.length", "Length", length, SHORTEST..=LONGEST)
                        .steps(1.0)
                        .value(format!("{length} letters"))
                        .grow(),
                    label("generator.count", format!("{length}")).width(sizes.count),
                ])
                .gap(8.0)
                .align(Align::Center),
                check_box("generator.digits", "Digits", self.recipe.digits)
                    .margins(6.0, 0.0, 0.0, 0.0),
                check_box(
                    "generator.signs",
                    "Signs, such as - _ . ! *",
                    self.recipe.signs,
                )
                .margins(4.0, 0.0, 10.0, 0.0),
                label("generator.says", says).wrapped().soft(),
            ],
            [
                button("generator.new", "New"),
                button("generator.copy", "Copy"),
                button("generator.use", "Use it").on_return(),
                button("generator.close", "Close").on_escape(),
            ],
        )
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) | ("generator.close", What::Activate) => {
                return Stays::Closes;
            }
            ("generator.length", What::Change(Value::Number(length))) => {
                self.recipe.length = length.clamp(SHORTEST, LONGEST) as usize;
                self.make();
            }
            ("generator.digits", What::Change(Value::Bool(on))) => {
                self.recipe.digits = on;
                self.make();
            }
            ("generator.signs", What::Change(Value::Bool(on))) => {
                self.recipe.signs = on;
                self.make();
            }
            ("generator.new", What::Activate) => self.make(),
            ("generator.copy", What::Activate) => self.copy(cx),
            ("generator.use", What::Activate) => {
                part::hand_over(cx, std::mem::take(&mut self.new));
                return Stays::Closes;
            }
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) -> Stays {
        if let Msg::Done { what, .. } = message
            && what == self.copies
        {
            self.is_copied = false;
        }
        Stays::Open
    }
}
