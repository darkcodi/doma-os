//! What comes from addons.mozilla.org: what it says about an extension, and what the extension says about itself. Everything in both can be made
//! up. The checksum, the size and the ID have to fit together before the file goes anywhere, and Firefox checks Mozilla's signature.

use crate::{File, Trouble, extensions, json};
use doma_firefox::{ExtensionKind, address, extension_id};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::io::{Cursor, Read};
use zip::ZipArchive;

const HOST: &str = "addons.mozilla.org";
/// No `manifest.json` is as large as this.
const MANIFEST: u64 = 1 << 20;

/// What addons.mozilla.org says about an extension: `api/v5/addons/addon/<ID>/`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Offer {
    pub id: String,
    /// The only name of an extension that a question may show.
    pub name: String,
    pub kind: ExtensionKind,
    /// Only at addons.mozilla.org.
    pub address: String,
    pub size: u64,
    /// In hex.
    pub sha256: String,
    /// The first and the last Firefox that it fits.
    pub from: String,
    pub to: String,
}

pub fn offer(answer: &[u8]) -> Result<Offer, Trouble> {
    let json = json::read(answer)?;
    offered(&json).ok_or(Trouble::UnknownForm)
}

fn offered(json: &Json) -> Option<Offer> {
    let id = json::text(json, "guid").filter(|id| extension_id(id).is_ok())?;
    let version = &json["current_version"];
    let file = &version["file"];
    let url = json::text(file, "url")?;
    let is_there = address(url, &["https"])
        .is_ok_and(|url| url.host_str() == Some(HOST) && url.port().is_none());
    let size = file["size"].as_u64()?;
    let is_small = (1..=File::Download.most() as u64).contains(&size);
    let sha256 = json::text(file, "hash")?.strip_prefix("sha256:")?;
    let is_hash = sha256.len() == 64 && sha256.bytes().all(|c| c.is_ascii_hexdigit());
    if !is_there || !is_small || !is_hash {
        return None;
    }
    let fits = |end: &str| {
        let version = json::text(&version["compatibility"]["firefox"], end)?;
        let is_fine = |c: u8| c.is_ascii_alphanumeric() || b".*+-".contains(&c);
        let is_one = (1..=40).contains(&version.len()) && version.bytes().all(is_fine);
        is_one.then(|| version.to_owned())
    };
    Some(Offer {
        id: id.into(),
        name: extensions::name(id, in_english(&json["name"], json)),
        kind: match json::text(json, "type")? {
            "extension" => ExtensionKind::Extension,
            "statictheme" => ExtensionKind::Theme,
            "dictionary" => ExtensionKind::Dictionary,
            "language" => ExtensionKind::Language,
            _ => return None,
        },
        address: url.into(),
        size,
        sha256: sha256.to_ascii_lowercase(),
        from: fits("min")?,
        to: fits("max")?,
    })
}

/// Its name in English, or else in the language of whoever made it. Asked for one language, the store says only a text.
fn in_english<'a>(names: &'a Json, about: &Json) -> Option<&'a str> {
    let own = json::text(about, "default_locale").unwrap_or_default();
    names
        .as_str()
        .or_else(|| json::text(names, "en-US"))
        .or_else(|| json::text(names, own))
}

/// What `manifest.json` in the file says. The ID has to be the one that was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Manifest {
    /// `None`: there is none in it.
    pub id: Option<String>,
    pub version: String,
    /// It wants to be the default search engine. Its ID belongs into [`Wish::searches`](crate::Wish::searches) then.
    pub wants_searches: bool,
}

pub fn manifest(file: &[u8]) -> Result<Manifest, Trouble> {
    let mut archive = ZipArchive::new(Cursor::new(file)).map_err(|_| Trouble::Damaged)?;
    let entry = archive.by_name("manifest.json");
    let mut entry = entry.map_err(|_| Trouble::Damaged)?.take(MANIFEST + 1);
    let mut text = Vec::new();
    entry.read_to_end(&mut text).map_err(|_| Trouble::Damaged)?;
    if text.len() as u64 > MANIFEST {
        return Err(Trouble::TooLarge);
    }
    let json = json::read(&without_remarks(&text))?;
    let firefox = ["browser_specific_settings", "applications"]
        .into_iter()
        .find_map(|name| json::text(&json[name]["gecko"], "id"));
    let engine = &json["chrome_settings_overrides"]["search_provider"];
    Ok(Manifest {
        id: firefox.map(String::from),
        version: json::text(&json, "version").unwrap_or_default().into(),
        wants_searches: json::is(engine, "is_default"),
    })
}

