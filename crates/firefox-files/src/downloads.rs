//! Where a downloaded file came from, out of `places.sqlite`, at any time. Nothing of the history leaves this but one address.
//!
//! Firefox puts two notes on the page of each address that it has downloaded: `downloads/destinationFileURI` is where the file went, and
//! `downloads/metaData` has its size once it is there. That is in `DownloadHistory.sys.mjs`. A private window leaves none.

use crate::Trouble;
use crate::sqlite::{self, Moment};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const PLACE: &str = "downloads/destinationFileURI";
const ABOUT: &str = "downloads/metaData";

/// The file that somebody asks about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Downloaded {
    pub path: PathBuf,
    /// In bytes.
    pub size: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct About {
    file_size: Option<u64>,
}

/// `log`: the `-wal`, if there is one.
pub fn address(
    file: &File,
    log: Option<&File>,
    asked: &Downloaded,
) -> Result<Option<String>, Trouble> {
    sqlite::steady(file, log, |moment| look(moment, asked))
}

fn look(moment: &Moment<'_>, asked: &Downloaded) -> Result<Option<String>, Trouble> {
    let names = moment.table("moz_anno_attributes", &["name"])?.rows()?;
    let number = |name: &str| {
        let mut rows = names.iter();
        rows.find(|(_, row)| row[0].text() == name)
            .map(|(number, _)| *number)
    };
    // The first download makes them.
    let Some(place) = number(PLACE) else {
        return Ok(None);
    };
    let about = number(ABOUT);
    let fields = ["place_id", "anno_attribute_id", "content", "lastmodified"];
    let notes = moment.table("moz_annos", &fields)?.rows()?;
    let mut sizes: HashMap<i64, u64> = HashMap::new();
    for (_, note) in &notes {
        if about == Some(note[1].number())
            && let Ok(about) = serde_json::from_str::<About>(note[2].text())
            && let Some(size) = about.file_size
        {
            sizes.insert(note[0].number(), size);
        }
    }
    // A file that somebody has moved still has its name and its size. An app in a room can know it by another path, too.
    let fits = |page: i64, text: &str| -> Option<bool> {
        let there = path_of(text)?;
        let size = sizes.get(&page);
        let is_there = there == asked.path && size.is_none_or(|size| *size == asked.size);
        let is_alike = there.file_name() == asked.path.file_name() && size == Some(&asked.size);
        (is_there || is_alike).then_some(is_there)
    };
    let found = notes
        .iter()
        .filter(|(_, note)| note[1].number() == place)
        .filter_map(|(row, note)| {
            let page = note[0].number();
            let is_there = fits(page, note[2].text())?;
            Some((is_there, note[3].number(), *row, page))
        })
        .max();
    let Some((.., page)) = found else {
        return Ok(None);
    };
    let pages = moment.table("moz_places", &["url"])?;
    Ok(pages.row(page)?.map(|page| page[0].text().to_owned()))
}

/// `file:///home/ana/a%20file.deb`
fn path_of(address: &str) -> Option<PathBuf> {
    let text = address.strip_prefix("file://")?.as_bytes();
    let mut path = Vec::with_capacity(text.len());
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        if byte == b'%' {
            let digits = std::str::from_utf8(text.get(at + 1..at + 3)?).ok()?;
            path.push(u8::from_str_radix(digits, 16).ok()?);
            at += 3;
        } else {
            path.push(byte);
            at += 1;
        }
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(path));
    let is_whole = path.is_absolute() && !path.as_os_str().as_bytes().contains(&0);
    is_whole.then_some(path)
}

impl Downloaded {
    pub fn new(path: impl AsRef<Path>, size: u64) -> Downloaded {
        Downloaded {
            path: path.as_ref().into(),
            size,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_comes_out_of_its_address() {
        let path = |text| path_of(text).map(|path| path.to_string_lossy().into_owned());
        assert_eq!(
            path("file:///home/ana/a%20%C3%A4.deb").as_deref(),
            Some("/home/ana/a ä.deb")
        );
        for odd in [
            "file:///a%2",
            "file:///a%zz",
            "file:///a%00",
            "file://a",
            "https://a/b",
            "",
        ] {
            assert_eq!(path(odd), None, "{odd}");
        }
    }
}
