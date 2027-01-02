//! Which app opens a kind of address, such as a web page. The session starts it, see [`Session::open`](crate::Session).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What the browser says that it opens.
pub const WEB: &str = "x-scheme-handler/https";
/// The same for whatever writes mail.
pub const MAIL: &str = "x-scheme-handler/mailto";

/// Which app opens what, in the order in which it counts. Doma writes the first one, from `[open-with]` of the profile and from
/// what it remembers (`takeover.rs` in the session manager). Other programs and people write the second. Every folder for
/// settings can have both.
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

/// The ID of the usual app for files of this kind, whether it is installed or not. Notepad opens every text, but Picture Viewer
/// not every picture, so `says_so` tells whether an app says that it can.
pub fn usual(kind: &str, says_so: impl Fn(&str) -> bool) -> Option<&'static str> {
    let app = USUAL.iter().find(|(group, _)| kind.starts_with(group))?.1;
    app.filter(|app| kind.starts_with("text/") || says_so(app))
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
    let found = Found::look(kind, settings, apps);
    let usual = usual(kind, |id| found.handlers.contains_key(id));
    let usual = usual.filter(|id| !found.removed.contains(*id) && is_there(id, apps));
    let usual = usual.map(str::to_owned);
    found.chosen.clone().or(usual).or_else(|| found.first())
}

/// Files with a text in them that isn't called `text/…`. Whatever opens `text/plain` opens them, too, if nothing else does.
pub fn is_text(kind: &str) -> bool {
    const TEXTS: [&str; 6] = [
        "application/toml",
        "application/json",
        "application/yaml",
        "application/xml",
        "application/x-shellscript",
        "application/x-desktop",
    ];
    kind.starts_with("text/") || TEXTS.contains(&kind)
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

/// Kinds of files and addresses, and the IDs of apps for each.
pub type Kinds = BTreeMap<String, Vec<String>>;

/// One of the [`LISTS`]. What somebody has only added counts for nothing here, because it is no choice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct List {
    /// The first app that is installed counts.
    pub chosen: Kinds,
    /// Apps that don't get this kind unless somebody chooses them. In Doma's own list, nobody has said yes to them.
    pub removed: Kinds,
}

impl List {
    pub fn read(text: &str) -> List {
        let mut list = List::default();
        let mut group = "";
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                group = line;
                continue;
            }
            let into = match group {
                "[Default Applications]" => &mut list.chosen,
                "[Removed Associations]" => &mut list.removed,
                _ => continue,
            };
            let Some((kind, ids)) = line.split_once('=') else {
                continue;
            };
            let ids = ids.split(';').map(str::trim).filter(|id| !id.is_empty());
            let ids = ids.map(|id| desktop_id(id).to_owned());
            into.entry(kind.trim().to_owned()).or_default().extend(ids);
        }
        list
    }
}

/// What the lists and the apps say about one kind.
struct Found {
    chosen: Option<String>,
    removed: BTreeSet<String>,
    /// Whoever says that it can, and whether menus hide it.
    handlers: BTreeMap<String, bool>,
}

impl Found {
    fn look(kind: &str, settings: &[PathBuf], apps: &[PathBuf]) -> Found {
        let mut removed = BTreeSet::new();
        let mut chosen = None;
        let folders = settings.iter().chain(apps);
        for file in folders.flat_map(|folder| LISTS.map(|list| folder.join(list))) {
            let Ok(text) = std::fs::read_to_string(file) else {
                continue;
            };
            let mut list = List::read(&text);
            let ids = list.chosen.remove(kind).unwrap_or_default();
            // A list that counts more has said no to it.
            let mut ids = ids.into_iter().filter(|id| !removed.contains(id));
            chosen = ids.find(|id| is_there(id, apps));
            if chosen.is_some() {
                break;
            }
            removed.extend(list.removed.remove(kind).unwrap_or_default());
        }
        let handlers = match chosen {
            Some(_) => BTreeMap::new(),
            None => handlers(kind, apps),
        };
        Found {
            chosen,
            removed,
            handlers,
        }
    }

    /// Any app that says it can. One that is hidden from menus is a helper. It is better than nothing.
    fn first(&self) -> Option<String> {
        let allowed = self
            .handlers
            .iter()
            .filter(|(id, _)| !self.removed.contains(*id));
        let first = allowed.min_by_key(|(_, hidden)| **hidden);
        first.map(|(id, _)| id.clone())
    }
}

fn find_in(kind: &str, settings: &[PathBuf], apps: &[PathBuf]) -> Option<String> {
    let found = Found::look(kind, settings, apps);
    found.chosen.clone().or_else(|| found.first())
}

/// Whether an app is installed. The first file with this ID counts, and it can say that there is none.
fn is_there(id: &str, apps: &[PathBuf]) -> bool {
    let file = format!("{id}.desktop");
    let mut texts = apps
        .iter()
        .filter_map(|folder| std::fs::read_to_string(folder.join(&file)).ok());
    texts
        .next()
        .is_some_and(|text| !text.lines().any(|line| line.trim() == "Hidden=true"))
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
    fn an_app_that_got_a_no_opens_nothing_whatever_it_writes() {
        let folder = tempfile::tempdir().unwrap();
        let files = [folder.path().to_owned()];
        let write =
            |name: &str, text: &str| std::fs::write(folder.path().join(name), text).unwrap();
        let kind = "x-scheme-handler/claude";
        let found = || find_in(kind, &files, &files);
        write(
            "claude.desktop",
            &format!("[Desktop Entry]\nMimeType={kind};\n"),
        );
        write(
            "mimeapps.list",
            &format!("[Default Applications]\n{kind}=claude.desktop\n"),
        );
        assert_eq!(found().as_deref(), Some("claude"));
        let removed = format!("[Removed Associations]\n{kind}=claude.desktop\n");
        write("doma-mimeapps.list", &removed);
        assert_eq!(found(), None);
        assert_eq!(find_for_file_in(kind, &files, &files), None);
        // Another one that was there before.
        write(
            "other.desktop",
            &format!("[Desktop Entry]\nMimeType={kind};\n"),
        );
        assert_eq!(found().as_deref(), Some("other"));
        // Somebody says yes, and the list has both for a moment.
        write(
            "doma-mimeapps.list",
            &format!("{removed}[Default Applications]\n{kind}=claude.desktop\n"),
        );
        assert_eq!(found().as_deref(), Some("claude"));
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
        let (yes, no) = (|_: &str| true, |_: &str| false);
        assert_eq!(usual("text/plain", no), usual("text/markdown", no));
        assert_eq!(usual("text/html", yes), None);
        assert!(usual("image/png", yes).is_some());
        assert_eq!(usual("image/x-xcf", no), None);
        assert_eq!(usual("application/pdf", yes), None);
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
