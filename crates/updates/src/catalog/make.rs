//! Makes a catalog. Three sources tell about an app:
//!
//! 1. The **package list** that nixpkgs publishes with every version: `packages.json`, 400 MB of JSON about every package.
//!    It is read as a stream, so that it never is in memory as a whole.
//! 2. **AppStream**, where apps with a window describe themselves for people: title, summary, icon.
//! 3. The **well-known** apps in `data/well-known.toml`, in Doma's own words.
//!
//! All of it was written by strangers. Texts lose whatever could make them look like something else, and only an address on
//! the web counts as a homepage.

use super::format::{Draft, Entry, Flags};
use super::search::fold;
use super::{Catalog, Renown};
use quick_xml::events::{BytesRef, BytesStart, Event};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::{BufRead, BufReader, Read};

/// Longer summaries are cut. Nobody reads more in a list.
const SUMMARY: usize = 140;
const ABOUT: usize = 400;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The package list of nixpkgs can't be read: {0}")]
    Packages(#[from] serde_json::Error),
    #[error("The package list of nixpkgs has version {0}, which this Doma doesn't know.")]
    Version(String),
    #[error("The AppStream data can't be read: {0}")]
    AppStream(#[from] quick_xml::Error),
    #[error("The list of well-known apps can't be read: {0}")]
    WellKnown(#[from] toml::de::Error),
    #[error("{0}")]
    TooLong(String),
}

/// What nixpkgs says about a package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Package {
    /// The attribute, such as `kdePackages.kate`.
    pub name: String,
    pub version: String,
    pub summary: String,
    pub about: String,
    pub homepage: String,
    pub program: String,
    pub unfree: bool,
    pub broken: bool,
    pub insecure: bool,
    pub not_on_x86: bool,
    pub not_on_arm: bool,
}

/// What an app says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub title: String,
    pub summary: String,
    pub about: String,
    pub maker: String,
    pub homepage: String,
    /// The name of its icon in an icon theme.
    pub icon: String,
    /// The file name of its picture, 64 pixels wide.
    pub picture: String,
    pub words: String,
    pub has_window: bool,
    /// Only of apps from Flathub. For the others, nixpkgs says it.
    pub version: String,
    pub unfree: bool,
}

/// By name in nixpkgs.
pub type Listings = BTreeMap<String, Listing>;

/// One line of `data/well-known.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Known {
    name: String,
    title: String,
    summary: String,
    #[serde(default)]
    words: String,
    /// Other names for it, which count as much as the title.
    #[serde(default)]
    also: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default = "yes")]
    window: bool,
    /// nixpkgs has it.
    #[serde(skip)]
    found: bool,
}

fn yes() -> bool {
    true
}

fn well_known() -> Result<Vec<Known>, Error> {
    #[derive(Deserialize)]
    struct File {
        apps: Vec<Known>,
    }
    let file: File = toml::from_str(include_str!("../../data/well-known.toml"))?;
    Ok(file.apps)
}

/// Icons in Doma's own look that stand for an app.
const DRAWN: [&str; 21] = [
    "audacity",
    "blender",
    "calibre",
    "chromium",
    "firefox",
    "freecad",
    "gimp",
    "godot",
    "inkscape",
    "kdenlive",
    "keepassxc",
    "krita",
    "libreoffice",
    "mpv",
    "obs",
    "signal",
    "steam",
    "telegram",
    "thunderbird",
    "vlc",
    "vscodium",
];

/// A catalog, and the well-known apps that aren't in it because nixpkgs has no such package any more.
pub struct Made {
    pub file: Vec<u8>,
    pub missing: Vec<String>,
}

/// Puts a catalog together, one package after the other.
pub struct Maker {
    listings: Listings,
    known: HashMap<String, (u32, Known)>,
    draft: Draft,
}

