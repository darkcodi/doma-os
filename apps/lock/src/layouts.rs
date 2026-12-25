//! Keyboard layouts, by names people use.
//!
//! A password typed in the wrong layout looks like a wrong password, and the dots don't show why. So wherever a password is
//! typed and there is more than one layout, the one in use can be read and changed.

/// The layouts of the setting `system.keyboard`, such as `us,de` or `us(intl)`, and which one is in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layouts {
    names: Vec<String>,
    current: usize,
}

impl Default for Layouts {
    fn default() -> Self {
        Layouts::new("us")
    }
}

impl Layouts {
    pub fn new(setting: &str) -> Layouts {
        let mut names: Vec<String> = setting
            .split(',')
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(name)
            .collect();
        if names.is_empty() {
            names.push(name("us"));
        }
        Layouts { names, current: 0 }
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Whether there is anything to choose.
    pub fn several(&self) -> bool {
        self.names.len() > 1
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn current_name(&self) -> &str {
        &self.names[self.current]
    }

    /// The keyboard says which one is in use. A number that isn't in the list changes nothing.
    pub fn is_now(&mut self, index: usize) -> bool {
        let new = index < self.names.len() && index != self.current;
        if new {
            self.current = index;
        }
        new
    }

    /// New ones from the profile. The one in use stays, if it is still there.
    pub fn replace(&mut self, setting: &str) {
        let mut new = Layouts::new(setting);
        if let Some(same) = new.names.iter().position(|n| n == self.current_name()) {
            new.current = same;
        }
        *self = new;
    }
}

/// `de` is German, `us(intl)` is English (US), intl.
fn name(code: &str) -> String {
    let (layout, variant) = match code.split_once('(') {
        Some((layout, rest)) => (layout, rest.trim_end_matches(')')),
        None => (code, ""),
    };
    let known = KNOWN
        .iter()
        .find(|(code, _)| *code == layout)
        .map(|(_, name)| (*name).to_owned());
    let name = known.unwrap_or_else(|| layout.to_uppercase());
    match variant {
        "" => name,
        _ => format!("{name}, {variant}"),
    }
}

/// The codes of `xkeyboard-config` that are typed on most. All others show their code.
const KNOWN: &[(&str, &str)] = &[
    ("ara", "Arabic"),
    ("at", "German (Austria)"),
    ("be", "Belgian"),
    ("bg", "Bulgarian"),
    ("br", "Portuguese (Brazil)"),
    ("ca", "French (Canada)"),
    ("ch", "German (Switzerland)"),
    ("cn", "Chinese"),
    ("cz", "Czech"),
    ("de", "German"),
    ("dk", "Danish"),
    ("ee", "Estonian"),
    ("es", "Spanish"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("gb", "English (UK)"),
    ("ge", "Georgian"),
    ("gr", "Greek"),
    ("hr", "Croatian"),
    ("hu", "Hungarian"),
    ("ie", "Irish"),
    ("il", "Hebrew"),
    ("in", "Indian"),
    ("ir", "Persian"),
    ("is", "Icelandic"),
    ("it", "Italian"),
    ("jp", "Japanese"),
    ("kr", "Korean"),
    ("latam", "Spanish (Latin America)"),
    ("lt", "Lithuanian"),
    ("lv", "Latvian"),
    ("nl", "Dutch"),
    ("no", "Norwegian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("rs", "Serbian"),
    ("ru", "Russian"),
    ("se", "Swedish"),
    ("si", "Slovenian"),
    ("sk", "Slovak"),
    ("tr", "Turkish"),
    ("ua", "Ukrainian"),
    ("us", "English (US)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_layout_offers_no_choice() {
        assert!(!Layouts::new("us").several());
        assert!(!Layouts::new("").several());
        assert_eq!(Layouts::new(" , ").current_name(), "English (US)");
    }

    #[test]
    fn names_are_names_and_not_codes() {
        let layouts = Layouts::new("us(intl), de,xyz");
        assert_eq!(layouts.names(), ["English (US), intl", "German", "XYZ"]);
    }

    #[test]
    fn a_layout_that_isnt_there_changes_nothing() {
        let mut layouts = Layouts::new("us,de");
        assert!(layouts.is_now(1));
        assert!(!layouts.is_now(1));
        assert!(!layouts.is_now(7));
        assert_eq!(layouts.current_name(), "German");
    }

    #[test]
    fn new_layouts_keep_the_one_in_use() {
        let mut layouts = Layouts::new("us,de");
        layouts.is_now(1);
        layouts.replace("fr,us,de");
        assert_eq!(layouts.current(), 2);
        layouts.replace("gr");
        assert_eq!(layouts.current_name(), "Greek");
    }
}
