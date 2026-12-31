//! What an extension controls: `extension-settings.json`. **Firefox writes such a value into `prefs.js` like a click,** and only this file says that
//! it is none. What the owner had before stands beside it as `initialValue`.
//!
//! ```json
//! {"version": 4, "prefs": {"homepage_override": {"initialValue": {"browser.startup.homepage": "about:blank"},
//!   "precedenceList": [{"id": "a@b", "installDate": 1, "value": "https://a.example/", "enabled": true}]}}}
//! ```
//!
//! The first one in the list that is enabled has a say, unless `selected` names another one or the owner (`null`). Firefox keeps this up to date
//! when somebody turns an extension off or on there. If that happens in `extensions.json`, nobody does, so [`turn`] has to. It does what
//! `ExtensionPreferencesManager.sys.mjs` does. The search engine of an extension is in another file, and [`search::write`](crate::search::write())
//! takes that one away.

use crate::Lines;
use crate::prefs::Prefs;
use doma_firefox::list::{self, Preference};
use doma_firefox::{Key, Row, Value};
use serde_json::Value as Json;
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// The kinds of settings in the file that count here. Shortcuts are in there, too, and are the owner's.
const PREFS: &str = "prefs";
const NEW_TAB: &str = "url_overrides";
const SEARCH: &str = "default_search";
const HOME_PAGE: &str = "homepage_override";

const HOME_PAGE_LINE: &str = "browser.startup.homepage_override.extensionControlled";
const HOME_PAGE_PRIVATE: &str = "browser.startup.homepage_override.privateAllowed";
const NEW_TAB_LINE: &str = "browser.newtab.extensionControlled";
const NEW_TAB_PRIVATE: &str = "browser.newtab.privateAllowed";

/// Settings that are one line with the value as it is.
const PLAIN: [(&str, &str); 20] = [
    (HOME_PAGE, "browser.startup.homepage"),
    ("closeTabsByDoubleClick", "browser.tabs.closeTabByDblclick"),
    (
        "colorManagement.useNativeSRGB",
        "gfx.color_management.native_srgb",
    ),
    (
        "colorManagement.useWebRenderCompositor",
        "gfx.webrender.compositor",
    ),
    ("imageAnimationBehavior", "image.animation_mode"),
    ("openBookmarksInNewTabs", "browser.tabs.loadUILinkInTab"),
    ("openSearchResultsInNewTabs", "browser.search.openintab"),
    ("openUrlbarResultsInNewTabs", "browser.urlbar.openintab"),
    (
        "overrideDocumentColors",
        "browser.display.document_color_use",
    ),
    (
        "overrideContentColorScheme",
        "layout.css.prefers-color-scheme.content-override",
    ),
    ("useDocumentFonts", "browser.display.use_document_fonts"),
    ("zoomFullPage", "browser.zoom.full"),
    ("zoomSiteSpecific", "browser.zoom.siteSpecific"),
    ("verticalTabs", "sidebar.verticalTabs"),
    (
        "network.globalPrivacyControl",
        "privacy.globalprivacycontrol.enabled",
    ),
    (
        "network.peerConnectionEnabled",
        "media.peerconnection.enabled",
    ),
    ("services.passwordSavingEnabled", "signon.rememberSignons"),
    ("websites.firstPartyIsolate", "privacy.firstparty.isolate"),
    ("websites.hyperlinkAuditingEnabled", "browser.send_pings"),
    (
        "websites.resistFingerprinting",
        "privacy.resistFingerprinting",
    ),
];

/// Settings that are something else, and of which a line is on the [closed list](list).
const OTHERS: [&str; 5] = [
    "proxy.settings",
    "webNotificationsDisabled",
    "network.httpsOnlyMode",
    "websites.cookieConfig",
    "websites.trackingProtectionMode",
];