impl Maker {
    pub fn new(listings: Listings) -> Result<Maker, Error> {
        let known = well_known()?.into_iter().zip(0..);
        Ok(Maker {
            listings,
            known: known
                .map(|(known, rank)| (known.name.clone(), (rank, known)))
                .collect(),
            draft: Draft::default(),
        })
    }

    /// For the catalog of another version of nixpkgs. What apps say about themselves comes from the present one, because the
    /// package list has only versions and facts.
    pub fn after(old: &Catalog) -> Result<Maker, Error> {
        let apps = 0..old.layout.end_of(Renown::App);
        let listing = |place: u32| {
            let app = old.app(place)?;
            let record = old.layout.record(&old.bytes, place)?;
            let [_, title, words, summary] = record.found.map(str::to_owned);
            let [_, _, _, icon, picture, ..] = record.more.map(str::to_owned);
            let listing = Listing {
                title,
                summary,
                about: app.about.unwrap_or_default(),
                maker: app.maker.unwrap_or_default(),
                homepage: app.homepage.unwrap_or_default(),
                icon,
                picture,
                words,
                has_window: app.has_window == Some(true),
                ..Listing::default()
            };
            Some((app.name, listing))
        };
        Maker::new(apps.filter_map(listing).collect())
    }

    /// A second package with the same name doesn't count, and neither does one with a name that no profile can hold.
    pub fn add(&mut self, package: Package) {
        if !is_name(&package.name) {
            return;
        }
        let known = self.known.get_mut(&package.name).map(|(rank, known)| {
            known.found = true;
            (*rank, &*known)
        });
        let listing = self.listings.get(&package.name);
        self.draft.add(&entry(package, known, listing));
    }

    /// `revision` and `time` are those of the commit of nixpkgs the packages are from.
    pub fn finish(self, revision: &str, time: i64) -> Result<Made, Error> {
        let known = self.known.into_values().filter(|(_, known)| !known.found);
        let mut missing: Vec<(u32, String)> =
            known.map(|(rank, known)| (rank, known.name)).collect();
        missing.sort_unstable();
        Ok(Made {
            missing: missing.into_iter().map(|(_, name)| name).collect(),
            file: self.draft.finish(revision, time).map_err(Error::TooLong)?,
        })
    }
}

fn entry(package: Package, known: Option<(u32, &Known)>, listing: Option<&Listing>) -> Entry {
    let rank = known.map_or(0, |(rank, _)| rank);
    let known = known.map(|(_, known)| known);
    let nothing = Listing::default();
    let said = listing.unwrap_or(&nothing);
    let first = |choices: [&str; 3]| -> String {
        let choice = choices.into_iter().find(|text| !text.is_empty());
        choice.unwrap_or_default().to_owned()
    };
    let title = first([known.map_or("", |k| &k.title), &said.title, ""]);
    let summary = first([
        known.map_or("", |k| &k.summary),
        &said.summary,
        &package.summary,
    ]);
    let words = words(&title, known, &said.words);

    let icon = match known {
        Some(known) => {
            let last = known.name.rsplit('.').next().unwrap_or(&known.name);
            let drawn = known.icon.as_deref().unwrap_or(last);
            match DRAWN.contains(&drawn) {
                true => drawn.to_owned(),
                false => said.icon.clone(),
            }
        }
        None => said.icon.clone(),
    };
    let is_program = !package.program.is_empty();
    let last = package.name.rsplit('.').next().unwrap_or(&package.name);
    let program = match package.program == last {
        true => String::new(),
        false => package.program,
    };
    // The summary often is the beginning of the longer text, or all of it.
    let about = first([&said.about, &package.about, ""]);
    let about = if about == summary {
        String::new()
    } else {
        about
    };

    let mut flags = Flags::default();
    flags.set(Flags::UNFREE, package.unfree);
    flags.set(Flags::BROKEN, package.broken);
    flags.set(Flags::INSECURE, package.insecure);
    flags.set(Flags::NOT_X86, package.not_on_x86);
    flags.set(Flags::NOT_ARM, package.not_on_arm);
    match known {
        Some(known) => flags.set(
            if known.window {
                Flags::WINDOW
            } else {
                Flags::NO_WINDOW
            },
            true,
        ),
        None if listing.is_some() => {
            flags.set(
                if said.has_window {
                    Flags::WINDOW
                } else {
                    Flags::NO_WINDOW
                },
                true,
            );
        }
        None => {}
    }
    let set = package.name.split_once('.').map(|(set, _)| set);
    let renown = match (known, set) {
        (Some(_), _) => Renown::WellKnown,
        (_, Some(set)) if !FOR_ALL.contains(&set) => Renown::Part,
        _ if listing.is_some_and(|listing| listing.has_window) => Renown::App,
        _ if is_program => Renown::Program,
        _ => Renown::Library,
    };
    // Ten thousands of parts, and nobody chooses one by its story.
    let about = if renown == Renown::Part {
        String::new()
    } else {
        about
    };
    Entry {
        found: [package.name, title, words, summary],
        more: [
            package.version,
            first([&package.homepage, &said.homepage, ""]),
            said.maker.clone(),
            icon,
            said.picture.clone(),
            program,
            about,
        ],
        flags,
        renown,
        rank,
    }
}

