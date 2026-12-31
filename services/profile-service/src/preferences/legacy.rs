//! One upgrade from the local choices in Doma 0.2.6. The old files are also
//! recovery records. Take only named fields and leave everything else in place.

use super::{Loaded, Result, Service, omit_nulls, own, places};
use crate::Failure;
use doma_profile::{Change, Computers, check_preferences};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// A path relative to Doma's state directory, and a JSON pointer into the old
/// file. The watcher used XDG_STATE_HOME instead of the toolkit's state folder.
struct Source {
    app: &'static str,
    file: &'static str,
    pointer: &'static str,
    fields: &'static str,
}

macro_rules! window {
    ($app:literal, $fields:literal) => {
        window!($app, "/app", $fields)
    };
    ($app:literal, $pointer:literal, $fields:literal) => {
        Source {
            app: $app,
            file: concat!("apps/", $app, ".json"),
            pointer: $pointer,
            fields: $fields,
        }
    };
}

const SOURCES: &[Source] = &[
    window!("calculator", "digit-grouping"),
    window!("devices", "by"),
    window!("events", "log everything oldest-first unfolded columns"),
    window!("explorer", "habits folders"),
    window!("minesweeper", "level own questions"),
    window!("notepad", "/app/settings", "wrap even size status"),
    window!(
        "paint",
        "/app/tools",
        "tool colors palette line filling brush eraser spray covers text-covers letters bold grid mark"
    ),
    window!("printers", "shape"),
    window!("services", "system columns"),
    window!("settings", ""),
    window!("software", "only-installed"),
    window!("solitaire", "back rules status-bar"),
    window!(
        "tasks",
        "tab speed system more applications processes problems startups off"
    ),
    window!("updates", "details"),
    Source {
        app: "terminal",
        file: "apps/terminal-settings.json",
        pointer: "",
        fields: "ground size cursor blinks kept",
    },
    Source {
        app: "print",
        file: "print.json",
        pointer: "",
        fields: "apps",
    },
    Source {
        app: "dialogs",
        file: "dialogs.json",
        pointer: "",
        fields: "hidden sort backwards shape",
    },
    Source {
        app: "watcher",
        file: "watcher.json",
        pointer: "/watched",
        fields: "lowers left-alone",
    },
];

fn folders(value: Value) -> Option<Value> {
    let Value::Array(list) = value else {
        return None;
    };
    let mut folders = Map::new();
    for mut item in list {
        let look = item.as_object_mut()?;
        let Value::String(name) = look.remove("folder")? else {
            return None;
        };
        if look.get("sort").and_then(Value::as_str) == Some("after-reboot") {
            look.insert("sort".into(), "after-restart".into());
        }
        folders.insert(name, item);
    }
    Some(Value::Object(folders))
}

impl Source {
    fn take(&self, saved: &mut Value) -> Option<Value> {
        let old = saved.pointer_mut(self.pointer)?.as_object_mut()?;
        let mut choices = Map::new();
        if self.app == "settings" {
            // The pages are saved even when the main window isn't open.
            if let Some(window) = old.get_mut("window").and_then(Value::as_object_mut)
                && let Some(shape) = window.remove("shape")
            {
                choices.insert("shape".into(), shape);
            }
            if let Some(power) = old
                .get_mut("pages")
                .and_then(|pages| pages.get_mut("power"))
                .and_then(Value::as_object_mut)
                && let Some(each) = power.remove("each")
            {
                choices.insert("show-each-battery".into(), each);
            }
        }
        if self.app == "printers"
            && let Some(queues) = old.get_mut("queues").and_then(Value::as_array_mut)
        {
            let mut bars = Map::new();
            for queue in queues {
                if let Some(short) = queue.as_object_mut().and_then(|q| q.remove("short"))
                    && short == true
                    && let Some(id) = queue["id"]
                        .as_str()
                        .filter(|id| doma_profile::printer_id(id))
                {
                    bars.insert(id.into(), false.into());
                }
            }
            if !bars.is_empty() {
                choices.insert("status-bars".into(), bars.into());
            }
        }
        for field in self.fields.split_ascii_whitespace() {
            let Some(value) = old.remove(field) else {
                continue;
            };
            let value = match (self.app, field) {
                ("minesweeper", "level") if value.is_null() => "custom".into(),
                ("explorer", "folders") => folders(value)?,
                _ => value,
            };
            choices.insert(field.into(), value);
        }
        if choices.is_empty() {
            return None;
        }
        let mut choices = Value::Object(choices);
        omit_nulls(&mut choices);
        // This also checks nested objects such as columns, brush options and
        // the per-app print settings. Never accept an arbitrary JSON subtree.
        if check_preferences(self.app, &choices).is_err() {
            tracing::warn!("Leaving damaged {} preferences in the old file.", self.app);
            return None;
        }
        Some(choices)
    }
}

