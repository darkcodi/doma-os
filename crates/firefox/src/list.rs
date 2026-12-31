//! The closed list: which preferences of Firefox Doma takes along, and everything that has to be decided about each. A name that isn't on it
//! gets into no profile and into no Firefox.
//!
//! It is `data/preferences.tsv`, with the fonts of `data/fonts.tsv`: `<group>` in a name stands for each group of languages. The columns:
//!
//! | Column | Means |
//! | --- | --- |
//! | `name` | As in `about:config` |
//! | `class` | `choice`, or `part` for one of the 21 parts of tracking protection, which counts only while [`CATEGORY`] is `custom` |
//! | `default` | As Firefox comes **with Doma** (`nix/firefox/default.nix`), so not always Mozilla's. `empty`: an empty text. `none`: there is none. `any`: it depends on the computer, so each line counts as a choice |
//! | `kind` | What it can be, and the words for it, see [`Kind`] |
//! | `opens` | [What has to be asked about](Opens). **Each line needs a decision**, and without one the list can't be read |
//! | `with` | [What Firefox writes with it](Preference::along) |
//! | `label` | What Firefox calls it. For a switch, what is true when it is on |
//! | `section` | Where it is on the settings page |

use crate::check::{Why, address, is_font, is_host, languages, no_key, plain_text};
use crate::limits;
use crate::value::Value;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Standard, Strict or Custom. The [parts](Preference::is_part) belong to it.
pub const CATEGORY: &str = "browser.contentblocking.category";
/// The other way round than all others: once Firefox has [its mark](CLEARING_MARK), no line means `false`, and `true` is as it comes.
pub const CLEAR_FORMS: &str = "privacy.clearOnShutdown_v2.formdata";
/// Without it, Firefox writes the five `privacy.clearOnShutdown_v2.*` anew when it ends, with cookies and history on.
pub const CLEARING_MARK: &str = "privacy.sanitize.clearOnShutdown.hasMigratedToNewPrefs3";
pub const HOME_PAGE: &str = "browser.startup.homepage";
/// As `~/Files`, wherever the home folder is.
pub const DOWNLOAD_FOLDER: &str = "browser.download.dir";
/// Whether [`DOWNLOAD_FOLDER`] counts: 2.
pub const DOWNLOAD_PLACE: &str = "browser.download.folderList";
pub const VERTICAL_TABS: &str = "sidebar.verticalTabs";
/// Never touched by a visit.
pub const USE_CONTAINERS: &str = "privacy.userContext.enabled";
/// **Block AI enhancements.** While it says `blocked`, that also counts for each [feature](is_ai_feature) without a line of its own.
pub const AI_SWITCH: &str = "browser.ai.control.default";
const AI: &str = "browser.ai.control.";

/// What a new version of Firefox rewrites by itself at its first start. If `browser.migration.version` is another one than at the last look,
/// a difference in these is no click.
pub const REWRITTEN_BY_UPDATES: &[&str] = &[
    "browser.ctrlTab.sortByRecentlyUsed",
    "browser.search.separatePrivateDefault.enabled",
    "browser.urlbar.suggest.topsites",
    "general.smoothScroll",
    "network.proxy.type",
    "network.proxy.http",
    "network.proxy.http_port",
    "network.proxy.share_proxy_settings",
    "network.proxy.ssl",
    "network.proxy.ssl_port",
    "network.proxy.socks",
    "network.proxy.socks_port",
    "network.proxy.socks_version",
    "network.proxy.socks_remote_dns",
    "network.proxy.socks5_remote_dns",
    "network.proxy.no_proxies_on",
    "network.proxy.autoconfig_url",
    "sidebar.verticalTabs",
];

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preference {
    pub name: String,
    is_part: bool,
    default: Usual,
    pub kind: Kind,
    pub opens: Opens,
    with: Vec<With>,
    pub label: String,
    pub section: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Usual {
    Is(Value),
    None,
    Any,
}

/// What a preference can be. In the list, behind each number or word of a choice can stand what it means: `=on` and `=off` make a switch
/// of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// `flag`, and `flag!` if the switch on the page is on while this is `false`.
    Flag {
        on: bool,
    },
    /// `number 0=Dark,1=Light` or `number 9-72`
    Number(Vec<(i64, i64, Option<String>)>),
    /// `word strict=Strict,custom=Custom`
    Word(Vec<(String, String)>),
    /// `#rrggbb`
    Color,
    /// `de,en-US`
    Languages,
    Font,
    /// The home page: addresses with `|` between.
    Pages,
    /// `https://` or `http://`, or nothing.
    Address,
    /// Only `https://`, or nothing.
    Https,
    /// The name of a computer, or nothing.
    Host,
    /// Names and networks with `,` between.
    Hosts,
    /// As `~/Files`: no hidden one, and nothing outside of the home folder.
    Folder,
    Text,
}

