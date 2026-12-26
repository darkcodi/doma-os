//! The files that were opened last: `recently-used.xbel` in the folder for data, the
//! [list](https://specifications.freedesktop.org/desktop-bookmark-spec/latest/) that the apps and file dialogs of all
//! desktops share.

use std::io;
use std::path::{Path, PathBuf};

/// One file on the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    pub path: PathBuf,
    /// `text/plain`, or nothing if the list doesn't say.
    pub mime: String,
}

const NAME: &str = "recently-used.xbel";
/// A longer list is broken, and nobody waits for it.
const MOST_BYTES: u64 = 4 << 20;

/// The files that are still there, the latest first, at most so many. `data` is `~/.local/share`. Reads the disk.
pub fn read(data: &Path, most: usize) -> Vec<Recent> {
    let text = whole(&data.join(NAME)).unwrap_or_default();
    let mut all: Vec<(String, Recent)> = blocks(&text)
        .filter_map(|block| {
            let block = &text[block];
            let path = from_address(&attribute(block, "href")?)?;
            // Written the same way everywhere, so the letters have the order of time.
            let time = attribute(block, "visited").max(attribute(block, "modified"));
            let mime = block
                .find("<mime:mime-type")
                .and_then(|at| attribute(&block[at..], "type"));
            let mime = mime.unwrap_or_default();
            Some((time.unwrap_or_default(), Recent { path, mime }))
        })
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    let files = all.into_iter().map(|(_, recent)| recent);
    files
        .filter(|recent| recent.path.is_file())
        .take(most)
        .collect()
}

/// Puts a file at the top of the list. `now` is a time such as `2026-12-24T14:05:00Z`, and `app` the name of who opened it.
/// Reads and writes the disk.
pub fn add(data: &Path, file: &Path, mime: &str, app: &str, now: &str) -> io::Result<()> {
    let list = data.join(NAME);
    let mut text = whole(&list).unwrap_or_default();
    if !text.contains("</xbel>") {
        text = EMPTY.into();
    }
    let address = to_address(file);
    let before = blocks(&text)
        .find(|block| attribute(&text[block.clone()], "href").as_deref() == Some(address.as_str()));
    if let Some(before) = before {
        text.replace_range(before, "");
    }
    let entry = format!(
        "  <bookmark href=\"{}\" added=\"{now}\" modified=\"{now}\" visited=\"{now}\">\n    <info>\n      <metadata \
         owner=\"http://freedesktop.org\">\n        <mime:mime-type type=\"{}\"/>\n        <bookmark:applications>\n          \
         <bookmark:application name=\"{}\" exec=\"&apos;{} %u&apos;\" modified=\"{now}\" count=\"1\"/>\n        \
         </bookmark:applications>\n      </metadata>\n    </info>\n  </bookmark>\n",
        escaped(&address),
        escaped(mime),
        escaped(app),
        escaped(app),
    );
    let end = text.rfind("</xbel>").unwrap_or(text.len());
    text.insert_str(end, &entry);
    std::fs::create_dir_all(data)?;
    // Whole or not at all: others read it at any moment.
    let new = data.join(format!(".{NAME}.{}", std::process::id()));
    std::fs::write(&new, text)?;
    std::fs::rename(&new, &list)
}

const EMPTY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0"
      xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks"
      xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info"
>
</xbel>
"#;

fn whole(path: &Path) -> Option<String> {
    let file = std::fs::metadata(path).ok()?;
    (file.is_file() && file.len() <= MOST_BYTES).then(|| std::fs::read_to_string(path).ok())?
}

/// Where each `<bookmark …>…</bookmark>` is, with the space before it and the end of its line.
fn blocks(text: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    const END: &str = "</bookmark>";
    let mut at = 0;
    std::iter::from_fn(move || {
        let begin = at + text[at..].find("<bookmark ")?;
        let end = begin + text[begin..].find(END)? + END.len();
        at = end;
        let begin = text[..begin].trim_end_matches([' ', '\t']).len();
        let end = end + usize::from(text[end..].starts_with('\n'));
        Some(begin..end)
    })
}

