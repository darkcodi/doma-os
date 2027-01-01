//! What a stranger's app is called, how it looks, and which program starts it. The words come from its own desktop entry, and are
//! kept short and on one line. What runs is decided in here and in the room, and never by the desktop.

use crate::{Error, Found, Kind};
use std::fs;
use std::path::{Component, Path, PathBuf};

const LONGEST: u64 = 256 << 10;
/// Larger pictures are no icons.
const LARGEST: u64 = 4 << 20;
/// Addresses that belong to no single app, or that say nothing about one. Whoever installs an app doesn't choose a browser, a terminal or a
/// program for mail with that. The second line are those that `services/room/src/outside/links.rs` never opens.
const SHARED: &[&str] = &[
    "http",
    "https",
    "ftp",
    "ftps",
    "ws",
    "wss",
    "mailto",
    "tel",
    "sms",
    "sip",
    "sips",
    "xmpp",
    "irc",
    "file",
    "data",
    "javascript",
    "vbscript",
    "blob",
    "about",
    "view-source",
    "x-scheme-handler",
    "ssh",
    "sftp",
    "telnet",
    "rlogin",
    "smb",
    "nfs",
    "dav",
    "davs",
    "vnc",
    "rdp",
    "git",
    "magnet",
    "webcal",
    "geo",
    "news",
    "nntp",
    "ldap",
    "ldaps",
    "trash",
    "admin",
    "computer",
    "network",
    "recent",
];

#[derive(Debug, Default)]
pub(crate) struct Entry {
    file: String,
    name: String,
    comment: String,
    icon: String,
    exec: String,
    categories: String,
    window: String,
    opens: String,
    terminal: bool,
    hidden: bool,
}

/// Completes what is known about the app whose files are in `files`.
pub(crate) fn find(files: &Path, kind: Kind, found: Found) -> Result<Found, Error> {
    choose(files, kind, found, entries(files, kind))
}

pub(crate) fn entries(files: &Path, kind: Kind) -> Vec<Entry> {
    let places: &[&str] = match kind {
        Kind::AppImage => &["", "usr/share/applications"],
        _ => &["usr/share/applications", "usr/local/share/applications"],
    };
    places
        .iter()
        .flat_map(|place| read_all(files, place))
        .filter(|entry| !entry.exec.is_empty())
        .collect()
}

pub(crate) fn choose(
    files: &Path,
    kind: Kind,
    mut found: Found,
    mut entries: Vec<Entry>,
) -> Result<Found, Error> {
    // The app itself, and not one of its helpers.
    let package = found.package.to_lowercase();
    entries.sort_by_key(|entry| {
        let file = entry.file.to_lowercase();
        (entry.hidden, package.is_empty() || !file.contains(&package))
    });
    let mut command = None;
    for (at, entry) in entries.iter().enumerate() {
        if let Some(start) = start(files, kind, entry) {
            command = Some((at, start));
            break;
        }
    }
    let (entry, command) = match command {
        Some((at, command)) => (entries.swap_remove(at), command),
        None if kind == Kind::AppImage && inside(files, "AppRun").is_some() => {
            (Entry::default(), vec!["%U".into()])
        }
        None => return Err(Error::NoApp),
    };
    let first = |choices: [&str; 3]| {
        let choice = choices.into_iter().map(|text| short(text, 60));
        choice
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or_default()
    };
    let file = entry.file.trim_end_matches(".desktop");
    found.title = first([&entry.name, &found.package, file]);
    found.package = first([
        &found.package,
        file.rsplit('.').next().unwrap_or(""),
        &entry.name,
    ]);
    found.version = short(&found.version, 40);
    found.comment = short(&entry.comment, 200);
    found.categories = categories(&entry.categories);
    found.window = short(&entry.window, 100);
    found.terminal = entry.terminal;
    found.links = Some(links(&entry.opens));
    found.command = command;
    found.icon = icon(files, &entry.icon);
    Ok(found)
}

/// How the app of this entry starts in the room. `None` if its program isn't there.
fn start(files: &Path, kind: Kind, entry: &Entry) -> Option<Vec<String>> {
    let words = words(&entry.exec);
    match kind {
        // It sets up what the program needs, and starts it.
        Kind::AppImage => inside(files, "AppRun").map(|_| {
            let rest = words.into_iter().skip(1);
            rest.filter(|word| word != "--no-sandbox").collect()
        }),
        _ => program(files, words),
    }
}