/// Which change of a preference has to be asked about. It depends on where the change leads, and never only on the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opens {
    /// `no`: nothing that it can be lets anybody in.
    No,
    /// `any`: each change, also the one back to how Firefox comes.
    Any,
    /// `set`: each one that names something.
    Set,
    /// `to 0,3`: only one to these.
    To(Vec<Value>),
    /// `unless strict`: only one to something else.
    Unless(Vec<Value>),
    /// `pages`: each address that wasn't in it before.
    Pages,
}

/// Another line in `prefs.js` that belongs to this one. In the list: `NAME=VALUE` or `WHEN:NAME=VALUE`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct With {
    when: Option<Value>,
    name: String,
    /// `None`: the same as this one. In the list: `same`.
    value: Option<Value>,
}

/// The value of a preference for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    On,
    Off,
    /// Whatever it is. A stranger can have chosen it.
    Is(String),
    Nothing,
}

static LIST: LazyLock<Vec<Preference>> = LazyLock::new(|| {
    let list = include_str!("../data/preferences.tsv");
    let fonts = include_str!("../data/fonts.tsv");
    parse(list, fonts).expect("the list is a part of Doma, and a test reads it")
});

static NAMES: LazyLock<BTreeMap<&'static str, &'static Preference>> =
    LazyLock::new(|| LIST.iter().map(|one| (one.name.as_str(), one)).collect());

/// All of the list, in the order of the settings page.
pub fn all() -> &'static [Preference] {
    &LIST
}

/// `None`: Doma leaves it alone.
pub fn find(name: &str) -> Option<&'static Preference> {
    NAMES.get(name).copied()
}

/// The 21 parts of tracking protection. They have to be written whenever [`CATEGORY`] changes, with a value or without a line.
pub fn parts() -> impl Iterator<Item = &'static Preference> {
    LIST.iter().filter(|one| one.is_part)
}

/// Whether this is the switch of one AI feature, and not [that for all of them](AI_SWITCH).
pub fn is_ai_feature(name: &str) -> bool {
    name.starts_with(AI) && name != AI_SWITCH
}

impl Preference {
    pub fn is_part(&self) -> bool {
        self.is_part
    }

    /// As Firefox comes with Doma. `None`: nothing, or nobody can say.
    pub fn default(&self) -> Option<&Value> {
        match &self.default {
            Usual::Is(value) => Some(value),
            Usual::None | Usual::Any => None,
        }
    }

    /// Whether a line with this value says no more than no line.
    pub fn is_usual(&self, value: &Value) -> bool {
        let is = |text: &str| *value == Value::Text(text.into());
        self.default() == Some(value)
            // Firefox writes one word after the switch for all of it, and another one before.
            || self.name.starts_with(AI) && is("available")
            // This is what it writes for "none" in the field for another provider.
            || self.kind == Kind::Https && is(" ")
            // Firefox writes these two while somebody uses it.
            || self.name == "signon.firefoxRelay.feature" && (is("offered") || is("enabled"))
    }

