//! What may be in the profile and in Firefox. The same rules count in both directions: a stranger can have written the file, and a website or an
//! extension what Firefox has.

use crate::key::{DOMA_KEYS, Key, Permission};
use crate::limits;
use crate::list;
use crate::value::{Container, Does, Engine, Extension, Value};
use doma_key_finder::Sure;
use std::fmt;
use url::Url;

/// Why something doesn't count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A preference that isn't on the closed list.
    NotTaken,
    /// A line that this Doma doesn't know.
    NoSuchLine,
    /// Firefox has no such choice.
    NoChoice,
    /// The entry lacks this, so it counts as not there.
    Lacks(&'static str),
    /// It says nothing before this is so.
    Until(&'static str),
    NoAddress,
    NotHttps,
    Password,
    Key,
    /// An address of an engine or a website without the place for the words.
    NoPlace(&'static str),
    NoSite,
    NoId,
    /// Neither a kind of file nor of link that somebody can choose for.
    NoKind,
    /// A path or a command and not the name of an app.
    NoApp,
    Folder,
    NoButton(&'static str),
    /// The add-on of Doma Keys.
    DomasOwn,
    TooLong,
    TooMany,
    /// Something in it isn't text.
    NoText,
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Why::NotTaken => "Doma doesn't take this setting along.",
            Why::NoSuchLine => "Doma doesn't know this line.",
            Why::NoChoice => "Firefox has no such choice.",
            Why::Lacks(what) => return write!(f, "It has no {what}."),
            Why::Until(what) => return write!(f, "It only counts while {what}."),
            Why::NoAddress => "It isn't an address that Doma can use here.",
            Why::NotHttps => "The address has to begin with https://.",
            Why::Password => "There is a name or a password in the address.",
            Why::Key => "There seems to be a key or a password in it.",
            Why::NoPlace(what) => return write!(f, "The address has no {what} in it."),
            Why::NoSite => "A website is written as https://example.org, without a path.",
            Why::NoId => "It isn't the ID of an extension.",
            Why::NoKind => "Nobody can choose for this kind of file or link.",
            Why::NoApp => "Only the name of a .desktop file can be there.",
            Why::Folder => {
                "The folder has to be in your home folder, as ~/Files, and none on the way may be hidden."
            }
            Why::NoButton(what) => return write!(f, "The row has no {what}."),
            Why::DomasOwn => "The system brings this one.",
            Why::TooLong => "It is too long.",
            Why::TooMany => "It has too many entries.",
            Why::NoText => "Something in it isn't text.",
        })
    }
}

impl std::error::Error for Why {}