/// The links of an app that was unpacked before Doma kept them. Only the entry that it was made from counts: the packages that it needs are
/// in the same folder, and have entries of their own.
pub(crate) fn links_of(files: &Path, kind: Kind, found: &Found) -> Vec<String> {
    let is_it = |entry: &Entry| {
        short(&entry.name, 60) == found.title
            && short(&entry.comment, 200) == found.comment
            && short(&entry.window, 100) == found.window
            && start(files, kind, entry).as_ref() == Some(&found.command)
    };
    let entry = entries(files, kind).into_iter().find(is_it);
    entry.map(|entry| links(&entry.opens)).unwrap_or_default()
}

/// The kinds of address that only this app opens, such as `claude` for `claude://`. It says so itself, so only plain names count. Files stay
/// with the apps that open them now.
fn links(said: &str) -> Vec<String> {
    let mut found = Vec::new();
    for kind in said.split(';') {
        let Some(name) = kind.trim().strip_prefix("x-scheme-handler/") else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        let is_name = name.len() <= 64
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+.-".contains(c));
        if is_name && !SHARED.contains(&&*name) && !found.contains(&name) {
            found.push(name);
        }
    }
    found.truncate(20);
    found
}

/// Links as `MimeType` has them.
pub(crate) fn kinds(links: &[String]) -> String {
    let kinds = links.iter().map(|name| format!("x-scheme-handler/{name};"));
    kinds.collect()
}

/// What an entry says that somebody else has written, for one of Doma's own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    pub title: String,
    pub comment: String,
    /// With a semicolon after each.
    pub categories: String,
    pub window: String,
    /// The links that only it opens, as `MimeType` has them.
    pub links: String,
    /// The words of its command.
    pub command: Vec<String>,
}

/// Reads the entry at `path` in `files`. `None` if it isn't there, or leads out.
pub fn shown(files: &Path, path: &str) -> Option<Shown> {
    let (place, name) = path.rsplit_once('/')?;
    let entry = read_all(files, place)
        .into_iter()
        .find(|entry| entry.file == name)?;
    Some(Shown {
        title: short(&entry.name, 60),
        comment: short(&entry.comment, 200),
        categories: categories(&entry.categories)
            .into_iter()
            .map(|name| name + ";")
            .collect(),
        window: short(&entry.window, 100),
        links: kinds(&links(&entry.opens)),
        command: words(&entry.exec),
    })
}

fn categories(said: &str) -> Vec<String> {
    let is_name = |name: &&str| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    said.split(';')
        .filter(is_name)
        .take(20)
        .map(String::from)
        .collect()
}

/// One line of plain letters.
pub(crate) fn short(text: &str, most: usize) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(u32::from(c), 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f | 0xfeff)
    };
    let text = text.replace(odd, " ");
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").chars().take(most).collect()
}

/// A file of the app by its path in there. `None` if it isn't there, or a link leads out.
pub(crate) fn inside(files: &Path, path: &str) -> Option<PathBuf> {
    let root = files.canonicalize().ok()?;
    let path = root
        .join(path.trim_start_matches('/'))
        .canonicalize()
        .ok()?;
    (path.starts_with(&root) && path.is_file()).then_some(path)
}

fn read_all(files: &Path, place: &str) -> Vec<Entry> {
    let Some(folder) = files.canonicalize().ok() else {
        return Vec::new();
    };
    let Ok(found) = fs::read_dir(folder.join(place)) else {
        return Vec::new();
    };
    let names = found.flatten().take(1000).map(|entry| entry.file_name());
    let mut names: Vec<String> = names
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.ends_with(".desktop"))
        .collect();
    names.sort_unstable();
    names
        .into_iter()
        .filter_map(|name| {
            let path = inside(files, &format!("{place}/{name}"))?;
            if path.metadata().ok()?.len() > LONGEST {
                return None;
            }
            let text = fs::read(path).ok()?;
            Some(read(name, &String::from_utf8_lossy(&text)))
        })
        .collect()
}

fn read(file: String, text: &str) -> Entry {
    let mut entry = Entry {
        file,
        ..Entry::default()
    };
    let mut is_in = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            is_in = line == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| is_in) else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "Name" => entry.name = value.into(),
            "Comment" => entry.comment = value.into(),
            "Icon" => entry.icon = value.into(),
            "Exec" => entry.exec = value.into(),
            "Categories" => entry.categories = value.into(),
            "StartupWMClass" => entry.window = value.into(),
            "MimeType" => entry.opens = value.into(),
            "Terminal" => entry.terminal = value == "true",
            "NoDisplay" | "Hidden" => entry.hidden |= value == "true",
            _ => {}
        }
    }
    entry
}

/// Splits an Exec line into its words. What it says about quotes is odd enough, so nothing else gets a meaning.
fn words(exec: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let exec = exec.replace("\\\\", "\\");
    let mut letters = exec.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => word.get_or_insert_default().extend(letters.next()),
            letter if letter.is_whitespace() && !quoted => words.extend(word.take()),
            letter => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    words
}

