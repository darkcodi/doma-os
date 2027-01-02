//! A field that shows what is chosen, and opens a list to choose something else.

use accesskit::Role as Kit;
use std::sync::Arc;

use crate::{
    app::{Menu, MenuItem},
    control::{Control, Input, InputCx, MeasureCx, MenuPlace, Refusal, Space},
    controls::{signs, whole_in},
    draw::DrawCx,
    event::{Key, KeyPress, MouseButton, Value, What},
    geometry::{Point, Rect, Size},
    look::{IconState, Look, Paint, Part, Picture, State},
    style::{Lay, Len},
    text::TextSpec,
    view::View,
};

/// One of the things to choose from. Plain words are one too: `"Fill the screen".into()`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    pub text: String,
    /// What tests call it. Otherwise the ID of the drop-down and its number, such as `settings.fit.0`.
    pub id: Option<String>,
    /// The name of an icon of the look.
    pub icon: Option<String>,
    /// Instead of `icon`: the icon of a program that isn't part of Doma.
    pub picture: Option<Arc<Picture>>,
    pub disabled: bool,
}

impl Choice {
    pub fn new(text: impl Into<String>) -> Choice {
        Choice {
            text: text.into(),
            ..Choice::default()
        }
    }

    pub fn id(mut self, id: impl Into<String>) -> Choice {
        self.id = Some(id.into());
        self
    }

    pub fn icon(mut self, name: impl Into<String>) -> Choice {
        self.icon = Some(name.into());
        self
    }

    /// A picture as the icon, such as the one of a program that isn't part of Doma. It is made to fit.
    pub fn picture(mut self, picture: Arc<Picture>) -> Choice {
        self.picture = Some(picture);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Choice {
        self.disabled = disabled;
        self
    }
}

impl From<&str> for Choice {
    fn from(text: &str) -> Choice {
        Choice::new(text)
    }
}

impl From<String> for Choice {
    fn from(text: String) -> Choice {
        Choice::new(text)
    }
}

/// Shows the chosen one of several, and the others in a list. Tells the app [`What::Change`] with [`Value::Choice`].
#[derive(Debug, Clone, PartialEq)]
pub struct DropDown {
    pub choices: Vec<Choice>,
    pub chosen: Option<usize>,
    /// Shows while nothing is chosen.
    pub hint: String,
    menu: Menu,
}

/// A field with the chosen one of these. A click opens a list with all of them.
///
/// ```
/// use doma_toolkit::{Choice, drop_down};
/// drop_down("settings.wallpaper.fit", Some(0), ["Fill the screen", "Show all of it", "Repeat"]).name("Fit");
/// drop_down("settings.shortcut.open", None, [Choice::new("Explorer").icon("explorer")]).unchosen("Choose an app");
/// ```
///
/// Its name isn't shown: put it beside it, for example with [`line`](crate::line), which also gives it that name.
/// Its value is the text of the choice.
#[track_caller]
pub fn drop_down<C: Into<Choice>>(
    id: impl Into<String>,
    chosen: Option<usize>,
    choices: impl IntoIterator<Item = C>,
) -> View {
    let id = id.into();
    let choices: Vec<Choice> = choices.into_iter().map(Into::into).collect();
    let chosen = chosen.filter(|at| *at < choices.len());
    let items = choices.iter().enumerate().map(|(at, choice)| {
        let own = choice.id.clone().unwrap_or_else(|| format!("{id}.{at}"));
        let mut item = MenuItem::new(own, choice.text.as_str()).disabled(choice.disabled);
        item.icon = choice.icon.clone();
        item.picture = choice.picture.clone();
        item.checked = Some(chosen == Some(at));
        item
    });
    let menu = Menu::new(id.as_str(), "", items);
    let value = chosen.map(|at| choices[at].text.clone());
    let control = DropDown {
        menu,
        choices,
        chosen,
        hint: String::new(),
    };
    let mut view = View::of(id, Kit::ComboBox, control);
    view.value = value;
    view
}

impl View {
    /// What a drop-down shows while nothing is chosen.
    pub fn unchosen(mut self, hint: impl Into<String>) -> View {
        let own = self
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<DropDown>());
        if let Some(own) = own {
            let mut own = own.clone();
            own.hint = hint.into();
            self.control = Some(std::rc::Rc::new(own));
        }
        self
    }
}

impl DropDown {
    fn shown(&self) -> Option<&Choice> {
        self.choices.get(self.chosen?)
    }

    fn words(&self) -> &str {
        self.shown().map_or(&self.hint, |choice| &choice.text)
    }

    fn open(&self, cx: &mut InputCx) {
        let size = cx.rect().size();
        cx.open_menu(
            self.menu.items.clone(),
            MenuPlace::Below(Rect::from_size(size)),
        );
    }

    fn choose(&self, at: usize, cx: &mut InputCx) {
        if self.chosen != Some(at) {
            cx.tell(What::Change(Value::Choice(at)));
        }
    }

    /// The next choice that begins with what was typed.
    fn typed(&self, press: &KeyPress) -> Option<usize> {
        let letter = press.text.as_deref()?.to_lowercase();
        if letter.trim().is_empty() || press.mods.is_command() {
            return None;
        }
        let count = self.choices.len();
        let from = self.chosen.map_or(0, |at| at + 1);
        (0..count).map(|step| (from + step) % count).find(|at| {
            let choice = &self.choices[*at];
            !choice.disabled && choice.text.to_lowercase().starts_with(&letter)
        })
    }
}

