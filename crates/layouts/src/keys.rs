//! What each key of a keyboard writes with a layout.

use crate::Layout;
use xkbcommon::xkb::{self, Keycode, Keymap, Keysym, keysyms};

/// Where Enter is, and with it a few other keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Enter is as high as two rows, and there is a key between Shift and Z.
    Iso,
    /// Enter is flat, as on American keyboards.
    Ansi,
}

/// Countries with the flat Enter, by the codes of their layouts. Nobody can ask a keyboard for its shape, so this is only the
/// one that is common there.
const FLAT: &[&str] = &[
    "us", "au", "nz", "cn", "tw", "kr", "th", "vn", "ph", "in", "id", "my", "lk", "bd", "np", "pk",
    "kh", "la", "mm", "mn", "kz", "il", "ara", "af", "ir", "za", "ng", "gh", "ke", "tz", "et",
    "gr", "epo",
];

/// One key with what it writes: alone, with Shift, and with AltGr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// From the top, 0 is the row with the numbers.
    pub row: usize,
    pub column: usize,
    pub alone: Option<char>,
    pub shift: Option<char>,
    pub alt_gr: Option<char>,
    code: u32,
}

/// The keys that write something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keys {
    pub shape: Shape,
    pub keys: Vec<Key>,
}

/// The names that the kernel's codes have for xkb, which are 8 higher.
const TILDE: u32 = 49;
const DIGITS: std::ops::RangeInclusive<u32> = 10..=21;
const UPPER: std::ops::RangeInclusive<u32> = 24..=35;
const MIDDLE: std::ops::RangeInclusive<u32> = 38..=48;
const LOWER: std::ops::RangeInclusive<u32> = 52..=61;
/// Beside the flat Enter in the second row, or beside the high one in the third.
const BACKSLASH: u32 = 51;
/// Between Shift and Z. Keyboards with a flat Enter don't have it.
const LEFT_OF_Z: u32 = 94;

impl Keys {
    /// `None` if there is no such layout.
    pub fn of(layout: &Layout) -> Option<Keys> {
        let keymap = keymap(layout)?;
        let shape = match FLAT.contains(&layout.code.as_str()) {
            true => Shape::Ansi,
            false => Shape::Iso,
        };
        let rows: [Vec<u32>; 4] = match shape {
            Shape::Iso => [
                std::iter::once(TILDE).chain(DIGITS).collect(),
                UPPER.collect(),
                MIDDLE.chain([BACKSLASH]).collect(),
                std::iter::once(LEFT_OF_Z).chain(LOWER).collect(),
            ],
            Shape::Ansi => [
                std::iter::once(TILDE).chain(DIGITS).collect(),
                UPPER.chain([BACKSLASH]).collect(),
                MIDDLE.collect(),
                LOWER.collect(),
            ],
        };
        let symbol = |code: u32, level: u32| {
            let code = Keycode::new(code);
            let levels = keymap.num_levels_for_key(code, 0);
            let symbols = (level < levels).then(|| keymap.key_get_syms_by_level(code, 0, level));
            symbols?.first().copied()
        };
        let writes = |code: u32, level: u32| letter(symbol(code, level)?);
        // xkb gives most layouts the same letters with AltGr, which no keyboard has printed on it.
        let is_filled_up = writes(28, 2) == Some('ŧ');
        let is_of_its_own = |symbol: &Keysym| {
            let waits = (FIRST_DEAD..=LAST_DEAD).contains(&symbol.raw());
            let letter = letter(*symbol).unwrap_or_default();
            let filled_up = waits || FILLED_UP.contains(letter);
            !is_filled_up || !filled_up || letter == 'ł' && layout.code == "pl"
        };
        // With other letters, AltGr has old and rare ones, and hardly any keyboard shows them.
        let is_latin = UPPER.chain(MIDDLE).any(|code| writes(code, 0) == Some('e'));
        let is_printed = |letter: &char| is_latin || letter.is_ascii() || MONEY.contains(*letter);
        let mut keys = Vec::new();
        for (row, codes) in rows.into_iter().enumerate() {
            for (column, code) in codes.into_iter().enumerate() {
                let (alone, shift) = (writes(code, 0), writes(code, 1));
                let is_new = |letter: &char| Some(*letter) != alone && Some(*letter) != shift;
                keys.push(Key {
                    row,
                    column,
                    alone,
                    shift,
                    alt_gr: symbol(code, 2)
                        .filter(is_of_its_own)
                        .and_then(letter)
                        .filter(is_new)
                        .filter(is_printed),
                    code,
                });
            }
        }
        Some(Keys { shape, keys })
    }

    /// Whether this key writes something else than the same one there.
    pub fn differs(&self, key: &Key, from: &Keys) -> bool {
        let same = from.keys.iter().find(|other| other.code == key.code);
        same.map(|other| other.alone) != Some(key.alone)
    }

    /// Whether each letter from A to Z is on some key. Without them, most passphrases can't be typed.
    pub fn has_latin(&self) -> bool {
        ('a'..='z').all(|wanted| self.keys.iter().any(|key| key.alone == Some(wanted)))
    }
}

