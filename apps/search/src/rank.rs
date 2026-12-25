//! How well a name fits what was typed, and what comes first.
//!
//! The obvious comes first: an app before a file, and a name that begins with the text before one that only contains it.
//! What the owner chose before moves up, see [`crate::learn`].

use std::ops::Range;

/// Longer names than this fit nowhere, and nobody types that much.
const LONGEST: usize = 512;

/// How a name fits, the best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fit {
    /// It is the name.
    Exact,
    /// It is the name of a file without its ending.
    Stem,
    /// The name begins with it.
    Start,
    /// Every word of it begins a word of the name.
    Words,
    /// Some of its words are in the name, and the others say where it is: `projects blue` finds blueprints in Projects.
    Place,
    /// `vsc` for Visual Studio Code.
    Initials,
    /// Another word for the same thing: `monitor` for Displays.
    Alias,
    /// Somewhere inside a word.
    Inside,
    /// One slip of the finger away.
    Near,
}

impl Fit {
    pub fn points(self) -> i32 {
        match self {
            Fit::Exact => 400,
            Fit::Stem => 200,
            Fit::Start => 100,
            Fit::Words => 0,
            Fit::Place => -40,
            Fit::Initials => -100,
            Fit::Alias => -150,
            Fit::Inside => -350,
            Fit::Near => -550,
        }
    }
}

/// What was typed, made ready to be compared with many names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    /// All of it: folded, trimmed, with single spaces.
    text: Vec<char>,
    words: Vec<Vec<char>>,
}