impl Control for DropDown {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.field;
        // The arrow, and the lines beside it.
        let right = sizes.drop[0] + 2.0;
        Lay {
            height: Some(Len::Px(look.size.field.height)),
            padding: [
                None,
                Some(Len::Px(right)),
                None,
                Some(Len::Px(sizes.padding)),
            ],
            shrink: Some(1.0),
            min_width: Some(Len::Px(sizes.padding + right)),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::DropDown)
    }

    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let words = self.words();
        let has_icon = |choice: &&Choice| choice.icon.is_some() || choice.picture.is_some();
        let icon = self.shown().filter(has_icon);
        let words = cx.text(&TextSpec::new(words, cx.text_style())).size();
        let icon = icon.map_or(0, |_| {
            cx.px(cx.look.size.icon_small) + cx.px(cx.look.size.field.icon_gap)
        });
        Size::new(words.width + icon, words.height)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let look = cx.look;
        let sizes = &look.size.field;
        let words = self.words();
        let (rect, line) = (cx.rect(), cx.px(1.0));
        let [width, height] = sizes.drop.map(|size| cx.px(size));
        let button = Rect::new(
            rect.right() - 2 * line - width,
            rect.y + 2 * line,
            width,
            height,
        );
        let mut place = cx.inner();
        let size = cx.px(look.size.icon_small);
        let at = Rect::new(place.x, rect.y, size, rect.height);
        let has_icon = match self.shown() {
            Some(Choice {
                picture: Some(picture),
                ..
            }) => {
                let at = at.centered(Size::new(size, size));
                cx.picture(picture.clone(), whole_in(picture, at));
                true
            }
            Some(Choice {
                icon: Some(name), ..
            }) => {
                cx.icon(name, look.size.icon_small, IconState::default(), at);
                true
            }
            _ => false,
        };
        if has_icon {
            let used = size + cx.px(sizes.icon_gap);
            place = Rect::new(place.x + used, place.y, place.width - used, place.height);
        }
        if cx.mood().shows_focus {
            let inside = Rect::from_edges(
                rect.x + 3 * line,
                rect.y + 3 * line,
                button.x - line,
                rect.bottom() - 3 * line,
            );
            let ground = look.color(Paint::Select);
            cx.fill(inside, ground);
        }
        let ink = if cx.mood().shows_focus {
            look.color(Paint::SelectInk)
        } else if self.chosen.is_none() {
            cx.color(Paint::InkHint)
        } else {
            cx.ink()
        };
        let words = cx.lay_out_as(&TextSpec::new(words, cx.text_style()).within(place.width));
        let y = cx.middle(rect, &words);
        cx.text_in(&words, Point::new(place.x, y), ink);
        let state = if cx.mood().disabled {
            State::Disabled
        } else if cx.mood().pressed || cx.mood().selected {
            State::Pressed
        } else {
            State::Rest
        };
        cx.surface_as(Part::DropButton, state, button);
        let ink = look.surface(Part::DropButton, state).ink;
        let at = Point::new(button.x + cx.px(4.0), button.y + cx.px(7.0));
        cx.pixels(signs::DOWN, at, ink);
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press {
                button: MouseButton::Left,
                ..
            } => {
                if cx.menu_open_at() == Some(cx.id()) {
                    cx.close_menus();
                } else {
                    self.open(cx);
                }
                true
            }
            // Pressing, pulling down to a choice and letting go is one movement.
            Input::Release { .. } => true,
            // While the menu is open, the keys are the menu's.
            Input::Key(_) if cx.menu_open_at().is_some() => false,
            Input::Key(press) => {
                let opens = press.is(Key::Char(' '))
                    || press.is(Key::Up)
                    || press.is(Key::Down)
                    || press.key == Key::Down && press.mods == crate::Mods::ALT;
                if opens {
                    if !press.repeat {
                        self.open(cx);
                    }
                    return true;
                }
                match self.typed(press) {
                    Some(at) => {
                        self.choose(at, cx);
                        true
                    }
                    None => false,
                }
            }
            Input::Chosen(at) => {
                self.choose(*at, cx);
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn actions(&self) -> &'static [&'static str] {
        &["set-value"]
    }

    /// Takes the text of a choice.
    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "set-value" {
            return Err(Refusal::unsupported(action));
        }
        let wanted = value.unwrap_or_default();
        let found = self.choices.iter().position(|choice| choice.text == wanted);
        match found {
            Some(at) if self.choices[at].disabled => Err(Refusal::new(
                "disabled",
                format!("\"{wanted}\" is turned off at the moment."),
            )),
            Some(at) => {
                self.choose(at, cx);
                Ok(())
            }
            None => Err(Refusal::new(
                "not-found",
                format!("\"{}\" has no choice \"{wanted}\".", cx.id()),
            )),
        }
    }

    fn describe(&self, node: &mut accesskit::Node) {
        node.set_has_popup(accesskit::HasPopup::Menu);
    }

    fn menu(&self) -> Option<&Menu> {
        Some(&self.menu)
    }
}
