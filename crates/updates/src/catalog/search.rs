//! What fits the words someone typed, the obvious first.
//!
//! Two things make a result obvious: how well it fits, and how well known it is. The second one counts for so much that
//! `browser` leads to Firefox, although a hundred packages have a browser in their name. But whoever types the whole name of a
//! package gets that package first, however unknown it is.

use super::Catalog;
use super::format::Renown;

/// Nobody types more, and nothing fits it.
const LONGEST: usize = 200;

/// How a word fits, in points.
mod points {
    /// It is the title or the name, or another name that everyone uses.
    pub const WHOLE: i32 = 1300;
    /// The title begins with it.
    pub const TITLE: i32 = 850;
    /// It is a later word of the title.
    pub const TITLE_WORD: i32 = 760;
    /// It is one of the other words that lead to the app. No less than the title, or `browser` would lead to the Tor Browser.
    pub const WORD: i32 = 760;
    /// A later word of the title begins with it.
    pub const IN_TITLE: i32 = 700;
    /// The name begins with it.
    pub const NAME: i32 = 650;
    /// One of the other words begins with it.
    pub const WORD_START: i32 = 560;
    /// A later part of the name begins with it.
    pub const IN_NAME: i32 = 520;
    /// It is nearly the title.
    pub const NEAR: i32 = 480;
    /// It is a word of the summary.
    pub const SUMMARY: i32 = 420;
    /// A word of the summary begins with it.
    pub const IN_SUMMARY: i32 = 350;
    /// It is somewhere inside of the title or the name.
    pub const INSIDE: i32 = 200;
}

/// How much it helps to be well known.
fn renown(renown: Renown, place: u32, well_known: u32) -> i32 {
    match renown {
        // From 400 for the first one down to 300 for the last.
        Renown::WellKnown => 400 - (place * 100 / well_known.max(1)) as i32,
        Renown::App => 180,
        Renown::Program => 80,
        Renown::Library => 0,
        // Nobody who types `files` means a package for the language R.
        Renown::Part => -600,
    }
}

/// Letters without accents and in lower case, so that `krita` finds Krita and `uber` Über.
///
/// The catalog holds such a form of every title that needs one among the other words.
pub(super) fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for letter in text.chars() {
        if letter.is_ascii() {
            folded.push(letter.to_ascii_lowercase());
            continue;
        }
        for letter in letter.to_lowercase() {
            let plain = match letter {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
                'æ' => "ae",
                'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
                'ď' | 'đ' | 'ð' => "d",
                'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
                'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
                'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'į' | 'ı' => "i",
                'ķ' => "k",
                'ĺ' | 'ļ' | 'ľ' | 'ł' => "l",
                'ñ' | 'ń' | 'ņ' | 'ň' => "n",
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
                'œ' => "oe",
                'ŕ' | 'ř' => "r",
                'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
                'ß' => "ss",
                'ţ' | 'ť' | 'ț' => "t",
                'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
                'ý' | 'ÿ' | 'ŷ' => "y",
                'ź' | 'ż' | 'ž' => "z",
                // What makes `İ` two letters in lower case, and accents that stand alone.
                '\u{300}'..='\u{36f}' => "",
                letter => {
                    folded.push(letter);
                    continue;
                }
            };
            folded.push_str(plain);
        }
    }
    folded
}

/// Where a word is in a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    Inside,
    /// It begins a word, and another one goes on after it.
    WordStart,
    /// It is a word.
    Word,
    /// The text begins with it.
    Start,
    /// It is the text.
    Whole,
}

fn is_letter(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte >= 0x80
}

/// `obs-studio` has two words, and so have `LibreOffice` and `python3`.
fn begins_word(text: &[u8], at: usize) -> bool {
    let Some(before) = at.checked_sub(1).map(|at| text[at]) else {
        return true;
    };
    let here = text[at];
    !is_letter(before)
        || (before.is_ascii_lowercase() && here.is_ascii_uppercase())
        || (before.is_ascii_alphabetic() && here.is_ascii_digit())
        || (before.is_ascii_digit() && here.is_ascii_alphabetic())
}

