//! Fonts for writing that the font of the interface doesn't have.
//!
//! The ones for Greek, Arabic, Hebrew, Thai and Devanagari come with Doma. Those for Chinese, Japanese and Korean, and the
//! colored pictures in messages, are too large for that. They are the system's, and are looked for when the first text
//! needs them: most programs never do.

use std::path::{Path, PathBuf};

use parley::fontique::{Collection, FallbackKey, GenericFamily, Language, Script};

use crate::look::Look;

const EMOJI: &str = "Noto Color Emoji";
/// For signs that nothing of Doma's has, such as ❯ and ✗, which are common in a terminal. NixOS installs all but the third
/// one, which has pictures in places that Unicode leaves free, for whoever has installed it. The last one has nearly every
/// sign, but its letters are made of large pixels, so every other font goes first, see [`join_signs`].
const SIGNS: [&str; 4] = [
    "DejaVu Sans Mono",
    "DejaVu Sans",
    "Symbols Nerd Font Mono",
    "Unifont",
];

/// What was looked for already. Whatever wasn't there won't be there the next time either.
#[derive(Default)]
pub(crate) struct Fallbacks {
    east_asian: bool,
    emoji: bool,
    signs: bool,
}

/// What a text has in it besides letters that the look's own fonts know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Needs {
    kana: bool,
    hangul: bool,
    han: bool,
    emoji: bool,
    signs: bool,
}

impl Needs {
    fn of(text: &str) -> Needs {
        let mut needs = Needs::default();
        if text.is_ascii() {
            return needs;
        }
        for letter in text.chars() {
            match u32::from(letter) {
                0x3040..=0x30ff | 0x31f0..=0x31ff | 0xff66..=0xff9f => needs.kana = true,
                0x1100..=0x11ff | 0x3130..=0x318f | 0xa960..=0xa97f | 0xac00..=0xd7ff => {
                    needs.hangul = true;
                }
                0x2e80..=0x303f
                | 0x3100..=0x312f
                | 0x3190..=0x9fff
                | 0xf900..=0xfaff
                | 0xfe30..=0xfe4f
                | 0xff00..=0xffef
                | 0x20000..=0x3ffff => needs.han = true,
                sign if is_colored(sign) => (needs.emoji, needs.signs) = (true, true),
                0xfe0f | 0x1f000..=0x1faff => needs.emoji = true,
                0x2196..=0x25ff | 0x27c0..=0x2bff | 0xe000..=0xf8ff | 0xf0000..=0xfffff => {
                    needs.signs = true;
                }
                sign if is_rare(sign) => needs.signs = true,
                _ => {}
            }
        }
        needs
    }
}

/// Whether Unicode wants a sign in color, unless the text says otherwise. The other fonts have some of these, too, but only with
/// one color. From U+2600 on, so many are that all of them count.
fn is_colored(sign: u32) -> bool {
    matches!(
        sign,
        0x231a | 0x231b | 0x23e9..=0x23ec | 0x23f0 | 0x23f3 | 0x25fd | 0x25fe | 0x2600..=0x27bf
            | 0x2b1b | 0x2b1c | 0x2b50 | 0x2b55
    )
}

/// From U+2000 to U+2195 are punctuation, small digits, currencies and letters that are used as signs, and most texts have some
/// of them. These are the ones that the fonts of Doma lack.
fn is_rare(sign: u32) -> bool {
    matches!(
        sign,
        0x2017 | 0x201b | 0x201f | 0x2023..=0x2025 | 0x2027 | 0x2031 | 0x2034..=0x2038 | 0x203b
            | 0x203f..=0x2041 | 0x2043 | 0x2045 | 0x2046 | 0x204a..=0x2050 | 0x2052 | 0x2054
            | 0x2055 | 0x2057 | 0x205c | 0x2071..=0x2073 | 0x207a..=0x207f | 0x208a..=0x20a0
            | 0x20a2 | 0x20a3 | 0x20a5 | 0x20a7 | 0x20af | 0x20b0 | 0x20b3 | 0x20b6 | 0x20b7
            | 0x20bb | 0x20c2 | 0x20c5..=0x2112 | 0x2114 | 0x2115 | 0x2117..=0x2121
            | 0x2123..=0x2125 | 0x2127..=0x212d | 0x212f..=0x214f | 0x2152 | 0x215f..=0x218f
    )
}

