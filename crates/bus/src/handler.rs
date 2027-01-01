//! Which app opens a kind of address, such as a web page. The session starts it, see [`Session::open`](crate::Session).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What the browser says that it opens.
pub const WEB: &str = "x-scheme-handler/https";
/// The same for whatever writes mail.
pub const MAIL: &str = "x-scheme-handler/mailto";

/// Which app opens what, in the order in which it counts. Doma writes the first one from `[open-with]` of the profile, and other
/// programs and people write the second. Every folder for settings can have both.
pub const LISTS: [&str; 2] = ["doma-mimeapps.list", "mimeapps.list"];

/// The file extension comes off once. The ID itself can end in `.desktop`, as in `org.telegram.desktop`.
pub fn desktop_id(file: &str) -> &str {
    file.strip_suffix(".desktop").unwrap_or(file)
}

/// The usual app for a kind of file, where nobody has chosen another one. One line for each kind, or for a whole group of
/// them, and the first line that fits counts. An app that isn't installed is passed over, and without a line, it is the
/// first app that says it can.
const USUAL: &[(&str, Option<&str>)] = &[
    // For a browser, whichever there is.
    ("text/html", None),
    ("text/", Some("notepad")),
    ("image/", Some("viewer")),
];

/// The ID of the usual app for files of this kind, whether it is installed or not.
pub fn usual(kind: &str) -> Option<&'static str> {
    USUAL.iter().find(|(group, _)| kind.starts_with(group))?.1
}

/// The ID of the app: the one that somebody has chosen, or else the first that is installed. Reads a few files.
pub fn find(kind: &str) -> Option<String> {
    let (settings, apps) = folders();
    find_in(kind, &settings, &apps)
}

/// The same for a file, in the order that Explorer has: what somebody has chosen, then the usual app, and then any that says it can.
pub fn find_for_file(kind: &str) -> Option<String> {
    let (settings, apps) = folders();
    find_for_file_in(kind, &settings, &apps)
}

fn find_for_file_in(kind: &str, settings: &[PathBuf], apps: &[PathBuf]) -> Option<String> {
    let is_there = |id: &&str| {
        apps.iter()
            .any(|folder| folder.join(format!("{id}.desktop")).is_file())
    };
    let usual = usual(kind).filter(is_there).map(str::to_owned);
    let chosen = chosen_in(kind, settings, apps, &handlers(kind, apps));
    chosen.or(usual).or_else(|| find_in(kind, settings, apps))
}

/// The ID of the app that shows a terminal. It is Doma's own, unless the person names another one in `xdg-terminals.list`.
/// `xdg-terminal-exec` reads the same file.
pub fn terminal() -> String {
    let (settings, apps) = folders();
    terminal_in(&settings, &apps).unwrap_or_else(|| "terminal".into())
}

fn terminal_in(settings: &[PathBuf], apps: &[PathBuf]) -> Option<String> {
    let own = std::fs::read_to_string(settings.first()?.join("xdg-terminals.list")).ok()?;
    // Other lines are comments, or say something about apps that aren't named.
    let ids = own.lines().map(str::trim);
    let ids = ids.filter(|line| line.starts_with(|sign: char| sign.is_alphanumeric()));
    let mut ids = ids.map(|line| line.split(':').next().unwrap_or(line));
    let is_there = |id: &&str| apps.iter().any(|folder| folder.join(id).is_file());
    let id = ids.find(is_there)?;
    Some(desktop_id(id).to_owned())
}

/// Where people choose apps, and where apps are.
fn folders() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let list = |name: &str, usual: &str| -> Vec<PathBuf> {
        let folders = std::env::var_os(name).filter(|folders| !folders.is_empty());
        std::env::split_paths(&folders.unwrap_or_else(|| usual.into())).collect()
    };
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let own = |name: &str, usual: &str| {
        std::env::var_os(name).map_or_else(|| home.join(usual), PathBuf::from)
    };
    let mut settings = vec![own("XDG_CONFIG_HOME", ".config")];
    settings.extend(list("XDG_CONFIG_DIRS", "/etc/xdg"));
    let mut apps = vec![own("XDG_DATA_HOME", ".local/share")];
    apps.extend(list("XDG_DATA_DIRS", "/run/current-system/sw/share"));
    let apps = apps.iter().map(|data| data.join("applications")).collect();
    (settings, apps)
}