/// Sets of packages that hold apps for everybody, and not only parts for one other program or desktop.
const FOR_ALL: [&str; 4] = ["kdePackages", "mate", "wineWow64Packages", "xfce"];

/// What leads to an app besides its title, its name and its summary. Other names for it begin with `=`.
fn words(title: &str, known: Option<&Known>, said: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut add = |word: String| {
        if word.trim_start_matches('=').len() > 1 && !words.contains(&word) {
            words.push(word);
        }
    };
    let split = |text: &str| -> Vec<String> {
        let folded = fold(text);
        let parts = folded.split(|c: char| !c.is_alphanumeric() && !"-+#.'".contains(c));
        parts
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    };
    // `7zip` finds 7-Zip, and `uber` finds Über.
    let folded = fold(title);
    let squeezed: String = folded.chars().filter(|c| c.is_alphanumeric()).collect();
    if squeezed != title.to_lowercase() {
        add(format!("={squeezed}"));
    }
    if folded != title.to_lowercase() {
        split(title).into_iter().for_each(&mut add);
    }
    if let Some(known) = known {
        split(&known.also)
            .into_iter()
            .for_each(|name| add(format!("={name}")));
        // Doma wrote this summary, so each of its words was meant. But the many programs for the terminal must not hide
        // the terminals.
        let meant = split(&known.summary).into_iter();
        let meant = meant
            .filter(|word| !SMALL.contains(&&word[..]) && (known.window || word != "terminal"));
        meant.for_each(&mut add);
        split(&known.words).into_iter().for_each(&mut add);
    } else {
        // Written by `words` before, if the catalog is only renewed.
        for word in said.split([' ', ',', ';']) {
            match word.strip_prefix('=') {
                Some(word) => add(format!("={}", fold(word))),
                None => split(word).into_iter().for_each(&mut add),
            }
        }
    }
    words.join(" ")
}

/// Words that say nothing.
const SMALL: [&str; 24] = [
    "a", "all", "almost", "an", "and", "any", "at", "by", "each", "for", "from", "in", "into",
    "it", "like", "of", "on", "or", "that", "the", "to", "with", "without", "your",
];

/// Parts joined with dots, as a profile can hold them.
fn is_name(name: &str) -> bool {
    name.len() <= 200
        && name.split('.').all(|part| {
            let first = part
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_');
            first
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+'-".contains(&b))
        })
}

