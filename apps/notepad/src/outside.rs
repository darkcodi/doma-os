//! The rest of the desktop, as Notepad needs it.

use std::{
    future::Future,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use doma_printing::window;
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, process::Command, sync::Mutex};
use zbus::OwnedFd;

use crate::format::{ENCODINGS, Ends, Format};

/// How many files the menu lists.
const MOST_RECENT: usize = 8;

/// What the dialog for files is about.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Open {
        folder: Option<PathBuf>,
    },
    Save {
        folder: Option<PathBuf>,
        name: String,
        format: Format,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// None if somebody has cancelled.
    pub files: Vec<PathBuf>,
    /// Only from saving.
    pub format: Option<Format>,
}

type Soon<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Tests have one of their own.
pub trait Outside: Send + Sync + 'static {
    /// Shows the dialog for files. The error is for the log.
    fn pick(&self, ask: Ask) -> Soon<Result<Answer, String>>;
    /// As long as there is a reason, the computer asks before it shuts down.
    fn hold(&self, why: Option<String>) -> Soon<()>;
    /// The texts that were opened last, the latest first. Reads the disk.
    fn recent(&self) -> Vec<PathBuf>;
    /// Puts one at the top of that list. Writes to the disk.
    fn remember(&self, file: &Path);
    /// Where drafts are kept.
    fn drafts(&self) -> PathBuf;
    /// Shows the print window with this text, and waits until it is gone. The error is for the log.
    fn print(&self, ask: &window::Ask, text: &[Arc<str>]) -> Result<(), String> {
        window::show(ask, text.iter().map(|part| part.as_bytes()))
    }
}

/// The real one.
#[derive(Debug, Default)]
pub struct Desktop {
    /// The number of the latest reason, and what logind gave for it. It counts as long as that is open.
    held: Arc<(AtomicU64, Mutex<Option<OwnedFd>>)>,
}

impl Desktop {
    pub fn new() -> Arc<Desktop> {
        Arc::default()
    }
}

impl Outside for Desktop {
    fn pick(&self, ask: Ask) -> Soon<Result<Answer, String>> {
        Box::pin(async move { pick(&ask).await })
    }

    fn hold(&self, why: Option<String>) -> Soon<()> {
        let held = self.held.clone();
        let own = held.0.fetch_add(1, Ordering::Relaxed) + 1;
        Box::pin(async move {
            let mut now = held.1.lock().await;
            if held.0.load(Ordering::Relaxed) != own {
                // There is a newer reason, or none any more.
                return;
            }
            let new = match why {
                Some(why) => match inhibit(&why).await {
                    Ok(new) => Some(new),
                    Err(error) => {
                        tracing::warn!("Nobody will ask before the computer shuts down: {error}");
                        None
                    }
                },
                None => None,
            };
            *now = new;
        })
    }

    fn recent(&self) -> Vec<PathBuf> {
        let Some(data) = data() else {
            return Vec::new();
        };
        let all = doma_platform::recent::read(&data, 100).into_iter();
        let texts = all.filter(|recent| is_text(&recent.mime));
        texts.map(|recent| recent.path).take(MOST_RECENT).collect()
    }

    fn remember(&self, file: &Path) {
        let Some(data) = data() else { return };
        let now = jiff::Timestamp::now()
            .strftime("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        if let Err(error) = doma_platform::recent::add(&data, file, mime(file), "Notepad", &now) {
            tracing::warn!("The list of files used last can't be written: {error}");
        }
    }

    fn drafts(&self) -> PathBuf {
        let state = std::env::var_os("DOMA_STATE").filter(|folder| !folder.is_empty());
        let own = state
            .map(PathBuf::from)
            .or_else(|| Some(std::env::home_dir()?.join(".local/state/doma")));
        own.unwrap_or_else(std::env::temp_dir).join("notepad")
    }
}

fn data() -> Option<PathBuf> {
    let named = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let named = named.filter(|folder| folder.is_absolute());
    named.or_else(|| Some(std::env::home_dir()?.join(".local/share")))
}

fn mime(file: &Path) -> &'static str {
    match file.extension().and_then(|ending| ending.to_str()) {
        Some("md" | "markdown") => "text/markdown",
        Some("toml") => "application/toml",
        Some("json") => "application/json",
        Some("yaml" | "yml") => "application/yaml",
        Some("csv") => "text/csv",
        Some("sh") => "application/x-shellscript",
        _ => "text/plain",
    }
}

fn is_text(mime: &str) -> bool {
    let known = [
        "application/toml",
        "application/json",
        "application/yaml",
        "application/x-shellscript",
        "application/xml",
    ];
    mime != "text/html" && mime.starts_with("text/") || known.contains(&mime)
}

/// A place at logind that the desktop asks before it shuts down. It says who waits, and why.
async fn inhibit(why: &str) -> zbus::Result<OwnedFd> {
    let bus = zbus::Connection::system().await?;
    let answer = bus
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &("shutdown", "Notepad", why, "block"),
        )
        .await?;
    answer.body().deserialize()
}

/// The dialog that all apps have, in a process of its own: `doma-portal dialog` reads a question and writes an answer.
async fn pick(ask: &Ask) -> Result<Answer, String> {
    let own =
        doma_beside::program().map_err(|error| format!("Notepad can't find itself: {error}"))?;
    let program = own.with_file_name("doma-portal");
    let mut dialog = Command::new(program)
        .arg("dialog")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("The dialog didn't start: {error}"))?;
    if let Some(mut to) = dialog.stdin.take() {
        let line = format!("{}\n", question(ask));
        to.write_all(line.as_bytes())
            .await
            .map_err(|error| error.to_string())?;
    }
    let done = dialog
        .wait_with_output()
        .await
        .map_err(|error| error.to_string())?;
    let line = done
        .stdout
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    let answer = serde_json::from_slice(line)
        .map_err(|_| format!("The dialog ended without an answer ({})", done.status))?;
    Ok(answered(&answer, ask))
}

