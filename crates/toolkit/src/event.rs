//! What a person, or a test, did.

use std::{collections::BTreeSet, fmt, str::FromStr, sync::Arc};

use crate::collections::{Columns, Dropped, Typed};

/// Tells an app that something happened to one of its controls.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// The key of the window, from [`WindowSpec`](crate::WindowSpec).
    pub window: String,
    /// The control, such as `explorer.keep-after-restart`. Empty if it happened to the window itself.
    pub id: String,
    /// For a menu item: the control whose menu it was in. For a paste: the destination given to
    /// [`Cx::paste_as_for`](crate::Cx::paste_as_for). Otherwise empty.
    pub target: String,
    /// Keys that were held.
    pub mods: Mods,
    pub what: What,
}

/// What happened.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum What {
    /// A button or menu item was used: by click, `Return`, `Space`, shortcut, or by a test.
    Activate,
    /// The row with this number was opened: by double-click or `Return`. A control that isn't a list says 0.
    Open(usize),
    /// The middle button was used on the row with this number. If it is a place, it opens in a window of its own.
    OpenBeside(usize),
    /// The selection of a list should become this one. Put it into your state, or the list doesn't change.
    Select(Selection),
    /// A check box, field, slider or choice should become this. Put it into your state.
    Change(Value),
    /// `Return` in a field.
    Submit,
    /// `Tab` in a field with a list [below it](crate::View::guesses). The field should say what this item stands for.
    Complete(String),
    /// `Esc`, with no menu open and nobody else interested.
    Cancel,
    /// A key that nothing in the window wanted.
    Key(KeyPress),
    /// A control that can be dragged moved. Logical pixels from where the drag began.
    Drag { phase: Phase, dx: f32, dy: f32 },
    /// The wheel over a control that asked for it, in logical pixels. More than 0 goes right and down.
    Scroll { dx: f32, dy: f32 },
    /// The pointer came over a control that asked for it, or left it.
    Hover(bool),
    /// A column header was clicked, or a similar numbered part of a control.
    Part(usize),
    /// Something in a row of them should be at another place, such as an open tab.
    Move { from: usize, to: usize },
    /// The columns of a list should become these: another width, or another order. Put them into your state, and sort
    /// the rows if [`Columns::sort`] is different.
    Columns(Columns),
    /// The beginning of a name was typed in a list. Find the row with [`Typed::pick`], and show it with
    /// [`Cx::reveal`](crate::Cx::reveal).
    Typed(Typed),
    /// A row of a tree should be open, or closed.
    Expand { row: usize, open: bool },
    /// The selected rows are being dragged out. Say what they are with [`Cx::carry`](crate::Cx::carry), now or never.
    PickUp,
    /// Something was dropped here.
    Drop(Dropped),
    /// Icons that can be put [anywhere](crate::Icons::free) were moved within their group: which, and how far each of
    /// them is from the corner of the group now, in logical pixels.
    Placed(Vec<(usize, (f32, f32))>),
    /// The close box of the window. The window closes when [`App::windows`](crate::App::windows) stops listing it.
    Close,
    /// The window has a new size in logical pixels.
    Resized { width: f32, height: f32 },
    /// The window became the one with the keyboard, or stopped being it.
    Active(bool),
    /// Ctrl, Alt, Shift or Super went down or was let go, and these are held now. Also what is held when the window gets the
    /// keyboard. Only a window with [`WindowSpec::tells_held`](crate::WindowSpec::tells_held) says so.
    Held(Mods),
    /// Somebody can see the window again, or nobody can any more: it was minimized, or the displays went dark. What only
    /// repeats to be looked at, such as a clock, waits until then, so that nothing wakes up for it.
    Shown(bool),
    /// The keyboard went from this field or list to another control or another window. Only those say so that are asked to,
    /// with [`View::tells_leave`](crate::View::tells_leave) or [`List::tells_use`](crate::List::tells_use).
    Leave,
    /// The text from the clipboard, asked for with [`Cx::paste`](crate::Cx::paste).
    Paste(String),
    /// The files on the clipboard, asked for with [`Cx::paste_files`](crate::Cx::paste_files). It comes from the window.
    PasteFiles {
        files: Vec<std::path::PathBuf>,
        /// They were cut, so they move.
        cut: bool,
    },
    /// The clipboard in another form than text, asked for with [`Cx::paste_as`](crate::Cx::paste_as).
    PasteAs { form: String, data: Arc<[u8]> },
    /// A key combination was recorded, text was dropped, or whatever else a control of its own kind reports.
    Custom(serde_json::Value),
}

