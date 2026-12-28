//! What Paint asks of others: the windows to open and to save a file.

use std::{
    ffi::OsStr,
    future::Future,
    io::Write,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    pin::Pin,
    process::{Command, Stdio},
};

use doma_printing::window;
use serde_json::{Value, json};

use crate::{files::Form, image::Flat};

/// Where a picture comes from or goes to.
#[derive(Debug, Clone, PartialEq)]
pub enum Wanted {
    Open,
    /// With the name and the kind that it probably gets.
    Save(String, Form),
}

/// What somebody chose: the file, and the kind that was set.
pub type Chosen = Option<(PathBuf, Option<Form>)>;

/// The real one is [`Desk`]. Tests have one of their own. Everything here may take as long as it takes.
pub trait Outside: Send + Sync + 'static {
    /// Asks for a file. `handle` is the window that asks, and the folder is where to begin.
    fn choose(
        &self,
        wanted: Wanted,
        folder: Option<PathBuf>,
        handle: String,
    ) -> Result<Chosen, String>;
    /// Has the desktop ask before the computer shuts down, for this reason, as long as what comes back is kept.
    fn hold(&self, why: String) -> Holding;
    /// Where pictures are kept that nobody has saved yet.
    fn drafts(&self) -> PathBuf;
    /// Shows the print window with this picture, and waits until it is gone. `handle` is the window that asks.
    fn print(&self, title: String, picture: Flat, handle: String) -> Result<(), String> {
        let what = window::Content::Pixels {
            width: picture.width as u32,
            height: picture.height as u32,
        };
        let ask = window::Ask {
            app: "paint".into(),
            window: handle,
            title,
            what,
        };
        let pixels = picture.pixels.iter().map(|pixel| {
            let by = |part: u8| ((u32::from(part) * u32::from(pixel[3]) + 127) / 255) as u8;
            [by(pixel[0]), by(pixel[1]), by(pixel[2]), pixel[3]]
        });
        let pixels: Vec<[u8; 4]> = pixels.collect();
        window::show(&ask, [pixels.as_flattened()])
    }
}

/// Keeps the computer from shutting down without a question.
pub type Hold = zbus::OwnedFd;
type Holding = Pin<Box<dyn Future<Output = Result<Hold, String>> + Send>>;

pub struct Desk;

impl Outside for Desk {
    fn choose(
        &self,
        wanted: Wanted,
        folder: Option<PathBuf>,
        handle: String,
    ) -> Result<Chosen, String> {
        let program = doma_beside::program().map_err(|error| error.to_string())?;
        let mut window = Command::new(program.with_file_name("doma-portal"))
            .arg("dialog")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| format!("The window for files doesn't open: {error}."))?;
        if let Some(mut to) = window.stdin.take() {
            let mut line = question(&wanted, folder.as_deref(), &handle).to_string();
            line.push('\n');
            // A window that ends before it has read this says so with its missing answer.
            let _ = to.write_all(line.as_bytes());
        }
        let answer = window
            .wait_with_output()
            .map_err(|error| error.to_string())?;
        answered(&answer.stdout).ok_or("The window for files has ended without an answer.".into())
    }

    fn hold(&self, why: String) -> Holding {
        Box::pin(async move {
            let asked = async {
                let bus = zbus::Connection::system().await?;
                let answer = bus
                    .call_method(
                        Some("org.freedesktop.login1"),
                        "/org/freedesktop/login1",
                        Some("org.freedesktop.login1.Manager"),
                        "Inhibit",
                        &("shutdown", "Paint", why.as_str(), "block"),
                    )
                    .await?;
                answer.body().deserialize::<Hold>()
            };
            asked.await.map_err(|error: zbus::Error| error.to_string())
        })
    }

    fn drafts(&self) -> PathBuf {
        let state = std::env::var_os("DOMA_STATE").filter(|folder| !folder.is_empty());
        let own = state
            .map(PathBuf::from)
            .or_else(|| Some(std::env::home_dir()?.join(".local/state/doma")));
        own.unwrap_or_else(std::env::temp_dir).join("paint")
    }
}