/// The family for single letters and signs that the font of the interface lacks, such as Greek and arrows.
pub(crate) fn for_the_rest(look: &Look) -> Option<&str> {
    // The name of any script in ISO 15924.
    Some(&look.font.fallback.get("Zyyy")?.family)
}

impl Fallbacks {
    /// Joins the fonts that come with the look to their writing.
    pub fn new(collection: &mut Collection, look: &Look) -> Fallbacks {
        for (code, font) in &look.font.fallback {
            if let Some(script) = script(code)
                && let Some(family) = collection.family_id(&font.family)
            {
                collection.set_fallbacks(script, std::iter::once(family));
            }
        }
        Fallbacks::default()
    }

    /// Gets the fonts for a text, if it needs any. Returns the language to write it in: Chinese, Japanese and Korean share
    /// characters that look different in each.
    pub fn prepare(
        &mut self,
        text: &str,
        collection: &mut Collection,
        look: &Look,
    ) -> Option<Language> {
        let needs = Needs::of(text);
        if needs == Needs::default() {
            return None;
        }
        if needs.emoji && !std::mem::replace(&mut self.emoji, true) {
            load(EMOJI, &font_folders(), collection);
            if let Some(family) = collection.family_id(EMOJI) {
                collection.set_generic_families(GenericFamily::Emoji, std::iter::once(family));
            }
        }
        let is_east_asian = needs.kana || needs.hangul || needs.han;
        let new_signs = needs.signs && !std::mem::replace(&mut self.signs, true);
        let new_east_asian = is_east_asian && !std::mem::replace(&mut self.east_asian, true);
        if new_signs {
            let folders = font_folders();
            for name in SIGNS {
                if collection.family_id(name).is_none() {
                    load(name, &folders, collection);
                }
            }
        }
        if new_east_asian {
            self.load_east_asian(collection, look);
        }
        if self.signs && (new_signs || new_east_asian) {
            join_signs(collection, look);
        }
        if !is_east_asian {
            return None;
        }
        let language = if needs.kana {
            "ja".to_string()
        } else if needs.hangul {
            "ko".to_string()
        } else {
            system_language()?
        };
        Language::parse(&language).ok()
    }

    fn load_east_asian(&self, collection: &mut Collection, look: &Look) {
        let folders = font_folders();
        let mut family = |code: &str| {
            let name = &look.font.fallback.get(code)?.family;
            if collection.family_id(name).is_none() {
                load(name, &folders, collection);
            }
            collection.family_id(name)
        };
        let (japanese, korean) = (family("Jpan"), family("Kore"));
        let (simple, full) = (family("Hans"), family("Hant"));
        for script in [*b"Hira", *b"Kana"] {
            collection.set_fallbacks(Script::from_bytes(script), japanese.into_iter());
        }
        collection.set_fallbacks(Script::from_bytes(*b"Hang"), korean.into_iter());
        let han = Script::from_bytes(*b"Hani");
        for (languages, own) in [
            (&["ja"][..], japanese),
            (&["ko"], korean),
            (&["zh-Hant", "zh-TW", "zh-HK", "zh-MO"], full),
        ] {
            for language in languages {
                collection.set_fallbacks(FallbackKey::from((han, *language)), own.into_iter());
            }
        }
        // Without a hint, simplified Chinese. If its font isn't there, any of the others is better than empty boxes.
        let any = [simple, japanese, full, korean].into_iter().flatten();
        collection.set_fallbacks(han, any);
        if japanese.or(korean).or(simple).or(full).is_none() {
            tracing::warn!(
                "Chinese, Japanese and Korean show as empty boxes: Noto Sans CJK isn't in {folders:?}."
            );
        }
    }
}