impl What {
    /// For the log: what happened, and nothing that somebody typed. It could be a password.
    pub(crate) fn without_words(&self) -> impl fmt::Debug + '_ {
        fmt::from_fn(move |f| match self {
            What::Change(Value::Text(_)) => f.write_str("Change(Text)"),
            What::Complete(_) => f.write_str("Complete"),
            What::Key(_) => f.write_str("Key"),
            What::Typed(_) => f.write_str("Typed"),
            What::Drop(_) => f.write_str("Drop"),
            What::PasteAs { .. } => f.write_str("PasteAs"),
            What::Paste(_) => f.write_str("Paste"),
            What::PasteFiles { .. } => f.write_str("PasteFiles"),
            What::Custom(_) => f.write_str("Custom"),
            other => fmt::Debug::fmt(other, f),
        })
    }
}

/// A value a control was given.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Bool(bool),
    Number(f64),
    /// One of several, counted from 0.
    Choice(usize),
}

/// Where in a drag we are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Start,
    Move,
    End,
    /// `Esc`, or the window lost the pointer. Put everything back.
    Cancel,
}

/// The selected rows of a list, counted from 0.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    rows: BTreeSet<usize>,
    /// The row the keyboard is at.
    pub lead: Option<usize>,
    /// Where a range began that `Shift` extends.
    pub anchor: Option<usize>,
}

impl Selection {
    pub fn none() -> Selection {
        Selection::default()
    }

    pub fn one(row: usize) -> Selection {
        Selection {
            rows: BTreeSet::from([row]),
            lead: Some(row),
            anchor: Some(row),
        }
    }

    /// From an optional row, which is how an app with a single choice keeps it.
    pub fn maybe(row: Option<usize>) -> Selection {
        row.map_or_else(Selection::none, Selection::one)
    }

    pub fn all(count: usize) -> Selection {
        Selection {
            rows: (0..count).collect(),
            lead: count.checked_sub(1),
            anchor: (count > 0).then_some(0),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn contains(&self, row: usize) -> bool {
        self.rows.contains(&row)
    }

    /// From the top.
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.rows.iter().copied()
    }

    /// The row, if exactly one is selected.
    pub fn single(&self) -> Option<usize> {
        self.rows.first().copied().filter(|_| self.rows.len() == 1)
    }

    /// Adds the row, or takes it out.
    pub fn toggled(&self, row: usize) -> Selection {
        let mut next = self.clone();
        if !next.rows.remove(&row) {
            next.rows.insert(row);
        }
        next.lead = Some(row);
        next.anchor = Some(row);
        next
    }

    /// Everything from where the range began to this row.
    pub fn extended(&self, row: usize) -> Selection {
        let anchor = self.anchor.or(self.lead).unwrap_or(row);
        Selection {
            rows: (anchor.min(row)..=anchor.max(row)).collect(),
            lead: Some(row),
            anchor: Some(anchor),
        }
    }
}

impl FromIterator<usize> for Selection {
    fn from_iter<T: IntoIterator<Item = usize>>(rows: T) -> Selection {
        let rows: BTreeSet<usize> = rows.into_iter().collect();
        Selection {
            lead: rows.last().copied(),
            anchor: rows.first().copied(),
            rows,
        }
    }
}

/// Keys held while something else happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

impl Mods {
    pub const NONE: Mods = Mods {
        shift: false,
        ctrl: false,
        alt: false,
        logo: false,
    };
    pub const SHIFT: Mods = Mods {
        shift: true,
        ..Mods::NONE
    };
    pub const CTRL: Mods = Mods {
        ctrl: true,
        ..Mods::NONE
    };
    pub const ALT: Mods = Mods {
        alt: true,
        ..Mods::NONE
    };

    pub fn is_none(self) -> bool {
        self == Mods::NONE
    }

    /// Ctrl, Alt or Super: the key means a command, not text.
    pub fn is_command(self) -> bool {
        self.ctrl || self.alt || self.logo
    }
}

/// A key, after the keyboard layout and before any text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Key {
    /// A letter, digit or sign, in lower case. The space bar is `' '`.
    Char(char),
    Return,
    Escape,
    Tab,
    Backspace,
    Delete,
    Insert,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Menu,
    F(u8),
    /// `Shift`, `Ctrl`, `Alt` or `Super` alone.
    Modifier,
    /// Anything else, as its X key symbol.
    Other(u32),
}