/// Whether the profile may have this, and whether Doma may write it into Firefox.
pub fn check(key: &Key, value: &Value) -> Result<(), Why> {
    match (key, value) {
        (Key::Preference(name), value) => list::find(name).ok_or(Why::NotTaken)?.check(value),
        (Key::Theme, Value::Text(id)) => extension_id(id),
        (Key::MenuBar, Value::Flag(_)) => Ok(()),
        (Key::Zoom, Value::Number(30..=500)) => Ok(()),
        (Key::ToolbarVersion, Value::Number(1..=9999)) => Ok(()),
        (Key::Toolbar(row), Value::List(buttons)) => {
            row_of_buttons(buttons)?;
            let is_missing = |one: &&&str| !buttons.iter().any(|button| button == **one);
            match row.needs().iter().find(is_missing) {
                Some(missing) => Err(Why::NoButton(missing)),
                None => Ok(()),
            }
        }
        (Key::ToolbarKnown, Value::List(buttons)) => row_of_buttons(buttons),
        (Key::DefaultEngine, Value::Text(id)) => engine_id(id),
        (Key::EngineOrder, Value::List(ids)) => {
            is_short(ids.len(), limits::ENTRIES, Why::TooMany)?;
            ids.iter().try_for_each(|id| engine_id(id))
        }
        (Key::Engine(id), Value::Engine(one)) => {
            engine_id(id)?;
            engine(one)
        }
        (Key::Extension(id), Value::Extension(one)) => {
            extension_id(id)?;
            extension(one)
        }
        (Key::ContainerOrder, Value::Numbers(numbers)) => {
            is_short(numbers.len(), limits::ENTRIES, Why::TooMany)?;
            numbers
                .iter()
                .try_for_each(|number| container_number(*number))
        }
        (Key::Container(number), Value::Container(one)) => {
            container_number(*number)?;
            container(one)
        }
        (Key::Site(site, permission), Value::Site(rule)) => {
            origin(site)?;
            let has = Permission::number(*permission, *rule);
            has.map(|_| ()).ok_or(Why::NoChoice)
        }
        (Key::File(kind), Value::Kind(handler)) => {
            let is_token = |text: &str| {
                let mut letters = text.bytes();
                let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&c);
                (1..=127).contains(&text.len()) && letters.all(is_fine)
            };
            let is_kind = kind
                .split_once('/')
                .is_some_and(|(one, other)| is_token(one) && is_token(other));
            is_kind.then_some(()).ok_or(Why::NoKind)?;
            if handler.endings.len() > limits::LIST {
                return Err(Why::TooMany);
            }
            let is_ending = |one: &String| {
                let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"_+-.".contains(&c);
                (1..=20).contains(&one.len()) && one.bytes().all(is_fine)
            };
            let are_fine = handler.endings.iter().all(is_ending);
            are_fine.then_some(()).ok_or(Why::NoText)?;
            does(&handler.does)
        }
        (Key::Link(kind), Value::Kind(handler)) => {
            // What Firefox does itself, and what could run something in it.
            let never = [
                "about",
                "blob",
                "chrome",
                "data",
                "file",
                "ftp",
                "http",
                "https",
                "jar",
                "javascript",
                "moz-extension",
                "resource",
                "view-source",
            ];
            let is_fine =
                |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"+.-".contains(&c);
            let is_kind = kind.starts_with(|c: char| c.is_ascii_lowercase())
                && kind.len() <= limits::NAME
                && kind.bytes().all(is_fine)
                && !never.contains(&kind.as_str());
            is_kind.then_some(()).ok_or(Why::NoKind)?;
            does(&handler.does)
        }
        _ => Err(Why::NoChoice),
    }
}

fn is_short(length: usize, most: usize, why: Why) -> Result<(), Why> {
    (length <= most).then_some(()).ok_or(why)
}

/// Text on one line that shows what it says.
pub(crate) fn plain_text(text: &str, most: usize) -> Result<(), Why> {
    is_short(text.len(), most, Why::TooLong)?;
    // What turns the words around it could make one address look like another.
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    };
    (!text.contains(is_odd)).then_some(()).ok_or(Why::NoText)
}

/// Whether a text that is going to be in an open file has a key or a password in it.
pub fn no_key(text: &str) -> Result<(), Why> {
    // Where the words of a search go makes it look like an example, and then a key beside it would go unseen.
    let text = text
        .replace("{searchTerms}", "words")
        .replace("%s", "words");
    let found = doma_key_finder::find("firefox.toml", text.as_bytes());
    let is_one = found.iter().any(|one| one.sure > Sure::Unsure);
    (!is_one).then_some(()).ok_or(Why::Key)
}

fn name(text: &str) -> Result<(), Why> {
    if text.trim().is_empty() {
        return Err(Why::Lacks("name"));
    }
    is_short(text.chars().count(), limits::NAME, Why::TooLong)?;
    plain_text(text, 4 * limits::NAME)?;
    no_key(text)
}

/// Reads an address as Firefox does. It has one of these schemes and a computer, and nothing in it that is secret.
pub fn address(text: &str, schemes: &[&str]) -> Result<Url, Why> {
    plain_text(text, limits::ADDRESS)?;
    let url = Url::parse(text).map_err(|_| Why::NoAddress)?;
    if !schemes.contains(&url.scheme()) {
        return Err(match schemes {
            ["https"] => Why::NotHttps,
            _ => Why::NoAddress,
        });
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(Why::NoAddress);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Why::Password);
    }
    no_key(text)?;
    Ok(url)
}

