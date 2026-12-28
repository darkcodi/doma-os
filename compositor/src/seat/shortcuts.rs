//! Which keys do what: a table that is set from outside, the few keys that are built in, and the taps on `Super` and `Ctrl`.

use doma_profile::NextLayout;
use smithay::{
    backend::input::InputTime,
    input::keyboard::{Keysym, ModifiersState, keysyms, xkb},
};

use crate::wm::{Half, Side};

/// What is held while the key goes down. Other modifiers, such as Caps Lock, don't matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
}

impl From<&ModifiersState> for Held {
    fn from(state: &ModifiersState) -> Self {
        Held {
            ctrl: state.ctrl,
            alt: state.alt,
            shift: state.shift,
            logo: state.logo,
        }
    }
}

/// `Ctrl+Alt+Shift+Super+Key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Combo {
    pub held: Held,
    pub key: Keysym,
}

/// Names in the profile that xkbcommon spells differently.
const NAMES: &[(&str, u32)] = &[
    ("Return", keysyms::KEY_Return),
    ("Esc", keysyms::KEY_Escape),
    ("Tab", keysyms::KEY_Tab),
    ("Space", keysyms::KEY_space),
    ("Backspace", keysyms::KEY_BackSpace),
    ("Delete", keysyms::KEY_Delete),
    ("Insert", keysyms::KEY_Insert),
    ("Home", keysyms::KEY_Home),
    ("End", keysyms::KEY_End),
    ("PageUp", keysyms::KEY_Page_Up),
    ("PageDown", keysyms::KEY_Page_Down),
    ("Left", keysyms::KEY_Left),
    ("Right", keysyms::KEY_Right),
    ("Up", keysyms::KEY_Up),
    ("Down", keysyms::KEY_Down),
    ("Print", keysyms::KEY_Print),
    ("Pause", keysyms::KEY_Pause),
    ("Menu", keysyms::KEY_Menu),
    ("CapsLock", keysyms::KEY_Caps_Lock),
    ("NumLock", keysyms::KEY_Num_Lock),
    ("ScrollLock", keysyms::KEY_Scroll_Lock),
    ("Plus", keysyms::KEY_plus),
];

impl Combo {
    /// Reads the form the profile uses. The names of keys and modifiers are the canonical ones of `doma-profile`.
    pub fn parse(text: &str) -> Result<Combo, String> {
        let mut held = Held::default();
        let mut key = None;
        for part in text.split('+').map(str::trim) {
            match part {
                "Ctrl" => held.ctrl = true,
                "Alt" => held.alt = true,
                "Shift" => held.shift = true,
                "Super" => held.logo = true,
                name if key.is_none() => {
                    key = Some(key_named(name).ok_or_else(|| {
                        format!("The shortcut \"{text}\" can't work: there is no key \"{name}\".")
                    })?);
                }
                _ => {
                    return Err(format!(
                        "The shortcut \"{text}\" can't work: it has more than one key."
                    ));
                }
            }
        }
        let key = key.ok_or_else(|| {
            format!("The shortcut \"{text}\" can't work: it needs a key besides Ctrl, Alt, Shift and Super.")
        })?;
        Ok(Combo { held, key })
    }
}

/// The keysym for a name in the profile. Letters are the small ones, because that is what a key gives without Shift.
fn key_named(name: &str) -> Option<Keysym> {
    let mut letters = name.chars();
    if let (Some(letter), None) = (letters.next(), letters.next()) {
        let mut small = letter.to_lowercase();
        let letter = match (small.next(), small.next()) {
            (Some(small), None) => small,
            _ => letter,
        };
        let key = xkb::utf32_to_keysym(letter.into());
        return (key != Keysym::NoSymbol).then_some(key);
    }
    if let Some((_, key)) = NAMES.iter().find(|(known, _)| *known == name) {
        return Some(Keysym::new(*key));
    }
    let key = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS);
    (key != Keysym::NoSymbol).then_some(key)
}