/// One line without anything that could hide or turn around a part of it, cut after a word.
pub(crate) fn clean(text: &str, longest: usize) -> String {
    let mut clean = String::with_capacity(text.len().min(longest));
    for word in text.split_whitespace() {
        let word: String = word.chars().filter(|c| !is_trick(*c)).collect();
        if word.is_empty() {
            continue;
        }
        if clean.len() + 1 + word.len() > longest {
            // One word that is longer than everything together is no word.
            if !clean.is_empty() {
                let end = clean
                    .trim_end_matches(|c: char| !c.is_alphanumeric() && c != ')')
                    .len();
                clean.truncate(end);
                clean.push('…');
            }
            break;
        }
        if !clean.is_empty() {
            clean.push(' ');
        }
        clean.push_str(&word);
    }
    clean
}

/// Characters that show nothing, or change how the text around them is shown.
pub(crate) fn is_trick(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// A summary as Doma writes them: without a full stop at the end.
fn summary(text: &str) -> String {
    let mut text = clean(text, SUMMARY);
    if text.ends_with('.') && !text.ends_with("..") && !text.ends_with("etc.") {
        text.pop();
    }
    text
}

/// An address on the web, and nothing else.
fn web(address: &str) -> String {
    let address = address.trim();
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"));
    let fine = rest.is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
        && address.len() <= 300
        && address
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&b));
    if fine {
        address.to_owned()
    } else {
        String::new()
    }
}

/// The name of a file or an icon, without a way out of its folder.
fn file_name(name: &str) -> String {
    let fine = name.len() <= 200
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-@".contains(&b));
    if fine { name.to_owned() } else { String::new() }
}

/// Unpacks `packages.json.br`, as nixpkgs publishes it.
pub fn unpacked(list: impl Read) -> impl Read {
    brotli_decompressor::Decompressor::new(list, 64 * 1024)
}

/// Reads the package list of nixpkgs and passes on one package after the other. `list` is the JSON.
///
/// Whether all of it was right is known only at the end.
pub fn read_packages(list: impl Read, take: &mut dyn FnMut(Package)) -> Result<(), Error> {
    struct File<'a>(&'a mut dyn FnMut(Package));
    struct Packages<'a>(&'a mut dyn FnMut(Package));

    impl<'de> Visitor<'de> for File<'_> {
        type Value = Text;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("the package list of nixpkgs")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Text, A::Error> {
            let mut version = Text::default();
            while let Some(Text(key)) = map.next_key()? {
                match key.as_str() {
                    "version" => version = map.next_value()?,
                    "packages" => map.next_value_seed(Packages(&mut *self.0))?,
                    _ => {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            Ok(version)
        }
    }

    impl<'de> DeserializeSeed<'de> for Packages<'_> {
        type Value = ();

        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
            deserializer.deserialize_map(self)
        }
    }

    impl<'de> Visitor<'de> for Packages<'_> {
        type Value = ();

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("packages by name")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            while let Some(name) = map.next_key::<String>()? {
                let raw: Raw = map.next_value()?;
                (self.0)(raw.named(name));
            }
            Ok(())
        }
    }

    let list = BufReader::with_capacity(256 * 1024, list);
    let version = serde_json::Deserializer::from_reader(list).deserialize_map(File(take))?;
    match version.0.as_str() {
        "2" => Ok(()),
        other => Err(Error::Version(clean(other, 40))),
    }
}

/// A package as it is in the list. Everything else in there is skipped without being kept.
#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    version: Text,
    #[serde(default)]
    meta: Meta,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Meta {
    description: Text,
    long_description: Text,
    homepage: Text,
    main_program: Text,
    unfree: Flag,
    broken: Flag,
    insecure: Flag,
    unsupported: Flag,
    platforms: Platforms,
    bad_platforms: Platforms,
}