impl Query {
    pub fn new(typed: &str) -> Query {
        let words: Vec<Vec<char>> = typed
            .split_whitespace()
            .map(|w| w.chars().map(fold).collect())
            .collect();
        Query {
            text: words.join(&' ').into_iter().take(LONGEST).collect(),
            words,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The form in which choices are remembered.
    pub fn folded(&self) -> String {
        self.text.iter().collect()
    }

    /// Whether a name fits. `place` is where the thing is, such as the folder or the page.
    pub fn fit(&self, name: &str, place: &str) -> Option<Fit> {
        let mut scratch = Scratch::default();
        self.fit_with(&mut scratch, name, || place.into())
    }

    /// Like [`fit`](Query::fit), for very many names: it reuses its memory, and asks for the place only if it matters.
    pub fn fit_with(
        &self,
        scratch: &mut Scratch,
        name: &str,
        place: impl FnOnce() -> String,
    ) -> Option<Fit> {
        if self.is_empty() || !scratch.set(name) {
            return None;
        }
        let name = &scratch.name;
        if name.starts_with(&self.text) {
            if name.len() == self.text.len() {
                return Some(Fit::Exact);
            }
            // `budget` is budget.ods. The ending has no spaces, or it would be part of a sentence.
            let rest = &name[self.text.len()..];
            if rest[0] == '.' && rest.len() <= 6 && rest[1..].iter().all(|c| c.is_alphanumeric()) {
                return Some(Fit::Stem);
            }
            return Some(Fit::Start);
        }
        let in_name = |word: &Vec<char>| {
            scratch
                .starts
                .iter()
                .any(|at| name[*at..].starts_with(word))
        };
        let found = self.words.iter().filter(|word| in_name(word)).count();
        if found == self.words.len() {
            return Some(Fit::Words);
        }
        if found > 0 {
            let mut place_of = Scratch::default();
            if place_of.set(&place()) {
                let in_place = |word: &Vec<char>| {
                    let starts = &mut place_of.starts.iter();
                    starts.any(|at| place_of.name[*at..].starts_with(word))
                };
                if self.words.iter().all(|w| in_name(w) || in_place(w)) {
                    return Some(Fit::Place);
                }
            }
        }
        if let [word] = &self.words[..] {
            if (2..=scratch.starts.len()).contains(&word.len())
                && word
                    .iter()
                    .zip(&scratch.starts)
                    .all(|(c, at)| *c == name[*at])
            {
                return Some(Fit::Initials);
            }
            // Two letters are inside of nearly everything.
            if word.len() >= 3 && name.windows(word.len()).any(|part| part == &word[..]) {
                return Some(Fit::Inside);
            }
        }
        None
    }

    /// Rules out most names without taking them apart. `true` promises nothing.
    pub fn may_fit(&self, name: &str) -> bool {
        match (&self.words[..], self.text.first()) {
            // Without its first letter, a single word is nowhere in the name.
            ([_], Some(first)) if first.is_ascii() && name.is_ascii() => {
                let first = *first as u8;
                name.bytes().any(|b| b.to_ascii_lowercase() == first)
            }
            _ => true,
        }
    }

    /// Whether another word for the thing begins with the text. With two letters, too many of them would.
    pub fn fits_alias(&self, aliases: &[impl AsRef<str>]) -> bool {
        self.text.len() >= 3
            && aliases.iter().any(|alias| {
                matches!(
                    self.fit(alias.as_ref(), ""),
                    Some(Fit::Exact | Fit::Stem | Fit::Start | Fit::Words)
                )
            })
    }

    /// Whether it is the beginning of the name with one wrong, missing, additional or swapped letter.
    ///
    /// Only for short lists of well-known names. Among thousands of files, something is always near.
    pub fn is_near(&self, name: &str) -> bool {
        if self.text.len() < 4 {
            return false;
        }
        let typed: String = self.text.iter().collect();
        let name: Vec<char> = name.chars().map(fold).collect();
        let len = self.text.len();
        (len - 1..=len + 1)
            .filter(|end| *end <= name.len())
            .map(|end| &name[..end])
            // A wrong letter at the end is no slip yet. It is the beginning of something else.
            .filter(|start| {
                let (a, b) = (&self.text[len - 2..], &start[start.len() - 2..]);
                a[1] == b[1] || (a[0] == b[1] && a[1] == b[0])
            })
            .any(|start| {
                let start: String = start.iter().collect();
                strsim::osa_distance(&typed, &start) <= 1
            })
    }

    /// The parts of a name to stress, as places in its text.
    pub fn marks(&self, name: &str) -> Vec<Range<usize>> {
        let mut scratch = Scratch::default();
        if self.is_empty() || !scratch.set(name) {
            return Vec::new();
        }
        // One folded letter stands for one letter of the name.
        let bytes: Vec<usize> = name
            .char_indices()
            .map(|(at, _)| at)
            .chain([name.len()])
            .collect();
        let range = |at: usize, len: usize| bytes[at]..bytes[at + len];
        let folded = &scratch.name;
        if folded.starts_with(&self.text) {
            return vec![range(0, self.text.len())];
        }
        let mut marks: Vec<Range<usize>> = Vec::new();
        for word in &self.words {
            let starts = scratch.starts.iter().copied();
            if let Some(at) = starts.clone().find(|at| folded[*at..].starts_with(word)) {
                marks.push(range(at, word.len()));
            }
        }
        if marks.is_empty()
            && let [word] = &self.words[..]
        {
            if self.fit(name, "") == Some(Fit::Initials) {
                marks.extend(
                    scratch
                        .starts
                        .iter()
                        .take(word.len())
                        .map(|at| range(*at, 1)),
                );
            } else if let Some(at) = folded
                .windows(word.len())
                .position(|part| part == &word[..])
            {
                marks.push(range(at, word.len()));
            }
        }
        marks.sort_by_key(|m| m.start);
        let mut joined: Vec<Range<usize>> = Vec::new();
        for mark in marks {
            match joined.last_mut() {
                Some(last) if mark.start <= last.end => last.end = last.end.max(mark.end),
                _ => joined.push(mark),
            }
        }
        joined
    }
}

/// A name taken apart, in memory that is used again for the next one.
#[derive(Debug, Default)]
pub struct Scratch {
    name: Vec<char>,
    /// Where its words begin.
    starts: Vec<usize>,
}

impl Scratch {
    fn set(&mut self, name: &str) -> bool {
        self.name.clear();
        self.starts.clear();
        if name.len() > LONGEST {
            return false;
        }
        let mut before = ' ';
        for c in name.chars() {
            if begins_word(before, c) {
                self.starts.push(self.name.len());
            }
            self.name.push(fold(c));
            before = c;
        }
        true
    }
}

/// `studio-notes.txt` has three words, and so have `StudioNotes2` and `notes_2026 b`.
fn begins_word(before: char, c: char) -> bool {
    if !c.is_alphanumeric() {
        return false;
    }
    !before.is_alphanumeric()
        || (c.is_uppercase() && before.is_lowercase())
        || c.is_numeric() != before.is_numeric()
}

/// Lower case and without accents, one letter for one letter, so that `uber` finds Über.
pub fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut lower = c.to_lowercase();
    // A few letters become two in lower case, such as İ. The first one is the letter itself.
    let c = lower.next().unwrap_or(c);
    const PLAIN: &[(&str, char)] = &[
        ("àáâãäåāăąǎ", 'a'),
        ("çćĉċč", 'c'),
        ("ďđð", 'd'),
        ("èéêëēĕėęě", 'e'),
        ("ĝğġģ", 'g'),
        ("ĥħ", 'h'),
        ("ìíîïĩīĭįı", 'i'),
        ("ĵ", 'j'),
        ("ķ", 'k'),
        ("ĺļľŀł", 'l'),
        ("ñńņňŋ", 'n'),
        ("òóôõöøōŏőǒ", 'o'),
        ("ŕŗř", 'r'),
        ("śŝşšșß", 's'),
        ("ţťŧț", 't'),
        ("ùúûüũūŭůűųǔ", 'u'),
        ("ŵ", 'w'),
        ("ýÿŷ", 'y'),
        ("źżž", 'z'),
        ("’‘", '\''),
        ("\u{a0}\u{202f}", ' '),
    ];
    PLAIN
        .iter()
        .find(|(letters, _)| letters.contains(c))
        .map_or(c, |(_, plain)| *plain)
}

/// What kind of thing was found. The order decides between things that fit equally well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Sum,
    App,
    Window,
    Setting,
    Folder,
    File,
    Command,
    /// An app that isn't installed.
    Offer,
}