/// What the compositor does by itself, without asking anybody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltIn {
    NextWindow,
    PreviousWindow,
    /// These are for the active window.
    CloseWindow,
    WindowMenu,
    /// Maximizes it.
    WindowUp,
    /// Takes it back if it is maximized or on a half, and minimizes it otherwise.
    WindowDown,
    /// Puts it onto this half of its display, or back if it has the other one.
    WindowHalf(Half),
    /// Moves it to the display on this side.
    WindowTo(Side),
    /// Minimizes all windows, or brings them back.
    ShowDesktop,
    /// Shows all windows in the box of `Alt+Tab`, which stays until one is chosen. Again, and it closes.
    Windows,
    /// As a tap on `Super`.
    MainMenu,
    /// Goes on to the next of several keyboard layouts.
    NextLayout,
    /// Text consoles, on real displays.
    Console(i32),
    /// `Esc` while a window is moved or resized.
    PutBack,
}

/// What a key press leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    /// The `id` of a shortcut that was set from outside.
    Set(String),
    BuiltIn(BuiltIn),
}

#[derive(Debug, Clone)]
pub struct Shortcuts {
    set: Vec<(Combo, String)>,
    built_in: Vec<(Combo, BuiltIn)>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        use BuiltIn::*;
        // Smithay has no name for this one.
        const APP_SELECT: u32 = 0x1008_1244;
        use keysyms::{
            KEY_Down, KEY_F4, KEY_Left, KEY_Right, KEY_Tab, KEY_Up, KEY_XF86LaunchA,
            KEY_XF86LaunchB, KEY_XF86TaskPane, KEY_d, KEY_space,
        };
        let combo = |ctrl, alt, shift, logo, key| Combo {
            held: Held {
                ctrl,
                alt,
                shift,
                logo,
            },
            key: Keysym::new(key),
        };
        let plain = |key| combo(false, false, false, false, key);
        let super_shift = |key| combo(false, false, true, true, key);
        Shortcuts {
            set: Vec::new(),
            built_in: vec![
                (combo(false, true, false, false, KEY_Tab), NextWindow),
                (combo(false, true, true, false, KEY_Tab), PreviousWindow),
                (combo(false, false, false, true, KEY_Tab), NextWindow),
                (combo(false, false, true, true, KEY_Tab), PreviousWindow),
                (combo(false, true, false, false, KEY_F4), CloseWindow),
                (combo(false, true, false, false, KEY_space), WindowMenu),
                (combo(false, false, false, true, KEY_Up), WindowUp),
                (combo(false, false, false, true, KEY_Down), WindowDown),
                (
                    combo(false, false, false, true, KEY_Left),
                    WindowHalf(Half::Left),
                ),
                (
                    combo(false, false, false, true, KEY_Right),
                    WindowHalf(Half::Right),
                ),
                (super_shift(KEY_Left), WindowTo(Side::Left)),
                (super_shift(KEY_Right), WindowTo(Side::Right)),
                (super_shift(KEY_Up), WindowTo(Side::Up)),
                (super_shift(KEY_Down), WindowTo(Side::Down)),
                (combo(false, false, false, true, KEY_d), ShowDesktop),
                // Keys with a picture. The kernel calls them `KEY_SCALE`, `KEY_APPSELECT`, `KEY_CYCLEWINDOWS` and
                // `KEY_ALL_APPLICATIONS`.
                (plain(KEY_XF86LaunchA), Windows),
                (plain(APP_SELECT), Windows),
                (plain(KEY_XF86TaskPane), NextWindow),
                (plain(KEY_XF86LaunchB), MainMenu),
            ],
        }
    }
}

impl Shortcuts {
    /// Replaces the whole table with pairs of an `id` and its keys. The first of two with the same keys wins. Returns what is
    /// wrong with the ones that can't work. All others do.
    pub fn set(&mut self, list: impl IntoIterator<Item = (String, String)>) -> Vec<String> {
        self.set.clear();
        let mut problems = Vec::new();
        for (id, keys) in list {
            match Combo::parse(&keys) {
                Ok(combo) => self.set.push((combo, id)),
                Err(problem) => problems.push(problem),
            }
        }
        problems
    }

    /// Whether `Super+Space` goes on to the next layout.
    pub fn set_next_layout(&mut self, on: bool) {
        let keys = Combo {
            held: Held {
                logo: true,
                ..Held::default()
            },
            key: Keysym::space,
        };
        self.built_in
            .retain(|(_, what)| *what != BuiltIn::NextLayout);
        if on {
            self.built_in.push((keys, BuiltIn::NextLayout));
        }
    }