impl Raw {
    fn named(self, name: String) -> Package {
        let Raw { version, meta } = self;
        // Everything the list says is about Intel and AMD. For ARM, there are only the platforms a package names.
        let arm = Some("aarch64-linux");
        let named = |platforms: &Platforms| platforms.0.iter().any(|p| p.as_deref() == arm);
        let elsewhere = !meta.platforms.0.is_empty()
            && !named(&meta.platforms)
            // A pattern instead of a name. Too rare to work it out, so nobody is kept from trying.
            && !meta.platforms.0.iter().any(Option::is_none);
        Package {
            name,
            version: clean(&version.0, 80),
            summary: summary(&meta.description.0),
            // The first paragraph is enough. Some hold a whole manual.
            about: clean(
                meta.long_description
                    .0
                    .trim()
                    .split("\n\n")
                    .next()
                    .unwrap_or_default(),
                ABOUT,
            ),
            homepage: web(&meta.homepage.0),
            program: file_name(&meta.main_program.0),
            unfree: meta.unfree.0,
            broken: meta.broken.0,
            insecure: meta.insecure.0,
            not_on_x86: meta.unsupported.0,
            not_on_arm: elsewhere || named(&meta.bad_platforms),
        }
    }
}

/// A text, or the first one of several. Anything else is no text and no mistake either.
#[derive(Default)]
struct Text(String);
#[derive(Default)]
struct Flag(bool);
/// Names, and `None` for everything that is more than a name.
#[derive(Default)]
struct Platforms(Vec<Option<String>>);

/// Takes whatever there is, so that one odd package doesn't cost all others.
macro_rules! lenient {
    ($type:ident { $($take:tt)* }) => {
        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<$type, D::Error> {
                struct Any;
                impl<'de> Visitor<'de> for Any {
                    type Value = $type;
                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str("anything")
                    }
                    $($take)*
                    fn visit_unit<E>(self) -> Result<$type, E> {
                        Ok($type::default())
                    }
                    fn visit_i64<E>(self, _: i64) -> Result<$type, E> {
                        Ok($type::default())
                    }
                    fn visit_u64<E>(self, _: u64) -> Result<$type, E> {
                        Ok($type::default())
                    }
                    fn visit_f64<E>(self, _: f64) -> Result<$type, E> {
                        Ok($type::default())
                    }
                    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<$type, A::Error> {
                        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                        Ok($type::default())
                    }
                }
                deserializer.deserialize_any(Any)
            }
        }
    };
}

