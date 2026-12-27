//! Fonts for writing that the font of the interface doesn't have.
//!
//! The ones for Greek, Arabic, Hebrew, Thai and Devanagari come with Doma. Those for Chinese, Japanese and Korean, and the
//! colored pictures in messages, are too large for that. They are the system's, and are looked for when the first text
//! needs them: most programs never do.

use std::path::{Path, PathBuf};

use parley::fontique::{Collection, FallbackKey, GenericFamily, Language, Script};

use crate::look::Look;

const EMOJI: &str = "Noto Color Emoji";
/// For signs that nothing of Doma's has, such as ❯ and ✗, which are common in a terminal. NixOS installs the first ones. The
/// last one has pictures in places that Unicode leaves free, for whoever has installed it.
const SIGNS: [&str; 3] = ["DejaVu Sans Mono", "DejaVu Sans", "Symbols Nerd Font Mono"];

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
                0x2600..=0x27bf => (needs.emoji, needs.signs) = (true, true),
                0xfe0f | 0x1f000..=0x1faff => needs.emoji = true,
                0x2196..=0x25ff | 0x27c0..=0x2bff | 0xe000..=0xf8ff | 0xf0000..=0xfffff => {
                    needs.signs = true;
                }
                _ => {}
            }
        }
        needs
    }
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
        if needs.signs && !std::mem::replace(&mut self.signs, true) {
            let folders = font_folders();
            let usual = for_the_rest(look).into_iter();
            let families = usual.chain(SIGNS).filter_map(|name| {
                if collection.family_id(name).is_none() {
                    load(name, &folders, collection);
                }
                collection.family_id(name)
            });
            let families: Vec<_> = families.collect();
            // A sign counts as a part of the words around it, and as Latin if there are none.
            for script in [*b"Latn", *b"Zyyy", *b"Zzzz"] {
                collection.set_fallbacks(Script::from_bytes(script), families.iter().copied());
            }
        }
        if !(needs.kana || needs.hangul || needs.han) {
            return None;
        }
        if !std::mem::replace(&mut self.east_asian, true) {
            self.load_east_asian(collection, look);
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
    }
}