/// As `doma_portal::dialogs::Request` reads it.
fn question(wanted: &Wanted, folder: Option<&Path>, handle: &str) -> Value {
    let filter = |name: String, endings: Vec<&str>| {
        let globs = endings
            .iter()
            .map(|end| json!({ "glob": format!("*.{end}") }));
        json!({ "name": name, "patterns": globs.collect::<Vec<_>>() })
    };
    let (title, accept, purpose, filters, at) = match wanted {
        Wanted::Open => {
            let all = Form::ALL.iter().flat_map(|form| form.endings());
            let filters = vec![
                filter("Pictures".into(), all.copied().collect()),
                json!({ "name": "All files", "patterns": [{ "glob": "*" }] }),
            ];
            let purpose = json!({ "open": {} });
            ("Open", "Open", purpose, filters, 0)
        }
        Wanted::Save(name, form) => {
            let one = |form: &Form| {
                let (name, ending) = (form.name(), form.endings()[0]);
                filter(format!("{name} (*.{ending})"), form.endings().to_vec())
            };
            let at = Form::ALL.iter().position(|own| own == form);
            let purpose = json!({ "save": { "name": name } });
            let filters = Form::ALL.iter().map(one).collect();
            ("Save as", "Save", purpose, filters, at.unwrap_or(0))
        }
    };
    json!({
        "dialog": "files",
        "asking": { "id": "paint", "name": "Paint", "window": format!("wayland:{handle}") },
        "title": title,
        "accept": accept,
        "purpose": purpose,
        "folder": folder.map(address),
        "filters": filters,
        "filter": at,
    })
}

fn answered(line: &[u8]) -> Option<Chosen> {
    let answer: Value = serde_json::from_slice(line.trim_ascii()).ok()?;
    if answer["answer"] == "no" {
        return Some(None);
    }
    let (list, filter) = (answer.get("files")?, answer.get("filter"));
    let path = path(list.get(0)?.as_str()?)?;
    let form = filter
        .and_then(Value::as_u64)
        .and_then(|at| Form::ALL.get(at as usize).copied());
    Some(Some((path, form)))
}

fn address(path: &Path) -> String {
    let mut text = "file://".to_string();
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => text.push(char::from(*byte)),
            byte if byte.is_ascii_alphanumeric() => text.push(char::from(*byte)),
            byte => text.push_str(&format!("%{byte:02X}")),
        }
    }
    text
}

/// The path in an address of a file on this computer.
pub fn path(address: &str) -> Option<PathBuf> {
    let text = address.strip_prefix("file://")?.as_bytes();
    let mut bytes = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let code = text.get(at + 1..at + 3).filter(|_| text[at] == b'%');
        let code =
            code.and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        bytes.push(code.unwrap_or(text[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(bytes));
    path.is_absolute().then_some(path)
}

/// A name for people, also if it isn't text.
pub fn called(path: &Path) -> String {
    let name: &OsStr = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_goes_there_and_back() {
        for name in [
            "/home/ana/Pictures/Screen 2026-12-27 10.41.07.png",
            "/tmp/100% ü.png",
        ] {
            assert_eq!(path(&address(Path::new(name))), Some(PathBuf::from(name)));
        }
        assert_eq!(path("https://doma.os/a.png"), None);
    }

    #[test]
    fn a_question_asks_for_what_paint_can_write() {
        let wanted = Wanted::Save("Untitled.png".into(), Form::Jpeg);
        let asked = question(&wanted, Some(Path::new("/home/ana/Pictures")), "abc");
        assert_eq!(asked["asking"]["window"], "wayland:abc");
        assert_eq!(asked["folder"], "file:///home/ana/Pictures");
        assert_eq!(asked["filter"], 1);
        assert_eq!(asked["filters"][0]["name"], "PNG (*.png)");
    }
}