impl Key {
    pub fn name(self) -> String {
        match self {
            Key::Char(' ') => "Space".into(),
            Key::Char('+') => "Plus".into(),
            Key::Char(letter) => letter.to_uppercase().collect(),
            Key::PageUp => "Page Up".into(),
            Key::PageDown => "Page Down".into(),
            Key::Escape => "Esc".into(),
            Key::F(number) => format!("F{number}"),
            Key::Other(symbol) => format!("key {symbol:#x}"),
            other => format!("{other:?}"),
        }
    }
}

/// A key that was pressed, or repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPress {
    pub key: Key,
    pub mods: Mods,
    /// What it types, if anything.
    pub text: Option<String>,
    /// The letter this key has on a Latin layout, so that shortcuts work with others too.
    pub latin: Option<char>,
    /// Sent because the key is held.
    pub repeat: bool,
    /// The place of the key on the keyboard, as Linux numbers them. For a control that passes keys on to another
    /// computer. None if there is no real key behind it.
    pub code: Option<u32>,
    /// More about it, for a control that passes keys on to another program. None if there is no real key behind it.
    pub real: Option<RealKey>,
}

/// What the keyboard said about a key, before anything was made of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RealKey {
    /// Its X key symbol. Those of the number pad and of the two sides of `Shift` are different.
    pub symbol: u32,
    /// The letter or sign with everything that is held, also if that is `Ctrl` or `Alt`: `Alt+Shift+A` has `A`.
    pub sign: Option<char>,
    /// The one it has with nothing held.
    pub plain: Option<char>,
    pub caps_lock: bool,
    pub num_lock: bool,
}

impl KeyPress {
    pub fn new(key: Key, mods: Mods) -> KeyPress {
        let text = match key {
            Key::Char(letter) if !mods.is_command() => Some(if mods.shift {
                letter.to_uppercase().collect()
            } else {
                letter.to_string()
            }),
            _ => None,
        };
        KeyPress {
            key,
            mods,
            text,
            latin: match key {
                Key::Char(letter) if letter.is_ascii() => Some(letter),
                _ => None,
            },
            repeat: false,
            code: None,
            real: None,
        }
    }

    /// Whether this is `key` with nothing held.
    pub fn is(&self, key: Key) -> bool {
        self.key == key && self.mods.is_none()
    }

    /// Whether this is `Return` or `Space` with nothing held: the keys that use a control.
    pub fn uses(&self) -> bool {
        self.is(Key::Return) || self.is(Key::Char(' '))
    }
}

/// A key combination, written `Alt+O` or `Ctrl+Shift+Page Up`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub mods: Mods,
    pub key: Key,
}

impl Shortcut {
    pub fn matches(&self, press: &KeyPress) -> bool {
        if press.mods != self.mods {
            // Shift is already in the character of `Ctrl++` and the like.
            let without_shift = Mods {
                shift: self.mods.shift,
                ..press.mods
            };
            let sign = matches!(self.key, Key::Char(sign) if !sign.is_alphanumeric());
            if !(sign && without_shift == self.mods) {
                return false;
            }
        }
        press.key == self.key
            || matches!((self.key, press.latin), (Key::Char(own), Some(latin)) if own == latin)
    }

    /// The names of the keys, in the order they are shown.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = [
            (self.mods.logo, "Super"),
            (self.mods.ctrl, "Ctrl"),
            (self.mods.alt, "Alt"),
            (self.mods.shift, "Shift"),
        ]
        .into_iter()
        .filter(|(held, _)| *held)
        .map(|(_, name)| name.to_string())
        .collect();
        names.push(self.key.name());
        names
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.names().join("+"))
    }
}

/// The text isn't a key combination.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("\"{0}\" is not a key combination. Write it like Alt+O.")]
pub struct NotAShortcut(pub String);

impl FromStr for Shortcut {
    type Err = NotAShortcut;

    fn from_str(text: &str) -> Result<Shortcut, NotAShortcut> {
        let wrong = || NotAShortcut(text.to_string());
        let mut mods = Mods::NONE;
        let mut key = None;
        for part in text.split('+').map(str::trim) {
            if key.is_some() {
                return Err(wrong());
            }
            match part.to_lowercase().as_str() {
                "super" => mods.logo = true,
                "ctrl" | "control" => mods.ctrl = true,
                "alt" => mods.alt = true,
                "shift" => mods.shift = true,
                name => {
                    key = Some(match name {
                        "return" | "enter" => Key::Return,
                        "esc" | "escape" => Key::Escape,
                        "tab" => Key::Tab,
                        "backspace" => Key::Backspace,
                        "delete" | "del" => Key::Delete,
                        "insert" => Key::Insert,
                        "up" => Key::Up,
                        "down" => Key::Down,
                        "left" => Key::Left,
                        "right" => Key::Right,
                        "home" => Key::Home,
                        "end" => Key::End,
                        "page up" | "pageup" => Key::PageUp,
                        "page down" | "pagedown" => Key::PageDown,
                        "menu" => Key::Menu,
                        "space" => Key::Char(' '),
                        "plus" => Key::Char('+'),
                        name => {
                            let mut letters = name.chars();
                            match (letters.next(), letters.as_str()) {
                                (Some(letter), "") => Key::Char(letter),
                                (Some('f'), number) => Key::F(
                                    number
                                        .parse()
                                        .ok()
                                        .filter(|n| (1..=35).contains(n))
                                        .ok_or_else(wrong)?,
                                ),
                                _ => return Err(wrong()),
                            }
                        }
                    });
                }
            }
        }
        key.map(|key| Shortcut { mods, key }).ok_or_else(wrong)
    }
}