    /// Whether somebody has let this one through again after they have [blocked all of them](AI_SWITCH). Only then it says more than no line.
    pub fn is_let_through(&self, value: &Value) -> bool {
        is_ai_feature(&self.name) && *value == Value::Text("available".into())
    }

    /// Whether Firefox has such a choice, and the profile may have it.
    pub fn check(&self, value: &Value) -> Result<(), Why> {
        // No provider, and no file has that.
        if self.is_usual(value) {
            return Ok(());
        }
        match (&self.kind, value) {
            (Kind::Flag { .. }, Value::Flag(_)) => Ok(()),
            (Kind::Number(spans), Value::Number(number)) => {
                let is_in = |(from, to, _): &(i64, i64, _)| (*from..=*to).contains(number);
                spans.iter().any(is_in).then_some(()).ok_or(Why::NoChoice)
            }
            (Kind::Word(words), Value::Text(text)) => {
                let is_one = words.iter().any(|(word, _)| word == text);
                is_one.then_some(()).ok_or(Why::NoChoice)
            }
            (Kind::Flag { .. } | Kind::Number(_), _) | (Kind::Word(_), _) => Err(Why::NoChoice),
            (kind, Value::Text(text)) => {
                if text.is_empty() {
                    return Ok(());
                }
                plain_text(text, limits::ADDRESS)?;
                match kind {
                    Kind::Color => {
                        let digits = text.strip_prefix('#').unwrap_or_default();
                        let is_one =
                            digits.len() == 6 && digits.bytes().all(|c| c.is_ascii_hexdigit());
                        is_one.then_some(()).ok_or(Why::NoChoice)
                    }
                    Kind::Languages => languages(text),
                    Kind::Font => is_font(text).then_some(()).ok_or(Why::NoChoice),
                    Kind::Pages => pages(text).try_for_each(|page| match page {
                        page if is_own_page(page) => Ok(()),
                        page => address(page, &["https", "http"]).map(|_| ()),
                    }),
                    Kind::Address => address(text, &["https", "http"]).map(|_| ()),
                    Kind::Https => address(text, &["https"]).map(|_| ()),
                    Kind::Host => is_host(text).then_some(()).ok_or(Why::NoAddress),
                    Kind::Hosts => {
                        let mut hosts = text.split([',', ' ']).filter(|one| !one.is_empty());
                        hosts.all(is_host).then_some(()).ok_or(Why::NoAddress)
                    }
                    Kind::Folder => crate::check::folder(text),
                    _ => no_key(text),
                }
            }
            _ => Err(Why::NoChoice),
        }
    }

    /// Whether this has to be asked about. `None`: as Firefox comes with Doma.
    pub fn opens(&self, old: Option<&Value>, new: Option<&Value>) -> bool {
        let usual = |value: Option<&Value>| match value {
            Some(value) if !self.is_usual(value) => Some(value.clone()),
            _ => self.default().cloned(),
        };
        let (old, new) = (usual(old), usual(new));
        if old == new {
            return false;
        }
        match &self.opens {
            Opens::No => false,
            Opens::Any => true,
            Opens::Set => new.is_some_and(|new| new != Value::Text(String::new())),
            Opens::To(these) => new.is_some_and(|new| these.contains(&new)),
            Opens::Unless(these) => !new.is_some_and(|new| these.contains(&new)),
            Opens::Pages => !self.new_pages(old.as_ref(), new.as_ref()).is_empty(),
        }
    }

    /// The addresses of the home page that weren't in it before and that aren't Firefox's own.
    pub fn new_pages(&self, old: Option<&Value>, new: Option<&Value>) -> Vec<String> {
        let of = |value: Option<&Value>| -> Vec<String> {
            match value {
                Some(Value::Text(text)) => pages(text).map(String::from).collect(),
                _ => Vec::new(),
            }
        };
        let old = of(old);
        let mut new = of(new);
        new.retain(|page| !is_own_page(page) && !old.contains(page));
        new
    }