    /// The first of these ways to read a key press that means something. The owner's table comes before what is built in.
    pub fn find(&self, ways: &[Combo]) -> Option<Match> {
        ways.iter()
            .find_map(|way| {
                let (_, id) = self.set.iter().find(|(combo, _)| combo == way)?;
                Some(Match::Set(id.clone()))
            })
            .or_else(|| {
                ways.iter().find_map(|way| {
                    let (_, built_in) = self.built_in.iter().find(|(combo, _)| combo == way)?;
                    Some(Match::BuiltIn(*built_in))
                })
            })
    }
}

/// Notices when `Super` is pressed and released and nothing else happens in between.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tap {
    armed: bool,
}

impl Tap {
    /// A key goes down. `alone` says that no other one is held.
    pub fn pressed(&mut self, key: Keysym, alone: bool) {
        self.armed = alone && is_super(key);
    }

    /// A key goes up. Returns whether that completes a tap.
    pub fn released(&mut self, key: Keysym) -> bool {
        std::mem::take(&mut self.armed) && is_super(key)
    }

    /// Something else happened: a click, scrolling, a touch.
    pub fn spoil(&mut self) {
        self.armed = false;
    }
}

/// Notices when `Ctrl` is pressed and released twice and nothing else happens in between.
#[derive(Debug, Clone, Copy, Default)]
pub struct Twice {
    /// When `Ctrl` went down for the tap before this one.
    before: Option<InputTime>,
    /// When it went down, while it is held.
    down: Option<InputTime>,
}

impl Twice {
    /// How many milliseconds may lie between the first press and the last release.
    const WITHIN: u32 = 600;

    pub fn pressed(&mut self, key: Keysym, alone: bool, time: InputTime) {
        match alone && is_ctrl(key) {
            true => self.down = Some(time),
            false => self.spoil(),
        }
    }

    /// Returns whether that was the second time.
    pub fn released(&mut self, key: Keysym, time: InputTime) -> bool {
        let Some(down) = self.down.take().filter(|_| is_ctrl(key)) else {
            self.spoil();
            return false;
        };
        let soon = |before: InputTime| time.millis().wrapping_sub(before.millis()) <= Self::WITHIN;
        let twice = self.before.take().is_some_and(soon);
        // The third time is the first one again.
        self.before = (!twice).then_some(down);
        twice
    }

    /// Something else happened: another key, a click, scrolling, a touch.
    pub fn spoil(&mut self) {
        *self = Twice::default();
    }
}

fn is_ctrl(key: Keysym) -> bool {
    matches!(key.raw(), keysyms::KEY_Control_L | keysyms::KEY_Control_R)
}

/// Notices when two keys such as Ctrl and Shift are pressed together and let go, and nothing else happens in between. So all that
/// has them in it, such as `Alt+Shift+Tab` and `Ctrl+Shift+T`, stays what it is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pair {
    /// The key that went down while no other was held, if it is one of the two.
    first: Option<Keysym>,
    /// The other one followed, and nothing else.
    both: bool,
}

impl Pair {
    /// A key goes down, by what it is without Shift. `held` says how many are, with this one.
    pub fn pressed(&mut self, wanted: NextLayout, key: Keysym, held: usize) {
        let ours = is_of_pair(wanted, key);
        if held == 1 {
            *self = Pair {
                first: ours.then_some(key),
                both: false,
            };
            return;
        }
        // Both keys with Shift on them aren't a pair.
        let first = self.first.take().filter(|_| ours && held == 2);
        self.both = first.is_some_and(|first| is_shift(first) != is_shift(key));
    }

    /// A key goes up. Returns whether that was all.
    pub fn released(&mut self) -> bool {
        std::mem::take(self).both
    }

    /// Something else happened: a click, scrolling, a touch.
    pub fn spoil(&mut self) {
        *self = Pair::default();
    }
}

fn is_shift(key: Keysym) -> bool {
    matches!(key.raw(), keysyms::KEY_Shift_L | keysyms::KEY_Shift_R)
}

fn is_of_pair(wanted: NextLayout, key: Keysym) -> bool {
    let shift = is_shift(key);
    match wanted {
        // The right one writes letters on many keyboards.
        NextLayout::LeftAltShift => shift || key.raw() == keysyms::KEY_Alt_L,
        NextLayout::CtrlShift => shift || is_ctrl(key),
        _ => false,
    }
}