/// The lines of a setting for a value of an extension. Without a value: their names. A newer Firefox can have settings that nobody here knows.
fn lines_of(setting: &str, value: Option<&Json>) -> Lines {
    if setting == "proxy.settings" {
        return proxy(value);
    }
    let text = value.and_then(Json::as_str);
    let flag = value.and_then(Json::as_bool);
    // The one of these words that it is, by its place.
    let which = |words: &[&str]| {
        let place = words.iter().position(|word| Some(*word) == text);
        place.map(|place| Value::Number(place as i64))
    };
    let is = |words: &[&str]| text.map(|text| Value::Flag(words.contains(&text)));
    let only = |words: &[&str]| is(words).filter(|is| *is == Value::Flag(true));
    let if_off = |line: Value| (flag == Some(false)).then_some(line);
    let lines: Vec<(&str, Option<Value>)> = match setting {
        // `true` means that the extension wants containers. Only its ID says that it has taken them over.
        "privacy.containers" => vec![(
            "privacy.userContext.extension",
            text.map(|id| Value::Text(id.into())),
        )],
        "allowPopupsForUserEvents" => vec![(
            "dom.popup_allowed_events",
            if_off(Value::Text(String::new())),
        )],
        "cacheEnabled" => ["browser.cache.disk.enable", "browser.cache.memory.enable"]
            .map(|name| (name, flag.map(Value::Flag)))
            .to_vec(),
        "colorManagement.mode" => vec![(
            "gfx.color_management.mode",
            which(&["off", "full", "tagged_only"]),
        )],
        "contextMenuShowEvent" => vec![("ui.context_menus.after_mouseup", is(&["mouseup"]))],
        "newTabPosition" => vec![
            ("browser.tabs.insertAfterCurrent", is(&["afterCurrent"])),
            (
                "browser.tabs.insertRelatedAfterCurrent",
                is(&["relatedAfterCurrent"]),
            ),
        ],
        "webNotificationsDisabled" => vec![(
            "permissions.default.desktop-notification",
            (flag == Some(true)).then_some(Value::Number(2)),
        )],
        "network.networkPredictionEnabled" => vec![
            (
                "network.http.speculative-parallel-limit",
                if_off(Value::Number(0)),
            ),
            (
                "network.dns.disablePrefetch",
                flag.map(|on| Value::Flag(!on)),
            ),
            ("network.prefetch-next", flag.map(Value::Flag)),
        ],
        "network.httpsOnlyMode" => vec![
            ("dom.security.https_only_mode", is(&["always"])),
            (
                "dom.security.https_only_mode_pbm",
                is(&["private_browsing"]),
            ),
        ],
        "network.webRTCIPHandlingPolicy" => {
            let public = "default_public_interface_only";
            let private = "default_public_and_private_interfaces";
            let proxied = "disable_non_proxied_udp";
            vec![
                (
                    "media.peerconnection.ice.default_address_only",
                    only(&[private, public, proxied]),
                ),
                ("media.peerconnection.ice.no_host", only(&[public, proxied])),
                (
                    "media.peerconnection.ice.proxy_only_if_behind_proxy",
                    only(&[proxied]),
                ),
                ("media.peerconnection.ice.proxy_only", only(&["proxy_only"])),
            ]
        }
        "websites.cookieConfig" => {
            // By their numbers in Firefox.
            let behaviors = [
                "allow_all",
                "reject_third_party",
                "reject_all",
                "allow_visited",
                "reject_trackers",
                "reject_trackers_and_partition_foreign",
            ];
            let wanted = value.and_then(|value| value["behavior"].as_str());
            let place = behaviors.iter().position(|one| Some(*one) == wanted);
            vec![(
                "network.cookie.cookieBehavior",
                place.map(|place| Value::Number(place as i64)),
            )]
        }
        "websites.referrersEnabled" => vec![(
            "network.http.sendRefererHeader",
            flag.map(|on| Value::Number(if on { 2 } else { 0 })),
        )],
        "websites.trackingProtectionMode" => vec![
            ("privacy.trackingprotection.enabled", is(&["always"])),
            (
                "privacy.trackingprotection.pbmode.enabled",
                is(&["always", "private_browsing"]),
            ),
        ],
        HOME_PAGE => {
            let has = |flag| value.is_some().then_some(Value::Flag(flag));
            vec![
                ("browser.startup.homepage", value.and_then(plain)),
                (HOME_PAGE_LINE, has(true)),
                // Firefox asks itself at each start whether private windows may have it.
                (HOME_PAGE_PRIVATE, has(false)),
            ]
        }
        setting => {
            let mut plains = PLAIN.iter().filter(|(name, _)| *name == setting);
            let line = plains
                .next()
                .map(|(_, line)| (*line, value.and_then(plain)));
            line.into_iter().collect()
        }
    };
    let lines = lines.into_iter();
    lines.map(|(name, line)| (name.into(), line)).collect()
}

