//! Which app opens a kind of address, such as a web page. The session starts it, see [`Session::open`](crate::Session).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What the browser says that it opens.
pub const WEB: &str = "x-scheme-handler/https";
/// The same for whatever writes mail.
pub const MAIL: &str = "x-scheme-handler/mailto";

/// The ID of the app: the one that somebody has chosen, or else the first that is installed. Reads a few files.
pub fn find(kind: &str) -> Option<String> {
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
    let apps: Vec<PathBuf> = apps.iter().map(|data| data.join("applications")).collect();
    find_in(kind, &settings, &apps)
}

fn find_in(kind: &str, settings: &[PathBuf], apps: &[PathBuf]) -> Option<String> {
    let handlers = handlers(kind, apps);
    let chosen = settings.iter().chain(apps).find_map(|folder| {
        let text = std::fs::read_to_string(folder.join("mimeapps.list")).ok()?;
        let line = text.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == kind).then(|| value.to_owned())
        })?;
        let mut ids = line
            .split(';')
            .map(|id| id.trim().trim_end_matches(".desktop"));
        ids.find(|id| handlers.contains_key(*id)).map(str::to_owned)
    });
    // One that is hidden from menus is a helper. It is better than nothing.
    let shown = handlers.iter().find(|(_, hidden)| !**hidden);
    chosen.or_else(|| shown.or(handlers.iter().next()).map(|(id, _)| id.clone()))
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
    }
}