fn find_in(kind: &str, settings: &[PathBuf], apps: &[PathBuf]) -> Option<String> {
    let handlers = handlers(kind, apps);
    let chosen = chosen_in(kind, settings, apps, &handlers);
    // One that is hidden from menus is a helper. It is better than nothing.
    let shown = handlers.iter().find(|(_, hidden)| !**hidden);
    chosen.or_else(|| shown.or(handlers.iter().next()).map(|(id, _)| id.clone()))
}

fn chosen_in(
    kind: &str,
    settings: &[PathBuf],
    apps: &[PathBuf],
    handlers: &BTreeMap<String, bool>,
) -> Option<String> {
    let folders = settings.iter().chain(apps);
    let mut lists = folders.flat_map(|folder| LISTS.map(|list| folder.join(list)));
    lists.find_map(|list| {
        let text = std::fs::read_to_string(list).ok()?;
        let line = text.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == kind).then(|| value.to_owned())
        })?;
        let mut ids = line.split(';').map(|id| desktop_id(id.trim()));
        ids.find(|id| handlers.contains_key(*id)).map(str::to_owned)
    })
}

/// The apps that open this kind, and whether menus hide them.
fn handlers(kind: &str, apps: &[PathBuf]) -> BTreeMap<String, bool> {
    let mut found = BTreeMap::new();
    for file in apps
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flat_map(|files| files.flatten().map(|file| file.path()))
    {
        let id = file.file_stem().and_then(|name| name.to_str());
        let Some(id) = id.filter(|_| file.extension().is_some_and(|end| end == "desktop")) else {
            continue;
        };
        if let Some(hidden) = opens(kind, &file) {
            found.entry(id.to_owned()).or_insert(hidden);
        }
    }
    found
}