/// A button of the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    /// At the side of a mouse, for the way back. No control sees it, see [`MouseButton::keys`].
    Back,
    /// The other one there.
    Forward,
}

impl MouseButton {
    /// The keys that a button at the side of a mouse stands for: `Alt+Left` and `Alt+Right`. So every app that has **Back** in its
    /// menus, or on a tool with these keys, has it on the mouse as well. Other apps never hear of the button.
    pub fn keys(self) -> Option<KeyPress> {
        let key = match self {
            MouseButton::Back => Key::Left,
            MouseButton::Forward => Key::Right,
            _ => return None,
        };
        Some(KeyPress::new(key, Mods::ALT))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_that_was_typed_gets_into_a_log() {
        let letter = KeyPress {
            key: Key::Char('q'),
            mods: Mods::NONE,
            text: Some("q".into()),
            latin: None,
            repeat: false,
            code: None,
            real: None,
        };
        for (what, says) in [
            (What::Change(Value::Text("amber".into())), "Change(Text)"),
            (What::Complete("amber".into()), "Complete"),
            (What::Paste("amber".into()), "Paste"),
            (What::Key(letter), "Key"),
            (What::Custom("amber".into()), "Custom"),
            // The rest is there for whoever looks for a mistake.
            (What::Change(Value::Bool(true)), "Change(Bool(true))"),
        ] {
            assert_eq!(format!("{:?}", what.without_words()), says);
        }
    }

    #[test]
    fn shortcuts_read_and_write_the_same() {
        for text in [
            "Alt+O",
            "Super+B",
            "Super+Return",
            "Ctrl+Shift+Page Up",
            "F5",
            "Ctrl+Plus",
            "Alt+Space",
            "Super+1",
        ] {
            assert_eq!(text.parse::<Shortcut>().unwrap().to_string(), text);
        }
        for wrong in ["", "Alt", "Alt+", "Alt+O+P", "Alt+nonsense", "F99"] {
            assert!(wrong.parse::<Shortcut>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_shortcut_needs_exactly_its_keys() {
        let open: Shortcut = "Alt+O".parse().unwrap();
        assert!(open.matches(&KeyPress::new(Key::Char('o'), Mods::ALT)));
        assert!(!open.matches(&KeyPress::new(Key::Char('o'), Mods::CTRL)));
        assert!(!open.matches(&KeyPress::new(
            Key::Char('o'),
            Mods {
                alt: true,
                shift: true,
                ..Mods::NONE
            }
        )));
    }

    #[test]
    fn a_shortcut_works_on_a_layout_without_latin_letters() {
        let open: Shortcut = "Alt+O".parse().unwrap();
        let press = KeyPress {
            key: Key::Char('щ'),
            mods: Mods::ALT,
            text: None,
            latin: Some('o'),
            repeat: false,
            code: None,
            real: None,
        };
        assert!(open.matches(&press));
    }

    #[test]
    fn a_range_grows_and_shrinks_from_where_it_began() {
        let from = Selection::one(4);
        let down = from.extended(7);
        assert_eq!(down.rows().collect::<Vec<_>>(), [4, 5, 6, 7]);
        let up = down.extended(2);
        assert_eq!(up.rows().collect::<Vec<_>>(), [2, 3, 4]);
        assert_eq!((up.lead, up.anchor), (Some(2), Some(4)));
    }

    #[test]
    fn toggling_twice_changes_nothing_but_the_lead() {
        let both = Selection::one(1).toggled(3);
        assert_eq!(both.rows().collect::<Vec<_>>(), [1, 3]);
        assert_eq!(both.toggled(3).rows().collect::<Vec<_>>(), [1]);
        assert_eq!(both.single(), None);
        assert_eq!(Selection::one(1).single(), Some(1));
    }
}