    /// The other lines of `prefs.js` that a click on this one writes, too, or takes away (`None`). `value` is what the profile has for it.
    ///
    /// - **Writing:** all of these go along. A name that is on the list itself and that the profile has a value for keeps that value.
    /// - **Reading:** a line that is exactly like one of these is no choice of its own.
    pub fn along(&self, value: Option<&Value>) -> Vec<(&str, Option<Value>)> {
        let with = self.with.iter().map(|with| {
            let line = match (&with.when, &with.value) {
                (None, None) => value.cloned(),
                // Such a mark stays for good, also when the choice is gone.
                (None, line) => line.clone(),
                (Some(when), line) if value == Some(when) => line.clone(),
                (Some(_), _) => None,
            };
            (with.name.as_str(), line)
        });
        with.collect()
    }

    pub fn says(&self, value: Option<&Value>) -> Said {
        let in_words = |words: &str| match words {
            "on" => Said::On,
            "off" => Said::Off,
            words => Said::Is(words.into()),
        };
        match (&self.kind, value.or(self.default())) {
            (Kind::Flag { on }, Some(Value::Flag(is))) if is == on => Said::On,
            (Kind::Flag { .. }, Some(Value::Flag(_))) => Said::Off,
            (Kind::Number(spans), Some(Value::Number(number))) => {
                let is_in = |(from, to, _): &&(i64, i64, _)| (*from..=*to).contains(number);
                match spans.iter().find(is_in) {
                    Some((_, _, Some(words))) => in_words(words),
                    _ => Said::Is(number.to_string()),
                }
            }
            (Kind::Word(words), Some(Value::Text(text))) => {
                match words.iter().find(|(word, _)| word == text) {
                    Some((_, words)) => in_words(words),
                    None => Said::Is(text.clone()),
                }
            }
            (_, Some(Value::Text(text))) if !text.trim().is_empty() => Said::Is(text.clone()),
            _ => Said::Nothing,
        }
    }
}

fn pages(text: &str) -> impl Iterator<Item = &str> {
    text.split('|')
        .map(str::trim)
        .filter(|page| !page.is_empty())
}

/// What Firefox itself writes for its own pages. No other address of these kinds is let through.
fn is_own_page(page: &str) -> bool {
    [
        "about:home",
        "about:newtab",
        "about:blank",
        "chrome://browser/content/blanktab.html",
    ]
    .contains(&page)
}

fn lines(text: &str) -> impl Iterator<Item = Vec<&str>> {
    let lines = text.lines().filter(|line| !line.starts_with('#'));
    lines.skip(1).map(|line| line.split('\t').collect())
}

fn parse(list: &str, fonts: &str) -> Result<Vec<Preference>, String> {
    let mut all = Vec::new();
    for line in lines(list) {
        if !line[0].contains("<group>") {
            all.push(preference(&line).map_err(|why| format!("{}: {why}", line[0]))?);
            continue;
        }
        for font in lines(fonts) {
            let [group, name, default, monospace, minimum] = font[..] else {
                return Err(format!("{font:?} has no five columns"));
            };
            let filled: Vec<String> = line
                .iter()
                .map(|cell| {
                    cell.replace("<group>", group)
                        .replace("<Group>", name)
                        .replace("<default>", default)
                        .replace("<monospace>", monospace)
                        .replace("<minimum>", minimum)
                })
                .collect();
            let filled: Vec<&str> = filled.iter().map(String::as_str).collect();
            all.push(preference(&filled).map_err(|why| format!("{}: {why}", filled[0]))?);
        }
    }
    Ok(all)
}