/// Says which fonts are asked for a sign, and in which order. It counts as a part of the words around it, and as Latin if
/// there are none.
fn join_signs(collection: &mut Collection, look: &Look) {
    let [first @ .., last] = SIGNS;
    let names = for_the_rest(look).into_iter().chain(first);
    let mut families: Vec<_> = names
        .filter_map(|name| collection.family_id(name))
        .collect();
    // Punctuation such as 。 counts as a sign, too, and the last font also has that.
    families.extend(collection.fallback_families(Script::from_bytes(*b"Hani")));
    families.extend(collection.family_id(last));
    for script in [*b"Latn", *b"Zyyy", *b"Zzzz"] {
        collection.set_fallbacks(Script::from_bytes(script), families.iter().copied());
    }
}

/// The script of an entry in `look.toml`, if it stands for only one.
fn script(code: &str) -> Option<Script> {
    match code {
        "Jpan" | "Kore" | "Hans" | "Hant" => None,
        _ => code.parse().ok(),
    }
}

/// Such as `ja` or `zh-TW`, from `LANG`.
fn system_language() -> Option<String> {
    let language = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())?;
    let (language, _) = language.split_once('.').unwrap_or((&language, ""));
    let is_east_asian = ["ja", "ko", "zh"].iter().any(|it| language.starts_with(it));
    is_east_asian.then(|| language.replace('_', "-"))
}

fn font_folders() -> Vec<PathBuf> {
    let mut folders = vec![PathBuf::from("/run/current-system/sw/share/X11/fonts")];
    let shared = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let usual = "/usr/local/share:/usr/share:/run/current-system/sw/share";
    for folder in shared.split(':').chain(usual.split(':')) {
        let fonts = Path::new(folder).join("fonts");
        if !folder.is_empty() && !folders.contains(&fonts) {
            folders.push(fonts);
        }
    }
    folders
}

/// Adds the files of a family, which are mapped and not read.
fn load(family: &str, folders: &[PathBuf], collection: &mut Collection) {
    for folder in folders {
        let mut files = Vec::new();
        find(folder, family, 0, &mut files);
        if !files.is_empty() {
            collection.load_fonts_from_paths(files);
            if collection.family_id(family).is_some() {
                return;
            }
        }
    }
}

fn find(folder: &Path, family: &str, depth: usize, files: &mut Vec<PathBuf>) {
    // Links can lead around in circles.
    const DEEPEST: usize = 5;
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if depth < DEEPEST {
                find(&path, family, depth + 1, files);
            }
        } else if name.to_str().is_some_and(|name| belongs_to(name, family)) {
            files.push(path);
        }
    }
}

/// `NotoSansCJK-VF.otf.ttc` has "Noto Sans CJK JP" and its sisters. `NotoSansCJKjp-Regular.otf` has only one of them.
fn belongs_to(file: &str, family: &str) -> bool {
    let is_font = [".ttf", ".otf", ".ttc"]
        .iter()
        .any(|end| file.ends_with(end));
    let (stem, _) = file.split_once(['-', '.']).unwrap_or((file, ""));
    let whole: String = family.split(' ').collect();
    let together = family
        .rsplit_once(' ')
        .map_or(whole.clone(), |(front, _)| front.split(' ').collect());
    is_font && (stem.eq_ignore_ascii_case(&whole) || stem == together)
}

#[cfg(test)]
mod tests {
    use parley::fontique::{Blob, CollectionOptions, FontInfoOverride};
    use skrifa::MetadataProvider;

    use super::*;

    #[test]
    fn only_texts_that_need_more_fonts_ask_for_them() {
        for plain in ["Plain", "Größe, naïve, Žluťoučký", "Привет", "“…” → 5 €"]
        {
            assert_eq!(Needs::of(plain), Needs::default(), "{plain}");
        }
        assert!(Needs::of("日本語のテキスト").kana);
        assert!(Needs::of("한국어").hangul);
        let chinese = Needs::of("中文");
        assert!(chinese.han && !chinese.kana);
        assert!(Needs::of("Done 🎉").emoji);
        assert!(Needs::of("❯ ls").signs);
        assert!(!Needs::of("日本語").signs);
        assert!(Needs::of("※ ℂ").signs);
        // These come in color, also if nothing before them has asked for it.
        for colored in "⌚⌛⏩⏪⏫⏬⏰⏳◽◾⬛⬜⭐⭕".chars() {
            let needs = Needs::of(&colored.to_string());
            assert!(needs.emoji && needs.signs, "{colored}");
        }
        // And these as letters.
        assert!(!Needs::of("⏱⏎⎇").emoji);
    }