/// Firefox takes `//` in this file for the start of a remark, and some have one.
fn without_remarks(text: &[u8]) -> Vec<u8> {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let mut left = Vec::with_capacity(text.len());
    let mut is_text = false;
    let mut at = 0;
    while let Some(c) = text.get(at) {
        match c {
            b'\\' if is_text => {
                left.push(b'\\');
                at += 1;
                left.extend(text.get(at));
            }
            b'/' if !is_text && text.get(at + 1) == Some(&b'/') => {
                let line = text[at..].iter().position(|c| *c == b'\n');
                at += line.unwrap_or(text.len() - at);
                continue;
            }
            c => {
                is_text ^= *c == b'"';
                left.push(*c);
            }
        }
        at += 1;
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    const UNDO: &str = "{4853d046-c5a3-436b-bc36-220fd935ee1d}";

    /// The fields that count, as the store has answered them.
    fn answer() -> Json {
        json!({"id": 794073, "guid": UNDO, "type": "extension", "default_locale": "en-US",
            "name": {"de": "Geschlossenen Tab wiederherstellen", "en-US": "Undo Close Tab"},
            "current_version": {"version": "8.1.1", "compatibility": {"firefox": {"min": "60.0", "max": "*"}}, "file": {
                "hash": "sha256:57ce71a53686083960b8c0c66b1b983445c77b51cb55e2f0ea1ac0338d3e0d07", "size": 49354, "status": "public",
                "url": "https://addons.mozilla.org/firefox/downloads/file/5169497/undoclosetabbutton-8.1.1.xpi"}}})
    }

    #[test]
    fn an_offer_has_all_that_a_download_needs() {
        let read = offer(&json::write(&answer())).unwrap();
        assert_eq!((read.id.as_str(), read.size), (UNDO, 49354));
        assert_eq!(read.name, "Undo Close Tab");
        assert_eq!((read.from.as_str(), read.to.as_str()), ("60.0", "*"));
        assert!(read.sha256.starts_with("57ce71a5"));
        let mut other = answer();
        other["name"] = json!({"fr": "Rouvrir"});
        other["default_locale"] = "fr".into();
        other["type"] = "statictheme".into();
        let read = offer(&json::write(&other)).unwrap();
        assert_eq!(
            (read.name.as_str(), read.kind),
            ("Rouvrir", ExtensionKind::Theme)
        );
        // A name that would turn the question around isn't shown.
        other["name"] = "Undo\u{202e}".into();
        assert_eq!(offer(&json::write(&other)).unwrap().name, UNDO);
    }

    #[test]
    fn an_offer_from_elsewhere_is_none() {
        let wrong = |change: &dyn Fn(&mut Json)| {
            let mut answer = answer();
            change(&mut answer);
            assert_eq!(
                offer(&json::write(&answer)),
                Err(Trouble::UnknownForm),
                "{answer}"
            );
        };
        for url in [
            "https://addons.mozilla.org.evil.example/x.xpi",
            "http://addons.mozilla.org/x.xpi",
            "https://me:secret@addons.mozilla.org/x.xpi",
            "https://addons.mozilla.org:8443/x.xpi",
            "file:///etc/passwd",
        ] {
            wrong(&|answer| answer["current_version"]["file"]["url"] = url.into());
        }
        for size in [0, -1, 65 << 20] {
            wrong(&|answer| answer["current_version"]["file"]["size"] = size.into());
        }
        wrong(&|answer| answer["current_version"]["file"]["hash"] = "sha256:57".into());
        wrong(&|answer| answer["current_version"]["file"]["hash"] = "md5:x".into());
        wrong(&|answer| answer["guid"] = "../../x@y".into());
        wrong(&|answer| answer["type"] = "search".into());
        wrong(&|answer| answer["current_version"]["compatibility"] = Json::Null);
        assert_eq!(offer(b"<html>"), Err(Trouble::Damaged));
    }

    fn archive(name: &str, text: &str) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(text.as_bytes()).unwrap();
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn a_manifest_says_who_it_is() {
        let text = r#"// A remark
        {"version": "1.2", "description": "https://a.example/ \" // no remark", // another "one
         "browser_specific_settings": {"gecko": {"id": "a@b"}},
         "chrome_settings_overrides": {"search_provider": {"name": "x", "is_default": true}}}"#;
        let wanted = Manifest {
            id: Some("a@b".into()),
            version: "1.2".into(),
            wants_searches: true,
        };
        assert_eq!(manifest(&archive("manifest.json", text)), Ok(wanted));
        let old = r#"{"version": "1", "applications": {"gecko": {"id": "c@d"}}}"#;
        let old = manifest(&archive("manifest.json", old)).unwrap();
        assert_eq!(
            (old.id.as_deref(), old.wants_searches),
            (Some("c@d"), false)
        );
        assert_eq!(manifest(&archive("manifest.json", "{}")).unwrap().id, None);
    }

    #[test]
    fn a_damaged_file_is_no_extension() {
        assert_eq!(manifest(b""), Err(Trouble::Damaged));
        assert_eq!(manifest(b"no archive"), Err(Trouble::Damaged));
        assert_eq!(
            manifest(&archive("other.json", "{}")),
            Err(Trouble::Damaged)
        );
        let large = format!("{{\"version\":\"{}\"}}", "x".repeat(MANIFEST as usize));
        assert_eq!(
            manifest(&archive("manifest.json", &large)),
            Err(Trouble::TooLarge)
        );
        let good = archive("manifest.json", "{\"version\": \"1\"}");
        for at in 0..good.len() {
            for byte in (0..=255).step_by(3) {
                let mut changed = good.clone();
                changed[at] = byte;
                let _ = manifest(&changed);
            }
        }
    }
}