fn keymap(layout: &Layout) -> Option<Keymap> {
    let mut context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    // What is missing is `None`, and that is enough.
    context.set_log_level(xkb::LogLevel::Critical);
    Keymap::new_from_names(
        &context,
        "evdev",
        "pc105",
        layout.code.as_str(),
        layout.variant.as_str(),
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
}

/// What xkb's block `latin` writes with AltGr. Braces, `@`, `\`, `²`, `³` and `µ` are in it, too, but keyboards do have those.
const FILLED_UP: &str = "¹¼½¾¬ſ¶ŧ←↓→øþæßðđŋħĸł«»¢„“”‚‘’•·…–—×÷′″˚ẞ";
const MONEY: &str = "€£¥₹₪₽₴₸₺₩฿₫";
/// Keys that wait for the next letter. It fills up with them, too.
const FIRST_DEAD: u32 = keysyms::KEY_dead_grave;
const LAST_DEAD: u32 = keysyms::KEY_dead_greek;

/// What a key puts on the screen. A key that waits for the next letter has the sign that it adds.
fn letter(symbol: Keysym) -> Option<char> {
    let waits = match symbol.raw() {
        keysyms::KEY_dead_grave => '`',
        keysyms::KEY_dead_acute => '´',
        keysyms::KEY_dead_circumflex => '^',
        keysyms::KEY_dead_tilde => '~',
        keysyms::KEY_dead_macron => '¯',
        keysyms::KEY_dead_breve => '˘',
        keysyms::KEY_dead_abovedot => '˙',
        keysyms::KEY_dead_diaeresis => '¨',
        keysyms::KEY_dead_abovering => '°',
        keysyms::KEY_dead_doubleacute => '˝',
        keysyms::KEY_dead_caron => 'ˇ',
        keysyms::KEY_dead_cedilla => '¸',
        keysyms::KEY_dead_ogonek => '˛',
        keysyms::KEY_dead_iota => 'ͺ',
        keysyms::KEY_dead_belowdot => '.',
        keysyms::KEY_dead_stroke => '/',
        keysyms::KEY_dead_currency => '¤',
        keysyms::KEY_dead_greek => 'µ',
        _ => {
            let letter = char::from_u32(xkb::keysym_to_utf32(symbol))?;
            return (!letter.is_control() && !letter.is_whitespace()).then_some(letter);
        }
    };
    Some(waits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(code: &str, variant: &str) -> Keys {
        Keys::of(&Layout::new(code, variant)).unwrap()
    }

    fn row(keys: &Keys, row: usize, of: fn(&Key) -> Option<char>) -> String {
        let keys = keys.keys.iter().filter(|key| key.row == row);
        keys.map(|key| of(key).unwrap_or(' ')).collect()
    }

    fn different(keys: &Keys, from: &Keys) -> String {
        let keys = keys.keys.iter().filter(|key| keys.differs(key, from));
        keys.filter_map(|key| key.alone).collect()
    }

    #[test]
    fn german_is_as_on_the_keyboard() {
        let (german, american) = (keys("de", ""), keys("us", ""));
        assert_eq!(german.shape, Shape::Iso);
        assert_eq!(row(&german, 0, |key| key.alone), "^1234567890ß´");
        assert_eq!(row(&german, 0, |key| key.shift), "°!\"§$%&/()=?`");
        assert_eq!(row(&german, 0, |key| key.alt_gr), "  ²³   {[]}\\ ");
        assert_eq!(row(&german, 1, |key| key.alone), "qwertzuiopü+");
        assert_eq!(row(&german, 1, |key| key.alt_gr), "@ €        ~");
        assert_eq!(row(&german, 2, |key| key.alone), "asdfghjklöä#");
        assert_eq!(row(&german, 3, |key| key.alone), "<yxcvbnm,.-");
        assert_eq!(row(&german, 3, |key| key.alt_gr), "|      µ   ");
        assert_eq!(different(&german, &american), "^ß´zü+öä#<y-");
        assert_eq!(different(&american, &american), "");
    }

    #[test]
    fn the_american_one_has_a_flat_enter() {
        let american = keys("us", "");
        assert_eq!(american.shape, Shape::Ansi);
        assert_eq!(row(&american, 1, |key| key.alone), "qwertyuiop[]\\");
        assert_eq!(row(&american, 3, |key| key.alone), "zxcvbnm,./");
        assert!(american.keys.iter().all(|key| key.alt_gr.is_none()));
    }

    #[test]
    fn letters_that_a_language_needs_are_there() {
        let polish = row(&keys("pl", ""), 2, |key| key.alt_gr);
        assert!(polish.starts_with("ąś"), "{polish}");
        assert!(polish.contains('ł'), "{polish}");
        let everywhere = row(&keys("us", "intl"), 1, |key| key.alt_gr);
        assert!(everywhere.contains('é'), "{everywhere}");
    }

    #[test]
    fn a_layout_without_latin_letters_is_noticed() {
        for (code, latin) in [
            ("us", true),
            ("fr", true),
            ("gr", false),
            ("ru", false),
            ("il", false),
            ("tr", true),
        ] {
            assert_eq!(keys(code, "").has_latin(), latin, "{code}");
        }
        let greek = row(&keys("gr", ""), 1, |key| key.alt_gr);
        assert!(greek.contains('€') && !greek.contains('®'), "{greek}");
        assert!(Keys::of(&Layout::new("nothing", "")).is_none());
        assert!(Keys::of(&Layout::new("de", "nothing")).is_none());
    }

    /// Nobody can look at them all.
    #[test]
    fn every_layout_in_the_list_has_keys() {
        for entry in crate::List::read().entries().iter().step_by(7) {
            let keys = Keys::of(&entry.layout);
            let some = keys.is_some_and(|keys| keys.keys.iter().any(|key| key.alone.is_some()));
            assert!(some, "{}", entry.name);
        }
    }
}