fn is_super(key: Keysym) -> bool {
    matches!(key.raw(), keysyms::KEY_Super_L | keysyms::KEY_Super_R)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUPER: Held = Held {
        ctrl: false,
        alt: false,
        shift: false,
        logo: true,
    };

    fn way(held: Held, key: char) -> Combo {
        Combo {
            held,
            key: xkb::utf32_to_keysym(key.into()),
        }
    }

    #[test]
    fn the_forms_of_the_profile_are_understood() {
        for (text, key) in [
            ("Super+B", keysyms::KEY_b),
            ("Super+Return", keysyms::KEY_Return),
            ("Ctrl+Plus", keysyms::KEY_plus),
            ("Super+,", keysyms::KEY_comma),
            ("Super+Ö", keysyms::KEY_odiaeresis),
            ("Super+ß", keysyms::KEY_ssharp),
            ("F24", keysyms::KEY_F24),
            ("Ctrl+Alt+Delete", keysyms::KEY_Delete),
            ("Super+PageUp", keysyms::KEY_Page_Up),
            ("XF86AudioMute", keysyms::KEY_XF86AudioMute),
        ] {
            assert_eq!(Combo::parse(text).unwrap().key.raw(), key, "{text}");
        }
        assert_eq!(
            Combo::parse("Ctrl+Alt+Shift+Super+X").unwrap().held,
            Held {
                ctrl: true,
                alt: true,
                shift: true,
                logo: true
            }
        );
    }

    #[test]
    fn what_cannot_work_is_named_and_the_rest_does() {
        let mut shortcuts = Shortcuts::default();
        let list = ["Super+B", "Super+Nonsense", "Super", "A+B", "Super+C"]
            .map(|keys| (keys.to_owned(), keys.to_owned()));
        let problems = shortcuts.set(list);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].contains("Nonsense"));
        assert!(problems[1].contains("besides"));
        assert!(problems[2].contains("more than one key"));
        assert_eq!(
            shortcuts.find(&[way(SUPER, 'c')]),
            Some(Match::Set("Super+C".into()))
        );
    }

    #[test]
    fn modifiers_have_to_match_exactly() {
        let mut shortcuts = Shortcuts::default();
        shortcuts.set([("open".to_owned(), "Super+B".to_owned())]);
        let more = Held {
            shift: true,
            ..SUPER
        };
        assert_eq!(shortcuts.find(&[way(more, 'b')]), None);
        assert_eq!(shortcuts.find(&[way(Held::default(), 'b')]), None);
        assert!(shortcuts.find(&[way(SUPER, 'b')]).is_some());
    }

    #[test]
    fn two_keys_alone_change_the_layout_and_with_a_third_they_dont() {
        let wanted = NextLayout::LeftAltShift;
        let mut pair = Pair::default();
        for (first, second) in [
            (Keysym::Alt_L, Keysym::Shift_L),
            (Keysym::Shift_R, Keysym::Alt_L),
        ] {
            pair.pressed(wanted, first, 1);
            pair.pressed(wanted, second, 2);
            assert!(pair.released());
            // The other one comes up, too.
            assert!(!pair.released());
        }
        // Alt+Shift+Tab, and Alt+Tab with Shift on the way back.
        pair.pressed(wanted, Keysym::Alt_L, 1);
        pair.pressed(wanted, Keysym::Shift_L, 2);
        pair.pressed(wanted, Keysym::Tab, 3);
        assert!(!pair.released() && !pair.released());
        pair.pressed(wanted, Keysym::Alt_L, 1);
        pair.pressed(wanted, Keysym::Tab, 2);
        assert!(!pair.released());
        pair.pressed(wanted, Keysym::Shift_L, 2);
        assert!(!pair.released());
        // Both Shift keys.
        pair.pressed(wanted, Keysym::Shift_L, 1);
        pair.pressed(wanted, Keysym::Shift_R, 2);
        assert!(!pair.released());
        // One of them alone, a click in between, and the key for a third letter.
        pair.pressed(wanted, Keysym::Shift_L, 1);
        assert!(!pair.released());
        pair.pressed(wanted, Keysym::Alt_L, 1);
        pair.pressed(wanted, Keysym::Shift_L, 2);
        pair.spoil();
        assert!(!pair.released());
        pair.pressed(wanted, Keysym::Alt_R, 1);
        pair.pressed(wanted, Keysym::Shift_L, 2);
        assert!(!pair.released());
        pair.pressed(NextLayout::CtrlShift, Keysym::Control_R, 1);
        pair.pressed(NextLayout::CtrlShift, Keysym::Shift_L, 2);
        assert!(pair.released());
    }

    #[test]
    fn the_owner_comes_before_what_is_built_in() {
        let mut shortcuts = Shortcuts::default();
        let tab = Combo {
            held: SUPER,
            key: Keysym::Tab,
        };
        assert_eq!(
            shortcuts.find(&[tab]),
            Some(Match::BuiltIn(BuiltIn::NextWindow))
        );
        shortcuts.set([("mine".to_owned(), "Super+Tab".to_owned())]);
        assert_eq!(shortcuts.find(&[tab]), Some(Match::Set("mine".into())));
        shortcuts.set([]);
        assert_eq!(
            shortcuts.find(&[tab]),
            Some(Match::BuiltIn(BuiltIn::NextWindow)),
            "an empty table takes everything back"
        );
    }

    #[test]
    fn only_super_alone_is_a_tap() {
        let mut tap = Tap::default();
        tap.pressed(Keysym::Super_L, true);
        assert!(tap.released(Keysym::Super_L));
        assert!(!tap.released(Keysym::Super_L), "once");

        tap.pressed(Keysym::Super_L, true);
        tap.pressed(Keysym::b, false);
        assert!(!tap.released(Keysym::b));
        assert!(!tap.released(Keysym::Super_L));

        tap.pressed(Keysym::Super_L, true);
        tap.spoil();
        assert!(!tap.released(Keysym::Super_L));

        tap.pressed(Keysym::Super_L, false);
        assert!(!tap.released(Keysym::Super_L), "Ctrl was held");

        tap.pressed(Keysym::a, true);
        assert!(!tap.released(Keysym::a));
    }

    #[test]
    fn only_ctrl_alone_two_times_in_a_row_counts() {
        let (left, right) = (Keysym::Control_L, Keysym::Control_R);
        let time = InputTime::from_millis;
        let tap = |twice: &mut Twice, key, from: u32, to: u32| {
            twice.pressed(key, true, time(from));
            twice.released(key, time(to))
        };
        let mut twice = Twice::default();
        assert!(!tap(&mut twice, left, 1000, 1080));
        assert!(tap(&mut twice, right, 1250, 1350), "both keys are Ctrl");
        assert!(!tap(&mut twice, left, 1450, 1500), "the third time");
        assert!(tap(&mut twice, left, 1600, 1700), "the fourth time");

        let mut twice = Twice::default();
        assert!(!tap(&mut twice, left, 1000, 1080));
        assert!(!tap(&mut twice, left, 1700, 1780), "too late");
        assert!(tap(&mut twice, left, 1900, 1980), "but the first of two");

        // Held for long, and at the end of the clock.
        let mut twice = Twice::default();
        assert!(!tap(&mut twice, left, 1000, 5000));
        assert!(!tap(&mut twice, left, 5100, 5200));
        let mut twice = Twice::default();
        assert!(!tap(&mut twice, left, u32::MAX - 100, u32::MAX));
        assert!(tap(&mut twice, left, 100, 200));

        // Ctrl+C, a key between the two, another one that is held, and a click.
        let mut twice = Twice::default();
        assert!(!tap(&mut twice, left, 1000, 1050));
        twice.pressed(left, true, time(1100));
        twice.pressed(Keysym::c, false, time(1120));
        twice.released(Keysym::c, time(1140));
        assert!(!twice.released(left, time(1160)));
        assert!(!tap(&mut twice, left, 1200, 1250), "begins again");
        twice.pressed(Keysym::c, true, time(1260));
        twice.released(Keysym::c, time(1270));
        assert!(!tap(&mut twice, left, 1300, 1350));
        twice.pressed(left, false, time(1360));
        assert!(!twice.released(left, time(1370)));
        assert!(!tap(&mut twice, left, 1400, 1450));
        twice.spoil();
        assert!(!tap(&mut twice, left, 1500, 1550));
    }
}