/// The places where a word is, in lower or upper case.
fn places<'a>(text: &'a [u8], word: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    let first = word.first().copied().unwrap_or(0);
    memchr::memchr2_iter(first, first.to_ascii_uppercase(), text).filter(move |at| {
        text.get(*at..*at + word.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(word))
    })
}

/// How well a word fits at its best place.
fn fit(text: &[u8], word: &[u8]) -> Option<Fit> {
    let mut best = None;
    for at in places(text, word) {
        let end = at + word.len();
        let fit = match (at, end) {
            (0, end) if end == text.len() => return Some(Fit::Whole),
            (0, _) => Fit::Start,
            _ if !begins_word(text, at) => Fit::Inside,
            _ if end == text.len() || !is_letter(text[end]) => Fit::Word,
            _ => Fit::WordStart,
        };
        best = best.max(Some(fit));
        if fit == Fit::Start {
            break;
        }
    }
    best
}

/// Points for one typed word, or for all of them as one text.
fn points(texts: [&[u8]; 4], word: &[u8]) -> Option<i32> {
    use points::*;
    let [name, title, words, summary] = texts;
    // `kate` is all of `kdePackages.kate` that matters, and `kdePackages` says nothing about it.
    let last = memchr::memrchr(b'.', name).map_or(name, |at| &name[at + 1..]);
    if name.eq_ignore_ascii_case(word) {
        return Some(match name.len() == last.len() {
            // Two letters are the name of something in every corner of nixpkgs, and mean the beginning of a longer word.
            true if word.len() <= 2 && title.is_empty() => TITLE,
            true => WHOLE,
            // Someone who types `python313Packages.numpy` means just that.
            false => 2 * WHOLE,
        });
    }
    let in_title = fit(title, word).and_then(|fit| match fit {
        Fit::Whole => Some(WHOLE),
        Fit::Start => Some(TITLE),
        Fit::Word => Some(TITLE_WORD),
        Fit::WordStart => Some(IN_TITLE),
        Fit::Inside => (word.len() > 2).then_some(INSIDE),
    });
    if in_title >= Some(TITLE) && !words.contains(&b'=') {
        return in_title;
    }
    let in_words = words.split(|byte| *byte == b' ').filter_map(|other| {
        // Marked as another name, and not only as something that leads here.
        let (other, whole, start) = match other.strip_prefix(b"=") {
            Some(other) => (other, WHOLE, TITLE),
            None => (other, WORD, WORD_START),
        };
        let fits = other.starts_with(word);
        fits.then_some(if other.len() == word.len() {
            whole
        } else {
            start
        })
    });
    let in_name = fit(last, word).and_then(|fit| match fit {
        Fit::Whole if title.is_empty() => Some(WHOLE),
        // Without a title, the name is all there is to go by.
        Fit::Start if title.is_empty() => Some(TITLE),
        Fit::Whole | Fit::Start => Some(NAME),
        Fit::Word | Fit::WordStart => Some(IN_NAME),
        Fit::Inside => (word.len() > 2).then_some(INSIDE),
    });
    let best = in_title.max(in_words.max()).max(in_name);
    if best >= Some(SUMMARY) || word.len() < 2 {
        return best;
    }
    let in_summary = fit(summary, word).and_then(|fit| match fit {
        Fit::Inside => None,
        Fit::Whole | Fit::Word => Some(SUMMARY),
        Fit::Start if !is_letter(summary[word.len()]) => Some(SUMMARY),
        Fit::Start | Fit::WordStart => Some(IN_SUMMARY),
    });
    best.max(in_summary)
}

fn texts(found: &[u8]) -> [&[u8]; 4] {
    let mut texts = [&[][..]; 4];
    for (text, part) in texts.iter_mut().zip(found.split(|byte| *byte == 0)) {
        *text = part;
    }
    texts
}