    /// A font that comes with Doma.
    fn font(file: &str) -> Vec<u8> {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../look/assets/fonts");
        std::fs::read(Path::new(folder).join(file)).unwrap()
    }

    #[test]
    fn of_the_usual_signs_only_those_that_doma_lacks_ask_for_more_fonts() {
        let signs = 0x2000..=0x2195u32;
        let [rest, mono, ui] = [
            "IBMPlexSans-Regular.ttf",
            "IBMPlexMono-Regular.ttf",
            "tahoma.ttf",
        ]
        .map(|file| {
            let bytes = font(file);
            let letters = skrifa::FontRef::new(&bytes).unwrap().charmap();
            let has = signs.clone().filter(|sign| letters.map(*sign).is_some());
            has.collect::<Vec<_>>()
        });
        for sign in signs {
            let known = rest.contains(&sign) || mono.contains(&sign) && ui.contains(&sign);
            // Such as marks for the direction of writing.
            let shows_nothing = matches!(sign, 0x200b..=0x200f | 0x202a..=0x202e | 0x205f..=0x206f);
            let text = char::from_u32(sign).unwrap().to_string();
            assert_eq!(
                Needs::of(&text).signs,
                !known && !shows_nothing,
                "U+{sign:04X}"
            );
        }
    }

    #[test]
    fn unifont_is_the_last_one_whatever_was_needed_first() {
        let look = Look::built_in();
        // Only the names count here, so this needs no font of the system.
        let bytes = Blob::new(std::sync::Arc::new(font("tahoma.ttf")));
        for texts in [["❯", "。"], ["。", "❯"]] {
            let mut collection = Collection::new(CollectionOptions {
                shared: false,
                system_fonts: false,
            });
            let chinese = "Noto Sans CJK SC";
            for name in ["DejaVu Sans Mono", "DejaVu Sans", "Unifont", chinese] {
                let named = FontInfoOverride {
                    family_name: Some(name),
                    ..FontInfoOverride::default()
                };
                collection.register_fonts(bytes.clone(), Some(named));
            }
            let mut fallbacks = Fallbacks::new(&mut collection, look);
            for text in texts {
                fallbacks.prepare(text, &mut collection, look);
            }
            let [signs, chinese, last] =
                ["DejaVu Sans", chinese, "Unifont"].map(|name| collection.family_id(name));
            let order: Vec<_> = collection
                .fallback_families(Script::from_bytes(*b"Latn"))
                .map(Some)
                .collect();
            let at = |family| order.iter().position(|one| *one == family);
            assert!(at(signs).is_some() && at(signs) < at(chinese), "{texts:?}");
            assert_eq!(order.last(), Some(&last), "{texts:?}");
        }
    }

    #[test]
    fn files_are_recognized_by_their_names() {
        let family = "Noto Sans CJK JP";
        for file in [
            "NotoSansCJK-VF.otf.ttc",
            "NotoSansCJK-Regular.ttc",
            "NotoSansCJKjp-Bold.otf",
        ] {
            assert!(belongs_to(file, family), "{file}");
        }
        for file in [
            "NotoSansMonoCJK-VF.ttc",
            "NotoSansCJK-Regular.txt",
            "NotoSansCJKkr-Bold.otf",
            "NotoSans-Regular.ttf",
        ] {
            assert!(!belongs_to(file, family), "{file}");
        }
        assert!(belongs_to("NotoColorEmoji.ttf", EMOJI));
        assert!(belongs_to("unifont.otf", "Unifont"));
        for other in [
            "unifont_jp.otf",
            "unifont_upper.otf",
            "unifont_csur.otf",
            "unifont.pcf.gz",
        ] {
            assert!(!belongs_to(other, "Unifont"), "{other}");
        }
    }
}