fn address_with(text: &str, place: &'static str) -> Result<(), Why> {
    // Not in the name of the computer. Whoever types the words would choose where they go.
    let url = address(&text.replace(place, "words"), &["https"])?;
    let start = text.find(place).ok_or(Why::NoPlace(place))?;
    let host = url.host_str().unwrap_or_default();
    let is_behind = text.find(host).is_some_and(|at| at + host.len() <= start);
    is_behind.then_some(()).ok_or(Why::NoAddress)?;
    no_key(text)
}

/// The site of a permission, as Firefox writes it: `https://meet.example`, with a port if it isn't the usual one.
pub fn origin(text: &str) -> Result<(), Why> {
    is_short(text.len(), limits::ADDRESS, Why::TooLong)?;
    let url = Url::parse(text).map_err(|_| Why::NoSite)?;
    // `^` stands before what belongs to a container or a private window, and a file means all files.
    let is_one = ["https", "http"].contains(&url.scheme())
        && url.host_str().is_some_and(|host| !host.contains('^'))
        && url.origin().ascii_serialization() == text;
    is_one.then_some(()).ok_or(Why::NoSite)
}

/// `{4853d046-c5a3-436b-bc36-220fd935ee1d}` or `uBlock0@raymondhill.net`, by the rule of addons.mozilla.org. It becomes the name of a file.
pub fn extension_id(id: &str) -> Result<(), Why> {
    if id == DOMA_KEYS {
        return Err(Why::DomasOwn);
    }
    let is_mail = |id: &str| {
        let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"-._".contains(&c);
        id.split_once('@').is_some_and(|(name, place)| {
            name.bytes().all(is_fine) && !place.is_empty() && place.bytes().all(is_fine)
        })
    };
    let braces = id.strip_prefix('{').and_then(|id| id.strip_suffix('}'));
    let is_one = id.len() <= limits::NAME && (braces.is_some_and(is_uuid) || is_mail(id));
    // A dot in front would hide the file.
    let is_one = is_one && !id.starts_with(['.', '-']);
    is_one.then_some(()).ok_or(Why::NoId)
}

/// Firefox gives an engine that somebody adds such an ID, and its own ones a word.
pub fn is_uuid(id: &str) -> bool {
    let lengths = [8, 4, 4, 4, 12];
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == lengths.len()
        && parts.iter().zip(lengths).all(|(part, length)| {
            part.len() == length && part.bytes().all(|c| c.is_ascii_hexdigit())
        })
}

fn engine_id(id: &str) -> Result<(), Why> {
    let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"-._@".contains(&c);
    let is_one = (1..=limits::NAME).contains(&id.len()) && id.bytes().all(is_fine);
    is_one.then_some(()).ok_or(Why::NoText)
}

fn engine(one: &Engine) -> Result<(), Why> {
    if let Some(own) = &one.own {
        name(&own.name)?;
        if own.url.is_empty() {
            return Err(Why::Lacks("url"));
        }
        address_with(&own.url, "{searchTerms}")?;
        if let Some(suggestions) = &own.suggestions {
            address_with(suggestions, "{searchTerms}")?;
        }
    }
    match &one.keyword {
        Some(keyword) => name(keyword),
        None => Ok(()),
    }
}

fn extension(one: &Extension) -> Result<(), Why> {
    name(&one.name)?;
    is_short(one.shortcuts.len(), limits::LIST, Why::TooMany)?;
    one.shortcuts.iter().try_for_each(|(command, keys)| {
        name(command)?;
        // `Ctrl+Alt+U`, or nothing.
        let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"+, ".contains(&c);
        let is_one = keys.len() <= 60 && keys.bytes().all(is_fine);
        is_one.then_some(()).ok_or(Why::NoChoice)
    })
}

/// The colors that Firefox shows. It takes others without a word and shows none.
pub const COLORS: [&str; 10] = [
    "gray", "yellow", "orange", "red", "pink", "purple", "violet", "blue", "cyan", "green",
];