impl Catalog {
    /// The places of everything that fits what someone typed, the best first. Nothing for an empty text.
    ///
    /// All words have to fit, in any order. If nothing well known does, one slip of the finger is forgiven: `blendr` finds
    /// Blender. This looks at the whole file, which takes some milliseconds, so it belongs beside the interface.
    pub fn search(&self, typed: &str) -> Vec<u32> {
        let typed: String = typed.chars().take(LONGEST).collect();
        let typed = fold(&typed);
        let words: Vec<&[u8]> = typed.split_whitespace().map(str::as_bytes).collect();
        // The longest word is in the fewest places.
        let Some(rarest) = words.iter().copied().max_by_key(|word| word.len()) else {
            return Vec::new();
        };
        let text = words.join(&b' ');
        let well_known = self.well_known().end;
        let worth =
            |place: u32, points: i32| points + renown(self.layout.renown(place), place, well_known);

        let mut hits: Vec<(i32, u32)> = Vec::new();
        let all = self.bytes.get(self.layout.found.clone()).unwrap_or(&[]);
        let (mut place, mut end) = (0, self.layout.start(&self.bytes, 1));
        let mut judged = 0;
        // Something well known fits, so nobody has to guess.
        let mut obvious = false;
        for at in places(all, rarest) {
            if at < judged {
                continue;
            }
            // Hits come in the order of the apps, so this never goes back.
            while at >= end && place + 1 < self.layout.count {
                place += 1;
                end = self.layout.start(&self.bytes, place + 1);
            }
            judged = end;
            if !self.layout.flags(&self.bytes, place).runs_here() {
                continue;
            }
            let texts = texts(self.layout.found_at(&self.bytes, place));
            let each = words.iter().map(|word| points(texts, word));
            let least = each.reduce(|a, b| Some(a?.min(b?))).flatten();
            let together = match words.len() {
                1 => None,
                _ => points(texts, &text),
            };
            if let Some(points) = least.max(together) {
                obvious |= points >= points::WORD_START && self.layout.renown(place) <= Renown::App;
                hits.push((worth(place, points), place));
            }
        }
        if !obvious {
            let near = self.near(&text);
            hits.retain(|(_, place)| !near.contains(place));
            hits.extend(
                near.into_iter()
                    .map(|place| (worth(place, points::NEAR), place)),
            );
        }
        hits.sort_unstable_by_key(|(points, place)| (std::cmp::Reverse(*points), *place));
        hits.into_iter().map(|(_, place)| place).collect()
    }

    /// Apps with a title that begins like the text, with one letter wrong, missing, added or swapped, or two in a long one.
    fn near(&self, text: &[u8]) -> Vec<u32> {
        let Some(text) = std::str::from_utf8(text)
            .ok()
            .filter(|text| text.len() >= 4)
        else {
            return Vec::new();
        };
        let slips = if text.len() < 8 { 1 } else { 2 };
        let length = text.chars().count();
        (0..self.layout.end_of(Renown::App))
            .filter(|place| {
                if !self.layout.flags(&self.bytes, *place).runs_here() {
                    return false;
                }
                let Some(record) = self.layout.record(&self.bytes, *place) else {
                    return false;
                };
                let title: Vec<char> = fold(record.found[1]).chars().collect();
                (length.saturating_sub(slips)..=length + slips).any(|end| {
                    // The end of the title may be missing. That is how one types, not a slip.
                    title.get(..end).is_some_and(|start| {
                        let start: String = start.iter().collect();
                        strsim::osa_distance(text, &start) <= slips
                    })
                })
            })
            .collect()
    }

    /// Whether an app can be installed on this computer.
    pub fn is_offered(&self, place: u32) -> bool {
        place < self.count() && self.layout.flags(&self.bytes, place).runs_here()
    }
}