/// The value of an attribute of the first tag in this text.
fn attribute(text: &str, name: &str) -> Option<String> {
    let start = text.find('<')?;
    let tag = &text[start..start + text[start..].find('>')?];
    let from = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let value = &tag[from..from + tag[from..].find('"')?];
    Some(
        value
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn to_address(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut address = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                address.push(char::from(*byte));
            }
            _ => address.push_str(&format!("%{byte:02X}")),
        }
    }
    address
}

/// `None` for what isn't on this computer's disk.
fn from_address(address: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut rest = address
        .strip_prefix("file://")
        .filter(|path| path.starts_with('/'))?
        .as_bytes();
    let mut path = Vec::new();
    while let [first, more @ ..] = rest {
        let digit = |at: usize| more.get(at).and_then(|d| char::from(*d).to_digit(16));
        if let (b'%', Some(high), Some(low)) = (first, digit(0), digit(1)) {
            path.push((high * 16 + low) as u8);
            rest = &more[2..];
        } else {
            path.push(*first);
            rest = more;
        }
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_comes_first_and_each_file_once() {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("share");
        assert!(read(&data, 10).is_empty());
        let file = |name: &str| {
            let path = folder.path().join(name);
            std::fs::write(&path, "x").unwrap();
            path
        };
        let (odd, plain, gone) = (file("a & \"ü\" 100%.txt"), file("b.png"), file("c"));
        add(
            &data,
            &odd,
            "text/plain",
            "Explorer",
            "2026-12-24T14:05:00Z",
        )
        .unwrap();
        add(
            &data,
            &plain,
            "image/png",
            "Explorer",
            "2026-12-24T14:06:00Z",
        )
        .unwrap();
        add(&data, &gone, "", "Explorer", "2026-12-24T14:07:00Z").unwrap();
        std::fs::remove_file(gone).unwrap();
        let paths = |most| -> Vec<PathBuf> {
            let all = read(&data, most).into_iter();
            all.map(|recent| recent.path).collect()
        };
        assert_eq!(paths(10), [plain.clone(), odd.clone()]);
        add(
            &data,
            &odd,
            "text/plain",
            "Explorer",
            "2026-12-24T14:08:00Z",
        )
        .unwrap();
        assert_eq!(paths(10), [odd.clone(), plain]);
        assert_eq!(paths(1), [odd]);
        assert_eq!(read(&data, 1)[0].mime, "text/plain");
        let text = std::fs::read_to_string(data.join(NAME)).unwrap();
        assert_eq!(text.matches("<bookmark ").count(), 3);
    }

    #[test]
    fn a_list_of_another_program_stays_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let own = "  <bookmark href=\"https://example.org/\" added=\"2026-01-01T00:00:00Z\" modified=\"2026-01-01T00:00:00Z\" \
                   visited=\"2026-01-01T00:00:00Z\"><title>Not a file</title></bookmark>\n";
        let text = EMPTY.replace("</xbel>", &format!("{own}</xbel>"));
        std::fs::write(folder.path().join(NAME), text).unwrap();
        add(
            folder.path(),
            &file,
            "text/plain",
            "Explorer",
            "2026-12-24T14:05:00Z",
        )
        .unwrap();
        let text = std::fs::read_to_string(folder.path().join(NAME)).unwrap();
        assert!(text.contains(own), "{text}");
        assert_eq!(read(folder.path(), 10).len(), 1);

        // Nonsense counts as nothing, and is replaced.
        std::fs::write(folder.path().join(NAME), "<bookmark href=\"file:///").unwrap();
        assert!(read(folder.path(), 10).is_empty());
        add(
            folder.path(),
            &file,
            "text/plain",
            "Explorer",
            "2026-12-24T14:05:00Z",
        )
        .unwrap();
        assert_eq!(read(folder.path(), 10).len(), 1);
    }
}