pub const ICONS: [&str; 14] = [
    "fingerprint",
    "briefcase",
    "dollar",
    "cart",
    "vacation",
    "gift",
    "food",
    "fruit",
    "pet",
    "tree",
    "chill",
    "circle",
    "fence",
    "robot",
];

fn container_number(number: u32) -> Result<(), Why> {
    // Firefox has 5 and the last one for itself.
    let is_one = number != 0 && number != 5 && number < 1 << 31;
    is_one.then_some(()).ok_or(Why::NoChoice)
}

fn container(one: &Container) -> Result<(), Why> {
    let Container::Here {
        name: title,
        color,
        icon,
    } = one
    else {
        return Ok(());
    };
    name(title)?;
    let has_color =
        COLORS.contains(&color.as_str()) || ["turquoise", "toolbar"].contains(&color.as_str());
    let has_icon = ICONS.contains(&icon.as_str());
    (has_color && has_icon).then_some(()).ok_or(Why::NoChoice)
}

fn does(does: &Does) -> Result<(), Why> {
    match does {
        Does::Save | Does::Ask | Does::Firefox | Does::System => Ok(()),
        Does::App(app) => app_file(app),
        Does::Website { name: title, url } => {
            name(title)?;
            address_with(url, "%s")
        }
    }
}

/// `org.gimp.GIMP.desktop`: a name and no path, so it can only be an app that is installed.
fn app_file(app: &str) -> Result<(), Why> {
    let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"-._+@".contains(&c);
    let is_one = app.strip_suffix(".desktop").is_some_and(|name| {
        !name.is_empty() && !name.starts_with(['.', '-']) && name.bytes().all(is_fine)
    });
    (is_one && app.len() <= limits::NAME)
        .then_some(())
        .ok_or(Why::NoApp)
}

fn row_of_buttons(buttons: &[String]) -> Result<(), Why> {
    is_short(buttons.len(), limits::LIST, Why::TooMany)?;
    let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"-_.@{}".contains(&c);
    for (at, button) in buttons.iter().enumerate() {
        if button.is_empty() || button.len() > limits::NAME + 20 || !button.bytes().all(is_fine) {
            return Err(Why::NoText);
        }
        let is_space = ["spring", "spacer", "separator"].contains(&button.as_str());
        if !is_space && buttons[..at].contains(button) {
            return Err(Why::NoChoice);
        }
    }
    Ok(())
}

/// A folder for downloads, as `~/Files`.
pub(crate) fn folder(text: &str) -> Result<(), Why> {
    is_short(text.len(), limits::ADDRESS, Why::TooLong)?;
    let is_fine = |part: &str| !part.is_empty() && !part.starts_with('.');
    let is_one = text
        .strip_prefix("~/")
        .is_some_and(|below| below.split('/').all(is_fine));
    is_one.then_some(()).ok_or(Why::Folder)?;
    no_key(text)
}

pub(crate) fn languages(text: &str) -> Result<(), Why> {
    let is_one = |code: &str| {
        let is_fine = |c: u8| c.is_ascii_alphanumeric() || c == b'-';
        (1..=35).contains(&code.len()) && code.bytes().all(is_fine)
    };
    let all = text.split(',').map(str::trim);
    all.clone().all(is_one).then_some(()).ok_or(Why::NoChoice)
}

pub(crate) fn is_font(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= limits::NAME
}