/// As `doma_portal::dialogs::Request` reads it.
fn question(ask: &Ask) -> Value {
    match ask {
        Ask::Open { folder } => json!({
            "dialog": "files",
            "asking": { "id": "notepad", "name": "Notepad" },
            "title": "Open",
            "accept": "Open",
            "purpose": { "open": { "multiple": true } },
            "folder": folder.as_deref().map(address),
        }),
        Ask::Save {
            folder,
            name,
            format,
        } => {
            let known = ENCODINGS.iter().any(|(own, _)| *own == format.encoding);
            let own = (!known).then_some((format.encoding.as_str(), format.encoding.as_str()));
            let encodings: Vec<_> = ENCODINGS.into_iter().chain(own).collect();
            let ends: &[Ends] = match format.ends {
                Ends::Linux | Ends::Windows => &[Ends::Linux, Ends::Windows],
                Ends::Mac => &[Ends::Linux, Ends::Windows, Ends::Mac],
                Ends::Mixed => &[Ends::Linux, Ends::Windows, Ends::Mixed],
            };
            let ends_of = |ends: Ends| serde_json::to_value(ends).unwrap_or_default();
            json!({
                "dialog": "files",
                "asking": { "id": "notepad", "name": "Notepad" },
                "title": "Save as",
                "accept": "Save",
                "purpose": { "save": { "name": name } },
                "folder": folder.as_deref().map(address),
                "choices": [
                    { "id": "encoding", "label": "Encoding", "options": encodings, "value": format.encoding },
                    {
                        "id": "ends",
                        "label": "Lines end as on",
                        "options": ends.iter().map(|ends| json!([ends_of(*ends), ends.name()])).collect::<Vec<_>>(),
                        "value": ends_of(format.ends),
                    },
                ],
            })
        }
    }
}

fn answered(answer: &Value, ask: &Ask) -> Answer {
    let files = answer["files"].as_array().into_iter().flatten();
    let files = files.filter_map(|file| path(file.as_str()?)).collect();
    let chosen = |id: &str| {
        let all = answer["choices"].as_array()?;
        let one = all.iter().find(|one| one[0] == id)?;
        Some(one[1].clone())
    };
    let format = match ask {
        Ask::Open { .. } => None,
        Ask::Save { format, .. } => {
            let encoding = chosen("encoding").and_then(|name| Some(name.as_str()?.to_string()));
            let encoding = encoding.unwrap_or_else(|| format.encoding.clone());
            Some(Format {
                // UTF-16 can't do without, and nobody else gets one that wasn't there.
                mark: encoding.starts_with("UTF-16") || format.mark && encoding == "UTF-8",
                encoding,
                ends: chosen("ends")
                    .and_then(|ends| serde_json::from_value(ends).ok())
                    .unwrap_or(format.ends),
            })
        }
    };
    Answer { files, format }
}

fn address(path: &Path) -> String {
    let mut address = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                address.push(char::from(*byte))
            }
            _ => address.push_str(&format!("%{byte:02X}")),
        }
    }
    address
}

pub(crate) fn path(address: &str) -> Option<PathBuf> {
    let path = address.strip_prefix("file://")?.as_bytes();
    let mut bytes = Vec::with_capacity(path.len());
    let mut at = 0;
    while at < path.len() {
        if path[at] == b'%' {
            let digits = str::from_utf8(path.get(at + 1..at + 3)?).ok()?;
            bytes.push(u8::from_str_radix(digits, 16).ok()?);
            at += 3;
        } else {
            bytes.push(path[at]);
            at += 1;
        }
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_portal::dialogs::{self, Purpose, Request};

    #[test]
    fn the_dialog_understands_the_question_and_is_understood() {
        let format = Format {
            encoding: "windows-1251".into(),
            ..Format::default()
        };
        let save = Ask::Save {
            folder: Some("/home/ana/Два слова".into()),
            name: "notes.txt".into(),
            format,
        };
        let Request::Files(asked) = serde_json::from_value(question(&save)).unwrap() else {
            panic!("another question");
        };
        assert_eq!(
            asked.folder.as_deref(),
            Some(Path::new("/home/ana/Два слова"))
        );
        assert_eq!(
            asked.purpose,
            Purpose::Save {
                name: "notes.txt".into()
            }
        );
        assert_eq!(
            (
                asked.choices[0].value.as_str(),
                asked.choices[1].value.as_str()
            ),
            ("windows-1251", "linux")
        );
        assert_eq!(asked.choices[1].options.len(), 2);

        let answer = dialogs::Answer::Files {
            files: vec!["/home/ana/a b.txt".into()],
            filter: None,
            choices: vec![
                ("encoding".into(), "UTF-16LE".into()),
                ("ends".into(), "windows".into()),
            ],
        };
        let heard = answered(&serde_json::to_value(answer).unwrap(), &save);
        assert_eq!(heard.files, [PathBuf::from("/home/ana/a b.txt")]);
        let format = heard.format.unwrap();
        assert_eq!(
            (format.name().as_str(), format.mark, format.ends),
            ("UTF-16", true, Ends::Windows)
        );

        let open = Ask::Open { folder: None };
        assert!(matches!(
            serde_json::from_value(question(&open)),
            Ok(Request::Files(_))
        ));
        assert!(
            answered(&serde_json::to_value(dialogs::Answer::No).unwrap(), &open)
                .files
                .is_empty()
        );
    }
}