/// A value as it stands in `prefs.js`. For Firefox, a text ends at the first zero in it, and only `extension-settings.json` has all of it.
fn plain(value: &Json) -> Option<Value> {
    match value {
        Json::Bool(flag) => Some(Value::Flag(*flag)),
        Json::String(text) => {
            let text = text.split('\0').next().unwrap_or_default();
            Some(Value::Text(text.into()))
        }
        value => {
            let number = i32::try_from(value.as_i64()?).ok()?;
            Some(Value::Number(number.into()))
        }
    }
}

fn proxy(value: Option<&Json>) -> Lines {
    let of = |name: &str| value.and_then(|value| value.get(name));
    let kinds = [
        ("none", 0),
        ("manual", 1),
        ("autoConfig", 2),
        ("autoDetect", 4),
        ("system", 5),
    ];
    let kind = of("proxyType").and_then(Json::as_str);
    let kind = kinds.iter().find(|(name, _)| Some(*name) == kind);
    let kind = kind.map(|(_, number)| Value::Number(*number));
    let mut lines = Lines::from([("network.proxy.type".into(), kind)]);
    for (line, name) in [
        ("signon.autologin.proxy", "autoLogin"),
        ("network.proxy.socks_remote_dns", "proxyDNS"),
        ("network.proxy.socks5_remote_dns", "proxyDNS"),
        ("network.proxy.autoconfig_url", "autoConfigUrl"),
        ("network.proxy.share_proxy_settings", "httpProxyAll"),
        ("network.proxy.socks_version", "socksVersion"),
        ("network.proxy.no_proxies_on", "passthrough"),
    ] {
        lines.insert(line.into(), of(name).and_then(plain));
    }
    for (name, usual) in [("http", 80), ("ssl", 443), ("socks", 1080)] {
        let address = of(name).and_then(Json::as_str).unwrap_or_default();
        let (host, port) = match address.rsplit_once(':') {
            // The end of `[::1]` is no port.
            Some((host, port)) if !port.contains(']') => (host, port.parse().unwrap_or(usual)),
            _ => (address, usual),
        };
        let is_there = !host.is_empty();
        lines.insert(
            format!("network.proxy.{name}"),
            is_there.then(|| Value::Text(host.into())),
        );
        lines.insert(
            format!("network.proxy.{name}_port"),
            is_there.then_some(Value::Number(port)),
        );
    }
    lines
}

/// The keys of all that an extension controls now, and which one it is.
pub(crate) fn controlled(settings: &Json) -> BTreeMap<Key, String> {
    let mut controlled: BTreeMap<Key, String> = BTreeMap::new();
    let all = settings[PREFS].as_object().into_iter().flatten();
    for (name, setting) in all {
        let Some(id) = in_control(setting).and_then(|one| one["id"].as_str()) else {
            continue;
        };
        for line in lines_of(name, None).into_keys() {
            if list::find(&line).is_some() {
                controlled.insert(Key::Preference(line), id.into());
            }
        }
    }
    let search = &settings[SEARCH]["defaultSearch"];
    if let Some(id) = in_control(search).and_then(|one| one["id"].as_str()) {
        controlled.insert(Key::DefaultEngine, id.into());
    }
    // Firefox calls it Custom then, and nobody has chosen that.
    let part = controlled.iter().find(|(key, _)| is_part(key));
    if let Some(id) = part.map(|(_, id)| id.clone()) {
        let all = tracking_protection().map(|key| (key, id.clone()));
        controlled.extend(all);
    }
    // These rows go along with the tabs.
    if let Some(id) = controlled
        .get(&Key::preference(list::VERTICAL_TABS))
        .cloned()
    {
        let rows = [Row::NavBar, Row::Tabs, Row::NavBarWithVerticalTabs];
        controlled.extend(rows.map(|row| (Key::Toolbar(row), id.clone())));
    }
    controlled
}

/// The name of the engine that the owner had before an extension took over the searches.
pub(crate) fn engine_before(settings: &Json) -> Option<&str> {
    settings[SEARCH]["defaultSearch"]["initialValue"].as_str()
}

fn is_part(key: &Key) -> bool {
    matches!(key, Key::Preference(name) if list::find(name).is_some_and(Preference::is_part))
}