/// Rewriting a stale session over a more recent save would lose work.
struct Saved {
    path: PathBuf,
    original: Vec<u8>,
    remaining: Value,
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    use std::io::Read;
    const LIMIT: u64 = 4 * 1024 * 1024;
    // Both the file and its immediate folder (notably apps/) must be real.
    if !path
        .parent()
        .is_some_and(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()))
    {
        return Ok(None);
    }
    use rustix::fs::{Mode, OFlags, open};
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let file = match open(path, flags, Mode::empty()) {
        Ok(file) => fs::File::from(file),
        Err(rustix::io::Errno::NOENT | rustix::io::Errno::LOOP) => return Ok(None),
        Err(error) => return Err(Failure::os(path)(error)),
    };
    let meta = file.metadata().map_err(Failure::io(path))?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(Failure::io(path))?;
    Ok((bytes.len() as u64 <= LIMIT).then_some(bytes))
}

impl Saved {
    fn clean(self) -> Result<()> {
        if read(&self.path)?.as_ref() != Some(&self.original) {
            return Ok(());
        }
        if self.remaining.as_object().is_some_and(Map::is_empty) {
            fs::remove_file(&self.path).map_err(Failure::io(&self.path))
        } else {
            places::write_whole(&self.path, &serde_json::to_vec(&self.remaining)?)
        }
    }
}

/// An empty table can itself be a deliberate reset in an existing profile.
fn already_set(loaded: &Loaded) -> bool {
    !loaded.setup.preferences.is_empty()
        || loaded.files.iter().any(|file| {
            !file.hardware
                && file
                    .computer
                    .as_ref()
                    .is_none_or(|name| name == &loaded.computer)
                && file.value().is_some_and(|v| v.get("preferences").is_some())
        })
}

/// A failed write may be retried only with the very same setup. No settings
/// (and no file or computer names) are stored in the local progress marker.
fn pending(loaded: &Loaded) -> String {
    let mut hash = Sha256::new();
    hash.update(loaded.profile.root().as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(&loaded.computer);
    for file in &loaded.files {
        hash.update([0]);
        hash.update(&file.path);
        hash.update([0]);
        hash.update(&file.text);
    }
    format!("pending {}\n", hex::encode(hash.finalize()))
}

pub(super) fn import(service: &Service, state: &Path) -> Result<()> {
    let root = &service.places.state;
    let marker = root.join("app-preferences-imported");
    let phase = match fs::read_to_string(&marker) {
        Ok(text) if text == "done\n" => return Ok(()),
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(Failure::io(&marker)(error)),
    };
    let printers = phase
        .is_none()
        .then(|| crate::printers::legacy(service))
        .flatten();
    let writer = service.write()?;
    writer.reload();
    let loaded = writer.loaded()?;
    let mut changes = Vec::new();
    let mut files = Vec::new();
    let pending = pending(&loaded);
    let import = match phase.as_deref() {
        Some("cleanup\n") => false,
        _ if already_set(&loaded) => false,
        Some(text) if text != pending => {
            return Err(Failure::refused(
                "The selected setup has changed since the import began.",
            ));
        }
        _ => true,
    };
    for source in SOURCES {
        let dir = if source.app == "watcher" { state } else { root };
        let path = dir.join(source.file);
        let Some(original) = read(&path)? else {
            continue;
        };
        let Ok(mut remaining) = serde_json::from_slice(&original) else {
            continue;
        };
        let Some(value) = source.take(&mut remaining) else {
            continue;
        };
        if import && value.as_object().is_some_and(|object| !object.is_empty()) {
            let computers = match loaded.known() {
                Some(name) => Computers::Only(vec![name.into()]),
                None if loaded.profile.computers().is_empty() => Computers::All,
                None => {
                    return Err(Failure::refused(
                        "This computer has no setup in the profile.",
                    ));
                }
            };
            changes.push(Change::Set {
                key: format!("preferences.{}", source.app),
                value,
                computers,
            });
        }
        files.push(Saved {
            path,
            original,
            remaining,
        });
    }
    if import
        && let Some((target, printers)) = printers
        && target == loaded.preference_target
        && let Ok(after) = serde_json::to_value(printers)
        && check_preferences("printers", &after).is_ok()
    {
        let computers = loaded
            .known()
            .map_or(Computers::All, |name| Computers::Only(vec![name.into()]));
        changes.extend(doma_profile::preference_changes(
            "printers",
            &serde_json::json!({}),
            &after,
            computers,
        ));
    }
    if !changes.is_empty() {
        service.places.write_own(&marker, pending.as_bytes())?;
        own::change_with(&writer, &loaded, &changes, &own::Agreed::ToAll)?;
    }
    // Even a crash during cleanup followed by a rollback must not import again.
    // No old file is touched until the complete batch has reached the disk.
    if !files.is_empty() {
        service.places.write_own(&marker, b"cleanup\n")?;
        for file in files {
            file.clean()?;
        }
    }
    service.places.write_own(&marker, b"done\n")
}
