//! A field for the keys of a shortcut: takes what is pressed, and also what is typed.

use doma_profile::canonical_keys;
use doma_toolkit::{
    Control, Cursor, DrawCx, Field, Input, InputCx, Key, KeyPress, Lay, Look, MeasureCx, Part,
    Refusal, Size, Space, View, What, text_field,
};
use serde_json::json;
use std::rc::Rc;

/// A combination arrives as `What::Custom({"keys": "Super+B"})`, and typed text like in any other field.
///
/// While it has the keyboard, it asks the desktop for every key, so that a combination can be recorded that already
/// does something. `Tab`, `Return` and `Esc` alone do what they do everywhere.
pub fn recorder(id: &str, keys: &str, hint: &str, invalid: bool) -> View {
    let mut view = text_field(id, keys).hint(hint).invalid(invalid);
    let field = view.control.as_ref();
    let field = field.and_then(|field| field.as_any().downcast_ref::<Field>());
    if let Some(field) = field.cloned() {
        view.control = Some(Rc::new(Recorder(field)));
    }
    view
}

#[derive(Debug, Clone, PartialEq)]
struct Recorder(Field);

/// The keys as the profile writes them, if this is something for a shortcut and not for the text.
fn combination(press: &KeyPress) -> Option<String> {
    let name = name_of(press)?;
    let alone = matches!(press.key, Key::F(_) | Key::Other(_));
    if !alone && !press.mods.is_command() {
        return None;
    }
    let held = [
        (press.mods.ctrl, "Ctrl+"),
        (press.mods.alt, "Alt+"),
        (press.mods.shift, "Shift+"),
        (press.mods.logo, "Super+"),
    ];
    let mut keys: String = held
        .iter()
        .filter(|(held, _)| *held)
        .map(|(_, name)| *name)
        .collect();
    keys.push_str(&name);
    canonical_keys(&keys).ok()
}

/// What the profile calls a key. `None` for one that is only held, and for those without a name.
fn name_of(press: &KeyPress) -> Option<String> {
    // With another alphabet, or with Shift, the character isn't the name of the key.
    if let Some(latin) = press.latin.filter(char::is_ascii_alphanumeric) {
        return Some(latin.to_ascii_uppercase().to_string());
    }
    Some(match press.key {
        Key::Char(' ') => "space".into(),
        Key::Char('+') => "plus".into(),
        Key::Char(sign) => sign.to_uppercase().collect(),
        Key::Return => "Return".into(),
        Key::Escape => "Escape".into(),
        Key::Tab => "Tab".into(),
        Key::Backspace => "BackSpace".into(),
        Key::Delete => "Delete".into(),
        Key::Insert => "Insert".into(),
        Key::Up => "Up".into(),
        Key::Down => "Down".into(),
        Key::Left => "Left".into(),
        Key::Right => "Right".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "Page_Up".into(),
        Key::PageDown => "Page_Down".into(),
        Key::Menu => "Menu".into(),
        Key::F(number) => format!("F{number}"),
        // Keys for sound and light, by their X key symbols.
        Key::Other(symbol) => match symbol {
            0xff61 => "Print",
            0xff13 => "Pause",
            0x1008_ff02 => "XF86MonBrightnessUp",
            0x1008_ff03 => "XF86MonBrightnessDown",
            0x1008_ff11 => "XF86AudioLowerVolume",
            0x1008_ff12 => "XF86AudioMute",
            0x1008_ff13 => "XF86AudioRaiseVolume",
            0x1008_ff14 => "XF86AudioPlay",
            0x1008_ff15 => "XF86AudioStop",
            0x1008_ff16 => "XF86AudioPrev",
            0x1008_ff17 => "XF86AudioNext",
            0x1008_ffb2 => "XF86AudioMicMute",
            _ => return None,
        }
        .into(),
        _ => return None,
    })
}