/// The category and its parts.
fn tracking_protection() -> impl Iterator<Item = Key> {
    let parts = list::parts().map(|part| part.name.as_str());
    parts.chain([list::CATEGORY]).map(Key::preference)
}

/// Everything that an extension could control.
pub(crate) fn controllable() -> impl Iterator<Item = Key> {
    let settings = PLAIN.iter().map(|(name, _)| *name).chain(OTHERS);
    let lines = settings.flat_map(|name| lines_of(name, None).into_keys());
    let lines = lines.filter(|line| list::find(line).is_some());
    let lines = lines.map(Key::Preference).chain([Key::DefaultEngine]);
    lines.chain(tracking_protection())
}

/// The entry that counts. `None`: what the owner has.
fn in_control(setting: &Json) -> Option<&Json> {
    let entries = setting["precedenceList"].as_array()?;
    match setting.get("selected") {
        Some(Json::Null) => None,
        Some(id) => entries.iter().find(|one| one["id"] == *id),
        None => entries.iter().find(|one| one["enabled"] == true),
    }
}

/// Says in the file that an extension is off or on, and gives back the lines that change with it.
pub(crate) fn turn(settings: &mut Json, prefs: &Prefs, id: &str, is_on: bool) -> Lines {
    let mut lines = Lines::new();
    for kind in [PREFS, NEW_TAB, SEARCH] {
        // Firefox itself asks once more about its search engine.
        if is_on && kind == SEARCH {
            continue;
        }
        let all = settings.get_mut(kind).and_then(Json::as_object_mut);
        for (name, setting) in all.into_iter().flatten() {
            let before = in_control(setting).cloned();
            if !turn_one(setting, id, is_on) {
                continue;
            }
            let after = in_control(setting);
            if before.as_ref().map(|one| &one["id"]) == after.map(|one| &one["id"]) {
                continue;
            }
            match kind {
                // Somebody has clicked there meanwhile, and that stays.
                PREFS if is_another(prefs, name, setting, before.as_ref()) => {}
                PREFS => lines.extend(lines_for(name, setting, after)),
                NEW_TAB => {
                    let is_one = after.is_some().then_some(Value::Flag(true));
                    lines.insert(NEW_TAB_LINE.into(), is_one);
                    // Firefox says at its start whether private windows may have it.
                    lines.insert(NEW_TAB_PRIVATE.into(), None);
                }
                _ => {}
            }
        }
    }
    lines
}

/// Whether somebody has put something else into `prefs.js` than this entry says, or than the owner had before there was one.
///
/// For an extension that means that **none of its lines is there.** Firefox makes a proxy out of what an extension says, and doesn't always write
/// what stands here. If one other line were enough, the proxy of an extension that is gone would stay and look like a choice of the owner.
fn is_another(prefs: &Prefs, name: &str, setting: &Json, entry: Option<&Json>) -> bool {
    let lines = lines_for(name, setting, entry);
    // What JavaScript takes for `false`. Firefox doesn't compare such a value either.
    let nothing = [
        Value::Flag(false),
        Value::Number(0),
        Value::Text(String::new()),
    ];
    let marks = [HOME_PAGE_LINE, HOME_PAGE_PRIVATE];
    let lines = lines.iter().filter_map(|(name, line)| {
        let line = line.as_ref().filter(|line| !nothing.contains(line))?;
        (!marks.contains(&name.as_str())).then_some((name, line))
    });
    let mut others = lines.map(|(name, line)| match prefs.get(name) {
        Some(has) => has != line,
        // No line is what Firefox comes with.
        None => list::find(name).is_some_and(|one| !one.is_usual(line)),
    });
    match entry {
        Some(_) => others.next() == Some(true) && others.all(|other| other),
        None => others.any(|other| other),
    }
}

/// `false`: it was like that before, or this extension has no entry there.
fn turn_one(setting: &mut Json, id: &str, is_on: bool) -> bool {
    let entries = setting.get_mut("precedenceList");
    let Some(entries) = entries.and_then(Json::as_array_mut) else {
        return false;
    };
    let entry = entries.iter_mut().find(|one| one["id"] == id);
    let Some(entry) = entry.filter(|one| one["enabled"] != is_on) else {
        return false;
    };
    entry["enabled"] = is_on.into();
    // The newest one goes first.
    entries.sort_by_key(|one| {
        let is_off = one["enabled"] != true;
        let date = one["installDate"].as_i64().unwrap_or_default();
        (is_off, Reverse(date))
    });
    if !is_on
        && setting["selected"] == id
        && let Some(setting) = setting.as_object_mut()
    {
        setting.shift_remove("selected");
        setting.shift_remove("selectedDate");
    }
    true
}