/// The words with the program as it is called in the room. `None` if the package has none like that.
fn program(files: &Path, mut words: Vec<String>) -> Option<Vec<String>> {
    // `env NAME=value program` says something for the program, which still counts.
    let is_env = |word: &String| word == "env" || word == "/usr/bin/env";
    let first = match words.first().is_some_and(is_env) {
        true => {
            1 + words[1..]
                .iter()
                .take_while(|word| word.contains('='))
                .count()
        }
        false => 0,
    };
    let name = words.get(first)?.clone();
    let path = match name.starts_with('/') {
        true => {
            let plain = Path::new(&name)
                .components()
                .all(|part| !matches!(part, Component::ParentDir));
            (plain && inside(files, &name).is_some()).then_some(name)
        }
        false if name.contains('/') => None,
        false => {
            let usual = [
                "/usr/bin",
                "/bin",
                "/usr/games",
                "/usr/local/bin",
                "/usr/sbin",
            ];
            let mut usual = usual.iter().map(|folder| format!("{folder}/{name}"));
            usual.find(|path| inside(files, path).is_some())
        }
    };
    let last = words[first]
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    // A script that runs on the way in often puts a link into `/usr/bin`, and none runs here. So the program is looked for.
    let path = path.or_else(|| {
        let around = ["opt", "usr/lib", "usr/share", "usr/lib64", "opt/apps"].iter();
        let mut found = around.flat_map(|place| {
            let folders = fs::read_dir(files.join(place))
                .into_iter()
                .flatten()
                .flatten();
            let folders = folders
                .take(2000)
                .filter_map(|entry| entry.file_name().into_string().ok());
            folders
                .map(|folder| format!("/{place}/{folder}/{last}"))
                .collect::<Vec<_>>()
        });
        found.find(|path| inside(files, path).is_some())
    });
    if let Some(path) = path {
        words[first] = path;
        return Some(words);
    }
    // `java -jar /usr/share/app/app.jar`: the system has the program, and the package the rest.
    let its = words[first + 1..]
        .iter()
        .any(|word| word.starts_with('/') && inside(files, word).is_some());
    its.then_some(words)
}

/// The path of the icon in the app's files.
fn icon(files: &Path, name: &str) -> Option<String> {
    let root = files.canonicalize().ok()?;
    let mut paths = Vec::new();
    if name.starts_with('/') {
        paths.push(name.to_owned());
    } else if !name.is_empty() && !name.contains('/') {
        let has_end = [".png", ".svg"].iter().any(|end| name.ends_with(end));
        if has_end {
            paths.push(name.to_owned());
            paths.push(format!("usr/share/pixmaps/{name}"));
        }
        let name = name.trim_end_matches(".png").trim_end_matches(".svg");
        for size in [
            "64x64",
            "128x128",
            "256x256",
            "48x48",
            "512x512",
            "32x32",
            "1024x1024",
        ] {
            paths.push(format!("usr/share/icons/hicolor/{size}/apps/{name}.png"));
        }
        paths.push(format!("{name}.png"));
        paths.push(format!("usr/share/pixmaps/{name}.png"));
        paths.push(format!("usr/share/icons/hicolor/scalable/apps/{name}.svg"));
        paths.push(format!("{name}.svg"));
        paths.push(format!("usr/share/pixmaps/{name}.svg"));
    }
    paths.push(".DirIcon".into());
    paths.iter().find_map(|path| {
        let path = inside(files, path)?;
        let is_small = path.metadata().ok()?.len() <= LARGEST;
        let inner = path.strip_prefix(&root).ok()?.to_str()?;
        is_small.then(|| inner.to_owned())
    })
}

/// One word of an Exec line in a desktop file.
fn quoted(word: &str) -> String {
    // These stand for the files that the app opens.
    if matches!(word, "%f" | "%F" | "%u" | "%U") {
        return word.into();
    }
    let mut text = String::from("\"");
    for letter in word.chars() {
        match letter {
            '"' | '`' | '$' => text.extend(['\\', '\\', letter]),
            '\\' => text.push_str("\\\\\\\\"),
            '%' => text.push_str("%%"),
            letter if letter.is_control() => {}
            letter => text.push(letter),
        }
    }
    text + "\""
}

/// The Exec line for `command`, with each word quoted except file and address codes.
pub(crate) fn exec_line(command: &[String]) -> String {
    let command: Vec<String> = command.iter().map(|word| quoted(word)).collect();
    command.join(" ")
}

/// How an entry for a downloaded app starts it outside of Doma's session manager, such as from a host browser or `xdg-open`.
/// Unquoted, because `xdg-open`'s generic desktop-file launcher splits `Exec` without stripping quotes.
pub(crate) fn room_exec(id: &str) -> String {
    format!("Exec=doma-room open {id} %U")
}

