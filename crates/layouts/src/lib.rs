//! Keyboard layouts: which ones there are, what they are called, and what their keys write.
//!
//! Everything comes from xkeyboard-config, which libxkbcommon finds by itself, so nothing is offered that the keyboard doesn't
//! have. [`Layout`] is one of them as a profile writes it. [`List`] has all of them with their names, and finds one by a
//! language or a country. [`Keys`] is what each key writes, and [`picture`] draws that. [`Chooser`] is all of it together, for
//! Control Panel and for the installer.

mod chooser;
mod countries;
mod keys;
mod list;
mod picture;

pub use chooser::Chooser;
pub use keys::{Key, Keys};
pub use list::{Entry, List};
pub use picture::{badge, badge_sized, picture};

use std::fmt;

/// One layout, as a profile writes it: `de`, or `us(intl)` with a variant.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Layout {
    pub code: String,
    /// Empty for the ordinary one.
    pub variant: String,
}

impl Layout {
    pub fn new(code: impl Into<String>, variant: impl Into<String>) -> Layout {
        Layout {
            code: code.into(),
            variant: variant.into(),
        }
    }

    /// Takes the text of a profile apart: `us(intl),de`. What isn't written like that is left out.
    pub fn read_all(text: &str) -> Vec<Layout> {
        let one = |text: &str| {
            let (code, variant) = match text.split_once('(') {
                Some((code, rest)) => (code, rest.strip_suffix(')')?),
                None => (text, ""),
            };
            let plain = |part: &str| {
                part.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
            };
            (!code.is_empty() && plain(code) && plain(variant)).then(|| Layout::new(code, variant))
        };
        text.split(',').map(str::trim).filter_map(one).collect()
    }

    /// The text for a profile.
    pub fn write_all(layouts: &[Layout]) -> String {
        let written: Vec<String> = layouts.iter().map(Layout::to_string).collect();
        written.join(",")
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.variant.is_empty() {
            true => f.write_str(&self.code),
            false => write!(f, "{}({})", self.code, self.variant),
        }
    }
}

/// Languages that aren't shortened to their first two letters.
const SHORT: &[(&str, &str)] = &[
    ("Bosnian", "BS"),
    ("Chinese", "ZH"),
    ("Croatian", "HR"),
    ("Czech", "CS"),
    ("Dutch", "NL"),
    ("Estonian", "ET"),
    ("Georgian", "KA"),
    ("German", "DE"),
    ("Greek", "EL"),
    ("Icelandic", "IS"),
    ("Irish", "GA"),
    ("Kazakh", "KK"),
    ("Latvian", "LV"),
    ("Lithuanian", "LT"),
    ("Macedonian", "MK"),
    ("Maltese", "MT"),
    ("Polish", "PL"),
    ("Portuguese", "PT"),
    ("Serbian", "SR"),
    ("Slovak", "SK"),
    ("Slovenian", "SL"),
    ("Spanish", "ES"),
    ("Swedish", "SV"),
    ("Turkish", "TR"),
];

/// The language of a layout in two letters, such as `EN` for `English (US)`.
pub fn short(name: &str) -> String {
    let language = name.split([' ', '(', ',']).next().unwrap_or_default();
    let known = SHORT.iter().find(|(own, _)| *own == language);
    known.map_or_else(
        || language.chars().take(2).collect::<String>().to_uppercase(),
        |(_, short)| (*short).to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_is_read_and_written() {
        let all = Layout::read_all("us(intl), de,,x!,fr(oss");
        assert_eq!(all, [Layout::new("us", "intl"), Layout::new("de", "")]);
        assert_eq!(Layout::write_all(&all), "us(intl),de");
        assert_eq!(Layout::read_all(""), []);
    }

    #[test]
    fn the_sign_says_the_language() {
        for (name, sign) in [
            ("English (US)", "EN"),
            ("German", "DE"),
            ("German (no dead keys)", "DE"),
            ("Spanish (Latin American)", "ES"),
            ("French", "FR"),
            ("", ""),
        ] {
            assert_eq!(short(name), sign);
        }
    }
}