/// The lines that belong to an entry, or those that the owner had before there was one.
fn lines_for(name: &str, setting: &Json, entry: Option<&Json>) -> Lines {
    if let Some(entry) = entry {
        return lines_of(name, Some(&entry["value"]));
    }
    let names = lines_of(name, None).into_keys();
    let had = |name: String| {
        let line = setting["initialValue"].get(&name).and_then(plain);
        (name, line)
    };
    names.map(had).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(id: &str, date: i64, value: Json, enabled: bool) -> Json {
        json!({"id": id, "installDate": date, "value": value, "enabled": enabled})
    }

    fn setting(initial: Json, list: Vec<Json>) -> Json {
        json!({"initialValue": initial, "precedenceList": list})
    }

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    /// Two extensions want the home page, and one a proxy.
    fn settings() -> Json {
        let proxy = json!({"proxyType": "manual", "http": "a.example:8080", "socks": "[::1]", "socksVersion": 5, "proxyDNS": true});
        let mine = json!({"browser.startup.homepage": "https://mine.example/"});
        let home = vec![
            entry("new@b", 2, "https://new.example/".into(), true),
            entry("old@b", 1, "https://old.example/".into(), true),
        ];
        let new_tab = vec![entry("new@b", 2, "moz-extension://x/".into(), true)];
        let search = vec![entry("old@b", 1, "Startpage".into(), true)];
        json!({"version": 4, "commands": {}, "prefs": {
                "homepage_override": setting(mine, home),
                "proxy.settings": setting(json!({}), vec![entry("new@b", 2, proxy, true)]),
                "later": setting(json!({}), vec![entry("new@b", 2, 1.into(), true)])},
            "url_overrides": {"newTabURL": setting("about:newtab".into(), new_tab)},
            "default_search": {"defaultSearch": setting("Google".into(), search)}})
    }

    fn prefs() -> Prefs {
        let proxy = |end: &str| format!("network.proxy.{end}");
        Prefs::from([
            (
                "browser.startup.homepage".into(),
                text("https://new.example/"),
            ),
            (HOME_PAGE_LINE.into(), Value::Flag(true)),
            (proxy("type"), Value::Number(1)),
            (proxy("http"), text("a.example")),
            (proxy("http_port"), Value::Number(8080)),
            (proxy("socks"), text("[::1]")),
            (proxy("socks_port"), Value::Number(1080)),
            (proxy("socks_remote_dns"), Value::Flag(true)),
        ])
    }

    #[test]
    fn what_an_extension_controls_has_its_name() {
        let controlled = super::controlled;
        let all = controlled(&settings());
        let home = Key::preference("browser.startup.homepage");
        assert_eq!(all[&home], "new@b");
        assert_eq!(all[&Key::DefaultEngine], "old@b");
        assert_eq!(all[&Key::preference("network.proxy.http_port")], "new@b");
        assert_eq!(all.len(), 1 + 1 + 14);
        // The owner has chosen something else on the settings page.
        let mut own = settings();
        own["prefs"]["homepage_override"]["selected"] = Json::Null;
        assert!(!controlled(&own).contains_key(&home));
        own["prefs"]["homepage_override"]["selected"] = "old@b".into();
        assert_eq!(controlled(&own)[&home], "old@b");
        assert_eq!(controlled(&json!({})), BTreeMap::new());
        let could: Vec<Key> = controllable().collect();
        assert!(all.keys().all(|key| could.contains(key)));
    }

    /// Turns it, and does what the lines say.
    fn go(settings: &mut Json, prefs: &mut Prefs, id: &str, is_on: bool) -> Lines {
        let lines = turn(settings, prefs, id, is_on);
        for (name, line) in &lines {
            match line {
                Some(line) => _ = prefs.insert(name.clone(), line.clone()),
                None => _ = prefs.remove(name),
            }
        }
        lines
    }

    #[test]
    fn off_gives_back_what_the_next_one_or_the_owner_has() {
        let home = "browser.startup.homepage";
        let mut settings = settings();
        let mut prefs = prefs();
        let lines = go(&mut settings, &mut prefs, "new@b", false);
        assert_eq!(prefs[home], text("https://old.example/"));
        assert_eq!(lines[NEW_TAB_LINE], None);
        assert!(prefs.keys().all(|name| !name.contains("proxy")));
        go(&mut settings, &mut prefs, "old@b", false);
        assert_eq!(
            prefs,
            Prefs::from([(home.into(), text("https://mine.example/"))])
        );
        assert_eq!(controlled(&settings), BTreeMap::new());
        assert_eq!(
            go(&mut settings, &mut prefs, "old@b", false),
            Lines::new(),
            "it was off before"
        );
        // And all of it again. The search engine waits for Firefox to ask.
        go(&mut settings, &mut prefs, "old@b", true);
        go(&mut settings, &mut prefs, "new@b", true);
        assert_eq!(prefs[home], text("https://new.example/"));
        assert_eq!(prefs["network.proxy.socks_port"], Value::Number(1080));
        assert_eq!(settings["prefs"], self::settings()["prefs"]);
        let search = &settings["default_search"]["defaultSearch"];
        assert_eq!(search["precedenceList"][0]["enabled"], false);
    }

    #[test]
    fn a_click_that_came_later_stays() {
        for home in [Some(text("about:blank")), None] {
            let mut prefs = prefs();
            match home {
                Some(home) => _ = prefs.insert("browser.startup.homepage".into(), home),
                None => _ = prefs.remove("browser.startup.homepage"),
            }
            let lines = turn(&mut settings(), &prefs, "new@b", false);
            assert!(!lines.contains_key("browser.startup.homepage"));
            assert!(lines.contains_key("network.proxy.type"));
        }
    }

    /// Otherwise the proxy of an extension that is gone stays, and goes to all other computers as a choice of the owner.
    #[test]
    fn a_proxy_goes_also_if_firefox_has_written_it_in_another_way() {
        // Firefox writes only what is before the zero, and the name of a computer in small letters.
        for (says, name, has) in [
            ("a\0b", "network.proxy.no_proxies_on", "a"),
            ("A.Example:8080", "network.proxy.http", "a.example"),
        ] {
            let field = if says.contains(':') {
                "http"
            } else {
                "passthrough"
            };
            let mut value = json!({"proxyType": "manual", "http": "a.example:8080"});
            value[field] = says.into();
            let one = setting(json!({}), vec![entry("a@b", 1, value, true)]);
            let mut settings = json!({"prefs": {"proxy.settings": one}});
            let mut prefs = Prefs::from([
                ("network.proxy.type".into(), Value::Number(1)),
                ("network.proxy.http".into(), text("a.example")),
                ("network.proxy.http_port".into(), Value::Number(8080)),
            ]);
            prefs.insert(name.into(), text(has));
            go(&mut settings, &mut prefs, "a@b", false);
            assert_eq!(prefs, Prefs::new(), "{says:?}");
            // And nothing gets there that Firefox couldn't read.
            let lines = go(&mut settings, &mut prefs, "a@b", true);
            let texts = lines.values().flatten();
            assert!(
                !texts
                    .into_iter()
                    .any(|line| matches!(line, Value::Text(text) if text.contains('\0')))
            );
        }
    }

    /// Whoever writes the file can't get anything else into `prefs.js` with it.
    #[test]
    fn a_strange_file_sets_only_what_firefox_would() {
        let sly =
            json!({"browser.startup.homepage": ["x"], "xpinstall.signatures.required": false});
        let list = vec![entry("a@b", 1, "https://a.example/".into(), true)];
        let mut settings = json!({"url_overrides": [], "default_search": {"defaultSearch": {"precedenceList": {}}},
            "prefs": {"homepage_override": setting(sly, list), "x": 3, "y": {"precedenceList": [1, "a"]}}});
        let prefs = Prefs::from([(
            "browser.startup.homepage".into(),
            text("https://a.example/"),
        )]);
        assert_eq!(controlled(&settings).len(), 1);
        let lines = turn(&mut settings, &prefs, "a@b", false);
        assert_eq!(lines["browser.startup.homepage"], None);
        assert_eq!(lines.len(), 3);
        for mut nothing in [
            json!({}),
            json!({"prefs": 1}),
            json!({"prefs": {"proxy.settings": []}}),
        ] {
            assert_eq!(turn(&mut nothing, &prefs, "a@b", true), Lines::new());
        }
    }
}