/// The name of a computer, a number, or a network such as `10.0.0.0/8` and `.example.org`.
pub(crate) fn is_host(text: &str) -> bool {
    let is_fine = |c: u8| c.is_ascii_alphanumeric() || b"-._:/*[]".contains(&c);
    (1..=255).contains(&text.len()) && text.bytes().all(is_fine) && !text.contains("//")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Row;
    use crate::value::{ExtensionKind, Handler, OwnEngine, Rule};

    fn own(url: &str) -> Value {
        Value::Engine(Engine {
            own: Some(OwnEngine {
                name: "Doma docs".into(),
                url: url.into(),
                suggestions: None,
            }),
            ..Engine::default()
        })
    }

    #[test]
    fn an_engine_searches_only_where_it_says() {
        let key = Key::Engine("ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e".into());
        let is = |url: &str| check(&key, &own(url));
        assert_eq!(is("https://docs.example/find?q={searchTerms}"), Ok(()));
        assert_eq!(is("https://docs.example/{searchTerms}"), Ok(()));
        assert_eq!(
            is("http://docs.example/find?q={searchTerms}"),
            Err(Why::NotHttps)
        );
        assert_eq!(
            is("https://docs.example/find"),
            Err(Why::NoPlace("{searchTerms}"))
        );
        assert_eq!(
            is("https://{searchTerms}.docs.example/"),
            Err(Why::NoAddress)
        );
        assert_eq!(
            is("https://me:secret@docs.example/?q={searchTerms}"),
            Err(Why::Password)
        );
        assert_eq!(is("javascript:alert({searchTerms})"), Err(Why::NotHttps));
        assert_eq!(is(""), Err(Why::Lacks("url")));
    }

    #[test]
    fn a_key_gets_into_no_profile() {
        let key = doma_key_finder::fake::github(1);
        let engine = Key::Engine("ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e".into());
        let url = format!("https://docs.example/?token={key}&q={{searchTerms}}");
        assert_eq!(check(&engine, &own(&url)), Err(Why::Key));
        let home = Key::preference(list::HOME_PAGE);
        let page = Value::Text(format!("https://example.org/{key}"));
        assert_eq!(check(&home, &page), Err(Why::Key));
        assert_eq!(
            no_key("https://example.org/a/quite-long-title-of-a-page-12"),
            Ok(())
        );
    }

    #[test]
    fn a_site_is_its_origin_and_nothing_else() {
        for fine in [
            "https://meet.example",
            "http://meet.example",
            "https://maps.example:8443",
            "https://xn--mnchen-3ya.example",
            "http://[::1]:8080",
        ] {
            assert_eq!(origin(fine), Ok(()), "{fine}");
        }
        for wrong in [
            "https://meet.example/",
            "https://meet.example/room",
            "https://Meet.example",
            "https://meet.example:443",
            "https://me@meet.example",
            "https://meet.example^userContextId=2",
            "file://UNIVERSAL_FILE_URI_ORIGIN",
            "file:///",
            "moz-extension://a",
            "meet.example",
            "https://münchen.example",
            "",
        ] {
            assert_eq!(origin(wrong), Err(Why::NoSite), "{wrong}");
        }
    }

    #[test]
    fn an_id_is_the_name_of_a_file_and_no_way_out() {
        for fine in [
            "uBlock0@raymondhill.net",
            "{4853d046-c5a3-436b-bc36-220fd935ee1d}",
            "@testpilot-containers",
            "firefox-compact-dark@mozilla.org",
        ] {
            assert_eq!(extension_id(fine), Ok(()), "{fine}");
        }
        for wrong in [
            "", "a", "a@", "../a@b", "a/b@c", ".a@b", "{4853}", "a@b@c", "a b@c",
        ] {
            assert_eq!(extension_id(wrong), Err(Why::NoId), "{wrong}");
        }
        assert_eq!(extension_id(DOMA_KEYS), Err(Why::DomasOwn));
    }

    #[test]
    fn a_kind_of_file_opens_with_an_app_and_no_program() {
        let with = |does| {
            Value::Kind(Handler {
                does,
                endings: vec!["csv".into()],
            })
        };
        let csv = Key::File("text/csv".into());
        let app = |app: &str| check(&csv, &with(Does::App(app.into())));
        assert_eq!(app("doma-notepad.desktop"), Ok(()));
        for wrong in [
            "/bin/sh",
            "sh -c x.desktop",
            "../x.desktop",
            ".x.desktop",
            "sh",
            ".desktop",
        ] {
            assert_eq!(app(wrong), Err(Why::NoApp), "{wrong}");
        }
        for wrong in ["../../etc/passwd", "text", "text/", "a/b/c", "a b/c"] {
            let key = Key::File(wrong.into());
            assert_eq!(check(&key, &with(Does::Save)), Err(Why::NoKind), "{wrong}");
        }
        let site = |url: &str| {
            let does = Does::Website {
                name: "Gmail".into(),
                url: url.into(),
            };
            check(&Key::Link("mailto".into()), &with(does))
        };
        assert_eq!(
            site("https://mail.google.com/mail/?extsrc=mailto&url=%s"),
            Ok(())
        );
        assert_eq!(site("http://mail.example/?url=%s"), Err(Why::NotHttps));
        assert_eq!(site("https://mail.example/"), Err(Why::NoPlace("%s")));
        for wrong in ["https", "javascript", "file", "MAILTO", "a b", ""] {
            let key = Key::Link(wrong.into());
            assert_eq!(check(&key, &with(Does::Ask)), Err(Why::NoKind), "{wrong}");
        }
    }

    #[test]
    fn a_row_has_what_firefox_would_put_back() {
        let row = |buttons: &[&str]| {
            let buttons = buttons.iter().map(|one| one.to_string()).collect();
            check(&Key::Toolbar(Row::NavBar), &Value::List(buttons))
        };
        let whole = [
            "back-button",
            "forward-button",
            "spring",
            "urlbar-container",
            "spring",
            "unified-extensions-button",
        ];
        assert_eq!(row(&whole), Ok(()));
        assert_eq!(row(&whole[1..]), Err(Why::NoButton("back-button")));
        assert_eq!(row(&["back-button", "back-button"]), Err(Why::NoChoice));
        assert_eq!(row(&["a b"]), Err(Why::NoText));
    }

    #[test]
    fn a_container_has_a_number_and_a_look_that_firefox_shows() {
        let here = |name: &str, color: &str, icon: &str| {
            Value::Container(Container::Here {
                name: name.into(),
                color: color.into(),
                icon: icon.into(),
            })
        };
        let fine = here("Work", "purple", "briefcase");
        assert_eq!(check(&Key::Container(6), &fine), Ok(()));
        for number in [0, 5, u32::MAX] {
            assert_eq!(
                check(&Key::Container(number), &fine),
                Err(Why::NoChoice),
                "{number}"
            );
        }
        let key = Key::Container(6);
        assert_eq!(
            check(&key, &here("", "red", "tree")),
            Err(Why::Lacks("name"))
        );
        assert_eq!(
            check(&key, &here("x", "pinkish", "tree")),
            Err(Why::NoChoice)
        );
        assert_eq!(
            check(&key, &here(&"x".repeat(300_000), "red", "tree")),
            Err(Why::TooLong)
        );
        assert_eq!(
            check(&key, &here("a\u{202e}b", "red", "tree")),
            Err(Why::NoText)
        );
    }

    #[test]
    fn a_value_of_another_kind_is_none() {
        let theme = Value::Text("a@b".into());
        assert_eq!(check(&Key::Theme, &theme), Ok(()));
        assert_eq!(check(&Key::Zoom, &theme), Err(Why::NoChoice));
        assert_eq!(check(&Key::Zoom, &Value::Number(1000)), Err(Why::NoChoice));
        let site = Key::Site("https://a.example".into(), Permission::PopUps);
        assert_eq!(check(&site, &Value::Site(Rule::Allow)), Ok(()));
        assert_eq!(check(&site, &Value::Site(Rule::Block)), Err(Why::NoChoice));
        let unknown = Key::preference("browser.backup.location");
        assert_eq!(
            check(&unknown, &Value::Text("~/x".into())),
            Err(Why::NotTaken)
        );
        let extension = Value::Extension(Extension {
            name: "x".into(),
            kind: ExtensionKind::Theme,
            ..Extension::default()
        });
        assert_eq!(check(&Key::Extension("a@b".into()), &extension), Ok(()));
        assert_eq!(check(&Key::Container(6), &extension), Err(Why::NoChoice));
    }
}