fn preference(line: &[&str]) -> Result<Preference, String> {
    let [name, class, default, kind, opens, with, label, section] = line else {
        return Err(format!("it has {} columns and not 8", line.len()));
    };
    let is_part = match *class {
        "choice" => false,
        "part" => true,
        other => return Err(format!("no class {other:?}")),
    };
    let kind = Kind::parse(kind)?;
    let default = match *default {
        "any" => Usual::Any,
        "none" => Usual::None,
        "empty" => Usual::Is(Value::Text(String::new())),
        text => Usual::Is(kind.value(text)?),
    };
    let opens = match opens.split_once(' ').unwrap_or((opens, "")) {
        ("no", "") => Opens::No,
        ("any", "") => Opens::Any,
        ("set", "") => Opens::Set,
        ("pages", "") => Opens::Pages,
        ("to", these) => Opens::To(kind.values(these)?),
        ("unless", these) => Opens::Unless(kind.values(these)?),
        _ => return Err(format!("nobody has decided what it opens: {opens:?}")),
    };
    let with = match *with {
        "-" => Vec::new(),
        with => with
            .split(';')
            .map(|one| With::parse(one, &kind))
            .collect::<Result<_, _>>()?,
    };
    if label.is_empty() || section.is_empty() {
        return Err("it has no words".into());
    }
    let one = Preference {
        name: name.to_string(),
        is_part,
        default,
        kind,
        opens,
        with,
        label: label.to_string(),
        section: section.to_string(),
    };
    match one.default().map(|default| one.check(default)) {
        Some(Err(_)) => Err("its default is none of its choices".into()),
        _ => Ok(one),
    }
}

impl Kind {
    fn parse(text: &str) -> Result<Kind, String> {
        let (kind, choices) = text.split_once(' ').unwrap_or((text, ""));
        Ok(match (kind, choices) {
            ("flag", "") => Kind::Flag { on: true },
            ("flag!", "") => Kind::Flag { on: false },
            ("number", choices) => {
                let spans = choices.split(',').map(|choice| {
                    let (span, words) = match choice.split_once('=') {
                        Some((span, words)) => (span, Some(words.to_string())),
                        None => (choice, None),
                    };
                    let number = |text: &str| text.parse::<i64>().ok();
                    let (from, to) = match (number(span), span.split_once('-')) {
                        (Some(one), _) => (Some(one), Some(one)),
                        (None, Some((from, to))) => (number(from), number(to)),
                        (None, None) => (None, None),
                    };
                    match (from, to) {
                        (Some(from), Some(to)) => Ok((from, to, words)),
                        _ => Err(format!("no number {span:?}")),
                    }
                });
                Kind::Number(spans.collect::<Result<_, _>>()?)
            }
            ("word", choices) => {
                let words = choices.split(',').map(|choice| {
                    let (word, words) = choice.split_once('=').ok_or("a word needs words")?;
                    Ok((word.to_string(), words.to_string()))
                });
                Kind::Word(words.collect::<Result<_, String>>()?)
            }
            ("color", "") => Kind::Color,
            ("languages", "") => Kind::Languages,
            ("font", "") => Kind::Font,
            ("pages", "") => Kind::Pages,
            ("address", "") => Kind::Address,
            ("https", "") => Kind::Https,
            ("host", "") => Kind::Host,
            ("hosts", "") => Kind::Hosts,
            ("folder", "") => Kind::Folder,
            ("text", "") => Kind::Text,
            _ => return Err(format!("no kind {text:?}")),
        })
    }

    /// As it stands in the list.
    fn value(&self, text: &str) -> Result<Value, String> {
        let value = match self {
            Kind::Flag { .. } => text.parse().ok().map(Value::Flag),
            Kind::Number(_) => text.parse().ok().map(Value::Number),
            _ => Some(Value::Text(text.into())),
        };
        value.ok_or_else(|| format!("it can't be {text:?}"))
    }

    fn values(&self, text: &str) -> Result<Vec<Value>, String> {
        text.split(',').map(|one| self.value(one)).collect()
    }
}