lenient!(Text {
    fn visit_bool<E>(self, _: bool) -> Result<Text, E> {
        Ok(Text::default())
    }
    fn visit_str<E>(self, text: &str) -> Result<Text, E> {
        Ok(Text(text.to_owned()))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Text, A::Error> {
        let first = list.next_element::<Text>()?.unwrap_or_default();
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(first)
    }
});

lenient!(Flag {
    fn visit_bool<E>(self, flag: bool) -> Result<Flag, E> {
        Ok(Flag(flag))
    }
    fn visit_str<E>(self, _: &str) -> Result<Flag, E> {
        Ok(Flag::default())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Flag, A::Error> {
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Flag::default())
    }
});

lenient!(Platforms {
    fn visit_bool<E>(self, _: bool) -> Result<Platforms, E> {
        Ok(Platforms::default())
    }
    fn visit_str<E>(self, name: &str) -> Result<Platforms, E> {
        Ok(Platforms(vec![Some(name.to_owned())]))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Platforms, A::Error> {
        let mut platforms = Vec::new();
        // Only one name matters, so the others aren't kept.
        while let Some(Text(name)) = list.next_element::<Text>()? {
            if name.is_empty() {
                platforms.push(None);
            } else if name == "aarch64-linux" || platforms.is_empty() {
                platforms.push(Some(name));
            }
        }
        Ok(Platforms(platforms))
    }
});

/// Reads AppStream data, plain or packed with gzip, and adds what it says to `listings`.
///
/// Its package names have to be those of nixpkgs, unless it is [`flathub`]. They are in the
/// [data for NixOS](https://github.com/snowfallorg/nixos-appstream-data), which `nix/catalog` uses.
pub fn read_appstream(data: impl Read, listings: &mut Listings) -> Result<(), Error> {
    read_appstream_of(data, Names::Nixpkgs, listings)
}

fn read_appstream_of(data: impl Read, names: Names, listings: &mut Listings) -> Result<(), Error> {
    let mut data = BufReader::with_capacity(64 * 1024, data);
    let packed = data
        .fill_buf()
        .map_err(quick_xml::Error::from)?
        .starts_with(&[0x1f, 0x8b]);
    if packed {
        let data = flate2::bufread::MultiGzDecoder::new(data);
        components(BufReader::new(data), names, listings)
    } else {
        components(data, names, listings)
    }
}

/// Where the longer text is among the `more` of an entry.
const ABOUT_AT: usize = 6;

/// The catalog of Flathub, from the AppStream data that it has for its apps. Their names are the IDs there. `time` is when the data was
/// made, in seconds since 1970.
pub fn flathub(data: impl Read, time: i64) -> Result<Vec<u8>, Error> {
    let mut listings = Listings::new();
    read_appstream_of(data, Names::Flathub, &mut listings)?;
    let mut draft = Draft::default();
    for (name, listing) in listings {
        let package = Package {
            name,
            version: listing.version.clone(),
            unfree: listing.unfree,
            ..Package::default()
        };
        let mut entry = entry(package, None, Some(&listing));
        // Its name has dots because it is an ID, and not because it is a part of something.
        entry.renown = Renown::App;
        entry.more[ABOUT_AT] = match listing.about == entry.found[3] {
            true => String::new(),
            false => listing.about.clone(),
        };
        draft.add(&entry);
    }
    draft.finish("", time).map_err(Error::TooLong)
}

/// Which of its names an app goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Names {
    Nixpkgs,
    /// The ID in `app/org.gimp.GIMP/x86_64/stable`.
    Flathub,
}

/// One app on its way. Only texts without a language count: they are the original ones, in English.
#[derive(Default)]
struct Component {
    package: String,
    kind: String,
    listing: Listing,
}

/// Adds what `&amp;` or `&#39;` stands for.
pub(crate) fn push_entity(text: &mut String, entity: &BytesRef) {
    if let Ok(Some(letter)) = entity.resolve_char_ref() {
        text.push(letter);
    } else {
        text.push_str(match &**entity {
            b"amp" => "&",
            b"lt" => "<",
            b"gt" => ">",
            b"quot" => "\"",
            b"apos" => "'",
            _ => " ",
        });
    }
}

fn components(data: impl BufRead, names: Names, listings: &mut Listings) -> Result<(), Error> {
    let mut reader = quick_xml::Reader::from_reader(data);
    let mut buffer = Vec::new();
    // The elements around the present one, inside of a component.
    let mut path: Vec<String> = Vec::new();
    let mut component: Option<Component> = None;
    let mut text = String::new();
    // Depth below which everything is in another language, or for something else.
    let mut skip: Option<usize> = None;
    let mut facts = (String::new(), String::new());
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer)? {
            Event::Start(element) => {
                let name = String::from_utf8_lossy(element.local_name().as_ref()).into_owned();
                if name == "component" && component.is_none() {
                    component = Some(Component {
                        kind: attribute(&element, "type"),
                        ..Component::default()
                    });
                    path.clear();
                    skip = None;
                    continue;
                }
                if name == "release"
                    && let Some(now) = &mut component
                    && now.listing.version.is_empty()
                {
                    now.listing.version = clean(&attribute(&element, "version"), 40);
                }
                // A stressed word is a part of its paragraph.
                if !in_paragraph(&path) {
                    text.clear();
                }
                path.push(name);
                let language = attribute(&element, "xml:lang");
                if skip.is_none() && !language.is_empty() && language != "en" && language != "C" {
                    skip = Some(path.len());
                }
                facts = (attribute(&element, "type"), attribute(&element, "width"));
            }
            Event::Empty(element) => {
                if element.local_name().as_ref() == b"release"
                    && let Some(now) = &mut component
                    && now.listing.version.is_empty()
                {
                    now.listing.version = clean(&attribute(&element, "version"), 40);
                }
            }
            Event::Text(part) if component.is_some() && skip.is_none() => {
                text.push_str(&String::from_utf8_lossy(&part));
            }
            Event::CData(part) if component.is_some() && skip.is_none() => {
                text.push_str(&String::from_utf8_lossy(&part));
            }
            Event::GeneralRef(entity) if component.is_some() && skip.is_none() => {
                push_entity(&mut text, &entity);
            }
            Event::End(_) => {
                let Some(now) = &mut component else { continue };
                if path.is_empty() {
                    if let Some(done) = component.take() {
                        take(done, listings);
                    }
                    continue;
                }
                if skip.is_none() {
                    now.hear(names, &path, &facts, &text);
                }
                if skip == Some(path.len()) {
                    skip = None;
                }
                path.pop();
                if !in_paragraph(&path) {
                    text.clear();
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

fn in_paragraph(path: &[String]) -> bool {
    path.iter().any(|name| name == "p")
}

fn attribute(element: &BytesStart, name: &str) -> String {
    let found = element.try_get_attribute(name).ok().flatten();
    found.map_or_else(String::new, |found| {
        String::from_utf8_lossy(&found.value).into_owned()
    })
}

impl Component {
    fn hear(
        &mut self,
        names: Names,
        path: &[String],
        (kind, width): &(String, String),
        text: &str,
    ) {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let listing = &mut self.listing;
        // The first one counts, wherever there are several.
        let set = |field: &mut String, value: String| {
            if field.is_empty() {
                *field = value;
            }
        };
        match path[..] {
            ["pkgname"] if names == Names::Nixpkgs => set(&mut self.package, clean(text, 200)),
            // Only what nearly everybody gets, and nothing for trying out.
            ["bundle"] if names == Names::Flathub => {
                let parts: Vec<&str> = text.trim().split('/').collect();
                if let ["app", id, _, "stable"] = parts[..] {
                    set(&mut self.package, clean(id, 200));
                }
            }
            ["project_license"] => listing.unfree = text.contains("proprietary"),
            ["name"] => set(&mut listing.title, clean(text, 60)),
            ["summary"] => set(&mut listing.summary, summary(text)),
            ["description", "p"] => set(&mut listing.about, clean(text, ABOUT)),
            ["developer", "name"] | ["developer_name"] => set(&mut listing.maker, clean(text, 60)),
            ["url"] if kind == "homepage" => set(&mut listing.homepage, web(text.trim())),
            ["icon"] if kind == "stock" => set(&mut listing.icon, file_name(text.trim())),
            ["icon"] if kind == "cached" && width == "64" => {
                set(&mut listing.picture, file_name(text.trim()));
            }
            ["keywords", "keyword"] => {
                let words = clean(text, 60);
                if listing.words.len() + words.len() < 200 {
                    listing.words.push(' ');
                    listing.words.push_str(&words);
                }
            }
            _ => {}
        }
    }
}

/// Some packages hold several apps, such as LibreOffice. The one that is called like the package speaks for it, and the
/// names of the others lead to it.
fn take(component: Component, listings: &mut Listings) {
    let Component {
        package,
        kind,
        mut listing,
    } = component;
    listing.has_window = kind == "desktop-application" || kind == "desktop";
    let is_app = listing.has_window || kind == "console-application";
    if !is_app || listing.title.is_empty() || !is_name(&package) {
        return;
    }
    let Some(before) = listings.get_mut(&package) else {
        listings.insert(package, listing);
        return;
    };
    let squeezed =
        |text: &str| -> String { fold(text).chars().filter(|c| c.is_alphanumeric()).collect() };
    let last = squeezed(package.rsplit('.').next().unwrap_or(&package));
    let is_named = |listing: &Listing| squeezed(&listing.title) == last;
    if is_named(&listing) && !is_named(before) {
        std::mem::swap(before, &mut listing);
    }
    if before.words.len() + listing.title.len() < 200 {
        before.words.push(' ');
        before.words.push_str(&listing.title);
    }
}