/// `None` if it isn't one, and otherwise whether menus hide it.
fn opens(kind: &str, file: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(file).ok()?;
    let entry = text
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]");
    let entry: Vec<&str> = entry
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .collect();
    let has = |line: &str| entry.contains(&line);
    let kinds = entry
        .iter()
        .find_map(|line| line.strip_prefix("MimeType="))?;
    (kinds.split(';').any(|own| own == kind) && !has("Hidden=true")).then(|| has("NoDisplay=true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_browser_comes_before_the_first_one() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::create_dir_all(at("apps")).unwrap();
        std::fs::create_dir_all(at("config")).unwrap();
        let (settings, apps) = ([at("config")], [at("nothing"), at("apps")]);
        let app = |name: &str, more: &str| {
            let text =
                format!("[Desktop Entry]\nName=x\n{more}\n[Desktop Action new]\nNoDisplay=true\n");
            std::fs::write(at(&format!("apps/{name}.desktop")), text).unwrap();
        };
        app("editor", "MimeType=text/plain;");
        assert_eq!(find_in(WEB, &settings, &apps), None);
        app(
            "a-helper",
            "MimeType=x-scheme-handler/https;\nNoDisplay=true",
        );
        assert_eq!(find_in(WEB, &settings, &apps).as_deref(), Some("a-helper"));
        app("firefox", "MimeType=text/html;x-scheme-handler/https;");
        app("zen", "MimeType=x-scheme-handler/https");
        assert_eq!(find_in(WEB, &settings, &apps).as_deref(), Some("firefox"));
        let list = "[Default Applications]\nx-scheme-handler/https=gone.desktop;zen.desktop\n";
        std::fs::write(at("config/mimeapps.list"), list).unwrap();
        assert_eq!(find_in(WEB, &settings, &apps).as_deref(), Some("zen"));
        // Without a choice, Doma's own comes before others that can.
        app("a-paint", "MimeType=image/png;");
        assert_eq!(
            find_for_file_in("image/png", &settings, &apps).as_deref(),
            Some("a-paint")
        );
        app("viewer", "MimeType=image/png;");
        assert_eq!(
            find_in("image/png", &settings, &apps).as_deref(),
            Some("a-paint")
        );
        assert_eq!(
            find_for_file_in("image/png", &settings, &apps).as_deref(),
            Some("viewer")
        );
        assert_eq!(
            find_for_file_in(WEB, &settings, &apps).as_deref(),
            Some("zen")
        );
        // What the profile says comes before that.
        let list = "[Default Applications]\nx-scheme-handler/https=firefox.desktop\n";
        std::fs::write(at("config/doma-mimeapps.list"), list).unwrap();
        assert_eq!(find_in(WEB, &settings, &apps).as_deref(), Some("firefox"));
    }

    #[test]
    fn without_a_choice_an_address_goes_to_a_browser_and_not_to_the_first_app() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        for name in ["apps", "own", "system"] {
            std::fs::create_dir(at(name)).unwrap();
        }
        let (settings, apps) = ([at("own"), at("system")], [at("apps")]);
        for name in ["chatgpt", "firefox"] {
            let text = "[Desktop Entry]\nMimeType=x-scheme-handler/https;\n";
            std::fs::write(at(&format!("apps/{name}.desktop")), text).unwrap();
        }
        let found = || find_in(WEB, &settings, &apps);
        // What `nix/modules/session.nix` writes to /etc/xdg.
        let list = "[Default Applications]\n\
                    x-scheme-handler/https=librewolf.desktop;firefox.desktop;\n";
        std::fs::write(at("system/doma-mimeapps.list"), list).unwrap();
        assert_eq!(found().as_deref(), Some("firefox"));
        let list = "[Default Applications]\nx-scheme-handler/https=chatgpt.desktop\n";
        for own in LISTS {
            std::fs::write(at("own").join(own), list).unwrap();
            assert_eq!(found().as_deref(), Some("chatgpt"), "{own}");
            std::fs::remove_file(at("own").join(own)).unwrap();
        }
    }

    #[test]
    fn an_id_ending_in_desktop_survives_handler_selection() {
        let folder = tempfile::tempdir().unwrap();
        let files = [folder.path().to_owned()];
        for name in ["another.desktop", "org.telegram.desktop.desktop"] {
            std::fs::write(
                folder.path().join(name),
                "[Desktop Entry]\nMimeType=x-scheme-handler/tg;\n",
            )
            .unwrap();
        }
        std::fs::write(
            folder.path().join("mimeapps.list"),
            "[Default Applications]\nx-scheme-handler/tg=org.telegram.desktop.desktop\n",
        )
        .unwrap();
        assert_eq!(
            find_in("x-scheme-handler/tg", &files, &files).as_deref(),
            Some("org.telegram.desktop")
        );
    }

    #[test]
    fn a_web_page_is_no_text_for_the_editor() {
        assert_eq!(usual("text/plain"), usual("text/markdown"));
        assert_eq!(usual("text/html"), None);
        assert!(usual("image/png").is_some());
        assert_eq!(usual("application/pdf"), None);
    }

    #[test]
    fn another_terminal_is_a_choice() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::create_dir(at("apps")).unwrap();
        let (settings, apps) = ([at("")], [at("apps")]);
        assert_eq!(terminal_in(&settings, &apps), None);
        std::fs::write(at("apps/kitty.desktop"), "").unwrap();
        let list = "# mine\n/execarg_default:x\ngone.desktop\nkitty.desktop:new\n";
        std::fs::write(at("xdg-terminals.list"), list).unwrap();
        assert_eq!(terminal_in(&settings, &apps).as_deref(), Some("kitty"));
    }
}