impl With {
    fn parse(text: &str, kind: &Kind) -> Result<With, String> {
        let (line, value) = text.split_once('=').ok_or("a line needs a value")?;
        let (when, name) = match line.split_once(':') {
            Some((when, name)) => (Some(kind.value(when)?), name),
            None => (None, line),
        };
        let value = match (value, value.parse::<bool>(), value.parse::<i64>()) {
            ("same", ..) => None,
            (_, Ok(flag), _) => Some(Value::Flag(flag)),
            (_, _, Ok(number)) => Some(Value::Number(number)),
            (text, ..) => Some(Value::Text(text.into())),
        };
        Ok(With {
            when,
            name: name.into(),
            value,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    fn one(name: &str) -> &'static Preference {
        find(name).unwrap_or_else(|| panic!("{name} isn't on the list"))
    }

    #[test]
    fn the_whole_list_can_be_read() {
        let list = include_str!("../data/preferences.tsv");
        let all = parse(list, include_str!("../data/fonts.tsv")).unwrap();
        assert_eq!(all.len(), NAMES.len(), "a name is there twice");
        assert_eq!(parts().count(), 21);
        assert_eq!(
            all.iter()
                .filter(|one| one.name.starts_with("font."))
                .count(),
            7 * 29
        );
        for name in REWRITTEN_BY_UPDATES {
            one(name);
        }
        for name in [
            CATEGORY,
            CLEAR_FORMS,
            HOME_PAGE,
            DOWNLOAD_FOLDER,
            DOWNLOAD_PLACE,
        ] {
            one(name);
        }
        for name in [VERTICAL_TABS, USE_CONTAINERS] {
            one(name);
        }
    }

    #[test]
    fn a_preference_without_a_decision_is_no_line() {
        // The first line has the names of the columns.
        let read = |opens: &str| {
            parse(
                &format!("name\na.b\tchoice\ttrue\tflag\t{opens}\t-\tLabel\tPage\n"),
                "",
            )
        };
        assert_eq!(read("no").unwrap().len(), 1);
        for undecided in ["", "-", "?", "maybe", "to", "to 3", "unless"] {
            assert!(read(undecided).is_err(), "{undecided:?}");
        }
    }

    #[test]
    fn what_must_never_travel_is_not_on_it() {
        let never = [
            "browser.backup.",
            "services.sync.",
            "identity.",
            "browser.smartwindow.apiKey",
            "browser.policies.",
            "extensions.",
            "app.normandy",
            "security.",
            "print.",
        ];
        // The boxes for filling in forms are an exception below `extensions.`.
        let is_a_box = |name: &str| name.starts_with("extensions.formautofill.");
        for one in all() {
            let is_never = never.iter().any(|start| one.name.starts_with(start));
            assert!(!is_never || is_a_box(&one.name), "{}", one.name);
        }
    }

    /// Doma sets some of them for everybody. Then "as Firefox comes" is what Doma says.
    #[test]
    fn the_defaults_are_those_of_doma() {
        let nix = include_str!("../../../nix/firefox/default.nix");
        let mut found = 0;
        for line in nix.lines() {
            let Some((name, value)) = line.trim().split_once(" = ") else {
                continue;
            };
            let Some(one) = find(name.trim_matches('"')) else {
                continue;
            };
            let value = value.trim_end_matches(';').trim_matches('"');
            assert_eq!(
                one.default(),
                one.kind.value(value).ok().as_ref(),
                "{}",
                one.name
            );
            found += 1;
        }
        assert!(found >= 4, "nobody finds them in there any more");
        // These come from policies of Mozilla's.
        for (policy, name) in [
            ("SponsoredTopSites = false", "showSponsoredTopSites"),
            ("SponsoredStories = false", "showSponsored"),
            ("Stories = false", "feeds.section.topstories"),
            (
                "ExtensionRecommendations = false",
                "asrouter.userprefs.cfr.addons",
            ),
            (
                "FeatureRecommendations = false",
                "asrouter.userprefs.cfr.features",
            ),
        ] {
            assert!(nix.contains(policy), "{policy}");
            let one = one(&format!("browser.newtabpage.activity-stream.{name}"));
            assert_eq!(one.default(), Some(&Value::Flag(false)), "{name}");
        }
    }

    #[test]
    fn what_opens_something_depends_on_the_direction() {
        let opens = |name: &str, old: Option<Value>, new: Option<Value>| {
            one(name).opens(old.as_ref(), new.as_ref())
        };
        let on = || Some(Value::Flag(true));
        let off = || Some(Value::Flag(false));
        assert!(opens("browser.safebrowsing.malware.enabled", None, off()));
        assert!(!opens("browser.safebrowsing.malware.enabled", off(), None));
        assert!(!opens("dom.security.https_only_mode", None, on()));
        assert!(opens("dom.security.https_only_mode", on(), None));
        let is = |word| Some(text(word));
        assert!(!opens(CATEGORY, None, is("strict")));
        assert!(opens(CATEGORY, is("strict"), None));
        assert!(opens(CATEGORY, is("strict"), is("custom")));
        assert!(opens(
            "network.cookie.cookieBehavior",
            None,
            Some(Value::Number(0))
        ));
        assert!(!opens(
            "network.cookie.cookieBehavior",
            None,
            Some(Value::Number(1))
        ));
        // A proxy that goes away is a way out, too.
        let proxy = || is("proxy.example");
        assert!(
            opens("network.proxy.http", None, proxy())
                && opens("network.proxy.http", proxy(), None)
        );
        assert!(opens(
            "permissions.default.camera",
            Some(Value::Number(2)),
            None
        ));
        assert!(!opens(
            "permissions.default.camera",
            None,
            Some(Value::Number(2))
        ));
        assert!(!opens(
            "browser.ai.control.translations",
            None,
            is("available")
        ));
        assert!(opens(
            "browser.ml.chat.provider",
            None,
            is("https://chat.example/")
        ));
        assert!(!opens(
            "browser.ml.chat.provider",
            is("https://chat.example/"),
            None
        ));
        assert!(!opens("browser.startup.page", None, Some(Value::Number(3))));
        assert!(!opens("general.autoScroll", None, on()));
    }

    #[test]
    fn each_new_address_of_the_home_page_is_asked_about() {
        let old = text("https://old.example/|about:home");
        let new = text("https://old.example/ | https://new.example/|about:blank");
        let home = one(HOME_PAGE);
        assert_eq!(
            home.new_pages(Some(&old), Some(&new)),
            ["https://new.example/"]
        );
        assert!(home.opens(Some(&old), Some(&new)));
        assert!(!home.opens(Some(&new), Some(&old)));
        assert!(!home.opens(None, Some(&text("chrome://browser/content/blanktab.html"))));
    }

    #[test]
    fn a_value_has_to_be_one_that_firefox_offers() {
        let fine = [
            ("browser.startup.page", Value::Number(3)),
            (
                "browser.link.open_newwindow.override.external",
                Value::Number(-1),
            ),
            ("font.minimum-size.x-western", Value::Number(0)),
            ("font.name.serif.x-western", text("Größe \"Ö\" \\ Serif")),
            ("browser.anchor_color", text("#0000DD")),
            ("intl.accept_languages", text("de,en-US,en")),
            (HOME_PAGE, text("https://example.org/|about:home")),
            (DOWNLOAD_FOLDER, text("~/Files/From Firefox")),
            ("network.trr.uri", text("https://dns.example/dns-query")),
            ("network.proxy.http", text("10.0.0.1")),
            (
                "network.proxy.no_proxies_on",
                text("localhost, .example.org, 10.0.0.0/8"),
            ),
            (
                "network.proxy.autoconfig_url",
                text("http://proxy.example/a.pac"),
            ),
        ];
        for (name, value) in fine {
            assert_eq!(one(name).check(&value), Ok(()), "{name} {value:?}");
        }
        let wrong = [
            ("browser.startup.page", Value::Number(2)),
            ("browser.startup.page", Value::Flag(true)),
            ("permissions.default.camera", Value::Number(1)),
            ("font.size.variable.x-western", Value::Number(900)),
            ("general.autoScroll", text("true")),
            (CATEGORY, text("none")),
            ("browser.anchor_color", text("red")),
            ("intl.accept_languages", text("de;q=1")),
            (HOME_PAGE, text("javascript:alert(1)")),
            (HOME_PAGE, text("about:home|file:///etc/passwd")),
            (HOME_PAGE, text("chrome://browser/content/browser.xhtml")),
            (HOME_PAGE, text("https://me:secret@example.org/")),
            (DOWNLOAD_FOLDER, text("~/.config/autostart")),
            (DOWNLOAD_FOLDER, text("/etc")),
            (DOWNLOAD_FOLDER, text("~/a/../../b")),
            ("network.trr.uri", text("http://dns.example/")),
            ("network.proxy.http", text("a b")),
            ("network.proxy.http_port", Value::Number(70000)),
            ("browser.smartwindow.model", text("a\nb")),
        ];
        for (name, value) in wrong {
            assert!(one(name).check(&value).is_err(), "{name} {value:?}");
        }
    }

    #[test]
    fn what_goes_with_a_choice() {
        let lines = |name: &str, value: Option<Value>| -> Vec<(String, Option<Value>)> {
            let along = one(name).along(value.as_ref());
            along
                .into_iter()
                .map(|(name, value)| (name.into(), value))
                .collect()
        };
        let line = |name: &str, value| (String::from(name), value);
        let off = Some(Value::Flag(false));
        assert_eq!(
            lines("dom.disable_open_during_load", off.clone()),
            [line(
                "dom.security.framebusting_intervention.enabled",
                off.clone()
            )]
        );
        assert_eq!(
            lines("dom.disable_open_during_load", None),
            [line("dom.security.framebusting_intervention.enabled", None)]
        );
        // The mark stays when the choice goes.
        let mark = line(
            "dom.security.https_only_mode_ever_enabled",
            Some(Value::Flag(true)),
        );
        assert_eq!(lines("dom.security.https_only_mode", None), [mark]);
        let uncommon = lines(
            "browser.safebrowsing.downloads.remote.block_uncommon",
            off.clone(),
        );
        assert_eq!(uncommon.len(), 2);
        assert_eq!(
            uncommon[1].1,
            Some(text(
                "goog-malware-proto,moztest-harmful-simple,moztest-malware-simple"
            ))
        );
        let alt = "browser.ai.control.pdfjsAltText";
        let blocked = lines(alt, Some(text("blocked")));
        assert_eq!(blocked[0], line("pdfjs.enableAltText", off));
        assert_eq!(blocked[1], line("pdfjs.enableGuessAltText", None));
        assert!(lines(alt, None).iter().all(|(_, value)| value.is_none()));
    }

    #[test]
    fn it_says_what_a_person_sees() {
        let says = |name: &str, value: Option<Value>| one(name).says(value.as_ref());
        assert_eq!(
            says("browser.startup.page", Some(Value::Number(3))),
            Said::On
        );
        assert_eq!(says("browser.startup.page", None), Said::Off);
        assert_eq!(
            says("browser.zoom.full", Some(Value::Flag(false))),
            Said::On
        );
        assert_eq!(says("general.autoScroll", None), Said::Off);
        assert_eq!(says("browser.uidensity", None), Said::Is("Compact".into()));
        assert_eq!(says("font.size.variable.ja", None), Said::Is("16".into()));
        assert_eq!(says("network.proxy.http", None), Said::Nothing);
        assert_eq!(one("font.size.variable.ja").label, "Font size for Japanese");
    }
}