/// Whether this desktop file starts the app through `doma-room open` and keeps the inner command in `X-Doma-Exec`.
pub(crate) fn is_room_entry(text: &str, id: &str) -> bool {
    let expected = room_exec(id);
    let mut inside = false;
    let mut has_exec = false;
    let mut has_inner = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            continue;
        }
        if !inside {
            continue;
        }
        if line == expected {
            has_exec = true;
        } else if line.starts_with("X-Doma-Exec=") {
            has_inner = true;
        }
    }
    has_exec && has_inner
}

/// The MIME types named in `[Desktop Entry]`, unless the entry is hidden.
pub(crate) fn mime_types(text: &str) -> Vec<String> {
    let mut inside = false;
    let mut found = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| inside) else {
            continue;
        };
        match key.trim_end() {
            "Hidden" if value.trim() == "true" => return Vec::new(),
            "MimeType" => {
                for kind in value.split(';').map(str::trim) {
                    if kind.contains('/')
                        && !kind.contains(['=', '[', ']'])
                        && !kind.chars().any(char::is_whitespace)
                    {
                        found.push(kind.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// The desktop file for a downloaded app: `Exec` goes through `doma-room open` so host apps (like an unisolated browser)
/// can launch it, while `X-Doma-Exec` keeps the command for inside the room.
pub(crate) fn download_desktop_file(
    id: &str,
    title: &str,
    comment: &str,
    icon: &str,
    command: &[String],
    keys: &[(&str, &str)],
) -> String {
    let escaped = |text: &str| short(text, 4096).replace('\\', "\\\\");
    let mut text = format!(
        "[Desktop Entry]\nType=Application\nName={}\n{}\n",
        escaped(title),
        room_exec(id),
    );
    let all = [("Comment", comment), ("Icon", icon)];
    for (key, value) in all
        .iter()
        .chain(keys)
        .filter(|(_, value)| !value.is_empty())
    {
        text += &format!("{key}={}\n", escaped(value));
    }
    // `exec_line` already escapes quotes and backslashes for Desktop Entry parsing.
    text += &format!("X-Doma-Exec={}\n", exec_line(command));
    text
}

/// The desktop file for an app from a file or from Flathub. `keys` come at the end, as they are.
pub fn desktop_file(
    title: &str,
    comment: &str,
    icon: &str,
    command: &[String],
    keys: &[(&str, &str)],
) -> String {
    let escaped = |text: &str| short(text, 4096).replace('\\', "\\\\");
    let mut text = format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={}\n",
        escaped(title),
        exec_line(command),
    );
    let all = [("Comment", comment), ("Icon", icon)];
    for (key, value) in all
        .iter()
        .chain(keys)
        .filter(|(_, value)| !value.is_empty())
    {
        text += &format!("{key}={}\n", escaped(value));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exec_line_comes_apart_and_together() {
        let line = r#"env A=b "/opt/My App/app" --name="a b" %U"#;
        assert_eq!(
            words(line),
            ["env", "A=b", "/opt/My App/app", "--name=a b", "%U"]
        );
        assert_eq!(words(r#""a \"b\" c" ''"#), ["a \"b\" c", "''"]);
        assert!(words("  ").is_empty());
        for word in ["plain", "with room", "50%", "a\"b", "$HOME", "back\\slash"] {
            // As a desktop reads it: first the escapes of a value, then the quotes, then the codes.
            assert_eq!(words(&quoted(word)), [word.replace('%', "%%")], "{word}");
        }
    }

    #[test]
    fn an_app_gets_only_links_of_its_own() {
        let said = "x-scheme-handler/claude; x-scheme-handler/HTTPS;x-scheme-handler/Claude;text/plain;x-scheme-handler/ssh;\
            x-scheme-handler/;x-scheme-handler/a b;x-scheme-handler/a=b;x-scheme-handler/1a;x-scheme-handler/ä;x-scheme-handler/web+app";
        assert_eq!(links(said), ["claude", "web+app"]);
        let many: String = (0..100)
            .map(|n| format!("x-scheme-handler/a{n};"))
            .collect();
        assert_eq!(links(&many).len(), 20);
        assert!(links(&format!("x-scheme-handler/{}", "a".repeat(65))).is_empty());
    }

    #[test]
    fn a_name_can_not_add_a_line() {
        let text = desktop_file("A\nExec=evil", "", "", &["a\nb".into()], &[]);
        assert_eq!(
            text,
            "[Desktop Entry]\nType=Application\nName=A Exec=evil\nExec=\"ab\"\n"
        );
    }
}