impl Control for Recorder {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Focus => cx.all_keys(true),
            Input::Blur => cx.all_keys(false),
            Input::Key(press) => {
                if let Some(keys) = combination(press) {
                    if !press.repeat {
                        cx.tell(What::Custom(json!({ "keys": keys })));
                    }
                    return true;
                }
            }
            _ => {}
        }
        self.0.input(input, cx)
    }

    // Everything else is as in the field.

    fn lay(&self, view: &View, look: &Look) -> Lay {
        self.0.lay(view, look)
    }

    fn surface(&self, view: &View) -> Option<Part> {
        self.0.surface(view)
    }

    fn measure(&self, view: &View, space: Space, cx: &mut MeasureCx) -> Size {
        self.0.measure(view, space, cx)
    }

    fn baseline(&self, view: &View, cx: &mut MeasureCx) -> Option<i32> {
        self.0.baseline(view, cx)
    }

    fn draw(&self, cx: &mut DrawCx) {
        self.0.draw(cx)
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        self.0.draw_over(cx)
    }

    fn focusable(&self) -> bool {
        self.0.focusable()
    }

    fn always_shows_focus(&self) -> bool {
        self.0.always_shows_focus()
    }

    fn has_focus_ring(&self) -> bool {
        self.0.has_focus_ring()
    }

    fn cursor(&self) -> Cursor {
        self.0.cursor()
    }

    fn actions(&self) -> &'static [&'static str] {
        self.0.actions()
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        self.0.act(action, value, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_toolkit::Mods;

    fn keys(key: Key, mods: Mods) -> Option<String> {
        combination(&KeyPress::new(key, mods))
    }

    #[test]
    fn combinations_are_written_as_in_the_profile() {
        let logo = Mods {
            logo: true,
            ..Mods::NONE
        };
        let all = Mods {
            logo: true,
            ctrl: true,
            alt: true,
            shift: true,
        };
        assert_eq!(keys(Key::Char('b'), logo).unwrap(), "Super+B");
        assert_eq!(keys(Key::Return, logo).unwrap(), "Super+Return");
        assert_eq!(keys(Key::PageDown, all).unwrap(), "Ctrl+Alt+Shift+Super+Page_Down");
        assert_eq!(keys(Key::Char('+'), Mods::CTRL).unwrap(), "Ctrl+plus");
        assert_eq!(keys(Key::Char(' '), Mods::ALT).unwrap(), "Alt+space");
        assert_eq!(keys(Key::Char('-'), Mods::CTRL).unwrap(), "Ctrl+minus");
        assert_eq!(keys(Key::F(5), Mods::NONE).unwrap(), "F5");
        assert_eq!(keys(Key::Other(0x1008_ff12), Mods::NONE).unwrap(), "XF86AudioMute");
    }

    #[test]
    fn what_is_typed_or_only_held_isnt_a_combination() {
        assert_eq!(keys(Key::Char('b'), Mods::NONE), None);
        assert_eq!(keys(Key::Char('b'), Mods::SHIFT), None);
        assert_eq!(keys(Key::Return, Mods::NONE), None);
        assert_eq!(keys(Key::Tab, Mods::SHIFT), None);
        assert_eq!(keys(Key::Modifier, Mods::ALT), None);
        assert_eq!(keys(Key::Other(0x1234), Mods::CTRL), None);
    }

    #[test]
    fn the_key_counts_and_not_what_it_types() {
        let shifted = KeyPress {
            key: Key::Char('!'),
            mods: Mods {
                logo: true,
                shift: true,
                ..Mods::NONE
            },
            text: None,
            latin: Some('1'),
            repeat: false,
        };
        assert_eq!(combination(&shifted).unwrap(), "Shift+Super+1");
        let greek = KeyPress {
            key: Key::Char('β'),
            latin: Some('b'),
            mods: Mods::CTRL,
            ..shifted
        };
        assert_eq!(combination(&greek).unwrap(), "Ctrl+B");
    }
}