impl Kind {
    pub fn points(self) -> i32 {
        match self {
            Kind::Sum => 5000,
            Kind::App => 900,
            Kind::Window => 800,
            Kind::Setting => 700,
            Kind::Folder | Kind::File => 600,
            Kind::Command => 500,
            Kind::Offer => 300,
        }
    }

    /// The word at the right end of the row.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Sum => "Copy",
            Kind::App => "App",
            Kind::Window => "Open window",
            Kind::Setting => "Setting",
            Kind::Folder => "Folder",
            Kind::File => "File",
            Kind::Command => "Command",
            Kind::Offer => "In Software",
        }
    }
}

/// The points of a file or folder that is this many folders below the home folder.
pub fn file_points(fit: Fit, depth: usize, name: &str) -> i32 {
    // What is close to home is more likely meant than what is buried somewhere.
    let buried = 4 * depth.min(10) as i32;
    let hidden = if name.starts_with('.') { 60 } else { 0 };
    Kind::File.points() + fit.points() - buried - hidden
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(typed: &str, name: &str) -> Option<Fit> {
        Query::new(typed).fit(name, "")
    }

    fn marked(typed: &str, name: &str) -> String {
        let mut text = name.to_string();
        for mark in Query::new(typed).marks(name).into_iter().rev() {
            text.insert(mark.end, ']');
            text.insert(mark.start, '[');
        }
        text
    }

    #[test]
    fn a_name_fits_in_several_ways() {
        assert_eq!(fit("blender", "Blender"), Some(Fit::Exact));
        assert_eq!(fit("bl", "Blender"), Some(Fit::Start));
        assert_eq!(fit("bl", "robot.blend"), Some(Fit::Words));
        assert_eq!(fit("budget", "budget.ods"), Some(Fit::Stem));
        assert_eq!(fit("night li", "Night light"), Some(Fit::Start));
        assert_eq!(fit("li ni", "Night light"), Some(Fit::Words));
        assert_eq!(fit("vsc", "Visual Studio Code"), Some(Fit::Initials));
        assert_eq!(fit("office", "LibreOffice"), Some(Fit::Words));
        assert_eq!(fit("ender", "Blender"), Some(Fit::Inside));
        assert_eq!(fit("en", "Blender"), None);
        assert_eq!(fit("114", "invoice-114.pdf"), Some(Fit::Words));
        assert_eq!(fit("2041", "IMG2041.jpg"), Some(Fit::Words));
        assert_eq!(fit("blend mode", "Blender"), None);
        assert_eq!(fit("", "Blender"), None);
        assert_eq!(fit("  ", "Blender"), None);
        assert_eq!(fit("bl", ""), None);
    }

    #[test]
    fn a_word_can_say_where_it_is() {
        let query = Query::new("projects blue");
        assert_eq!(query.fit("blueprints", "Projects"), Some(Fit::Place));
        assert_eq!(query.fit("blueprints", "Documents"), None);
        assert_eq!(query.fit("shopping.txt", "Projects/blue"), None);
    }

    #[test]
    fn accents_and_case_make_no_difference() {
        assert_eq!(fit("uber", "Über uns.txt"), Some(Fit::Start));
        assert_eq!(fit("ÜBER", "Uber.txt"), Some(Fit::Stem));
        assert_eq!(fit("łodz", "Łódź"), Some(Fit::Exact));
        assert_eq!(marked("uber", "Über uns.txt"), "[Über] uns.txt");
        assert_eq!(marked("東", "東京.txt"), "[東]京.txt");
    }

    #[test]
    fn the_fitting_part_is_stressed() {
        assert_eq!(marked("bl", "Blender"), "[Bl]ender");
        assert_eq!(marked("bl", "robot.blend"), "robot.[bl]end");
        assert_eq!(marked("ender", "Blender"), "Bl[ender]");
        assert_eq!(
            marked("vsc", "Visual Studio Code"),
            "[V]isual [S]tudio [C]ode"
        );
        assert_eq!(marked("li ni", "Night light"), "[Ni]ght [li]ght");
        assert_eq!(marked("night light", "Night light"), "[Night light]");
        assert_eq!(marked("monitor", "Displays"), "Displays");
        assert_eq!(marked("projects blue", "blueprints"), "[blue]prints");
    }

    #[test]
    fn one_slip_is_forgiven() {
        let near = |typed: &str, name: &str| Query::new(typed).is_near(name);
        assert!(near("blendr", "Blender"));
        assert!(near("fierfox", "Firefox"));
        assert!(near("firrf", "Firefox"));
        assert!(near("settigns", "Settings"));
        assert!(near("blendre", "Blender"));
        assert!(!near("new f", "New shortcut"));
        assert!(!near("bln", "Blender"));
        assert!(!near("gimp", "Blender"));
        assert!(!near("studio-notes", "Blender"));
    }

    #[test]
    fn hostile_names_do_no_harm() {
        let long = "a".repeat(100_000);
        assert_eq!(fit(&long, "Blender"), None);
        assert_eq!(fit("a", &long), None);
        assert!(Query::new("a").marks(&long).is_empty());
        for name in ["....", "\u{0}\u{1}", "İİİ", "ß", "👩‍🚀 crew", "e\u{301}te"] {
            for typed in ["i", "s", "👩", ".", "...", "crew", "ete"] {
                Query::new(typed).marks(name);
                fit(typed, name);
            }
        }
    }
}
