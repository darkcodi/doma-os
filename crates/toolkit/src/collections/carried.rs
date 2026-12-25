//! What is dragged from one place to another, within a window, between windows and between programs.

use std::{
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::Arc,
};

use super::items::Dropped;

/// How paths of files are written when they are dragged or copied.
pub const FILES: &str = "text/uri-list";

/// What is on its way, in one or more forms, and how it looks at the pointer. The app gives it to
/// [`Cx::carry`](crate::Cx::carry) when a list says [`What::PickUp`](crate::What::PickUp).
///
/// ```
/// # use doma_toolkit::Carried;
/// let carried = Carried::files(["/home/ada/Renders"]).icon("folder").words("Renders");
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Carried {
    /// Names of forms, such as `text/uri-list` or `text/plain;charset=utf-8`, with the data. The best first.
    pub forms: Vec<(String, Arc<[u8]>)>,
    /// An icon of the look.
    pub icon: String,
    /// Shows the icon as that of something temporary.
    pub temporary: bool,
    /// Beside the icon, such as a name or `3 items`.
    pub words: String,
}

impl Carried {
    /// Data in this form.
    pub fn new(form: impl Into<String>, data: impl AsRef<[u8]>) -> Carried {
        Carried::default().also(form, data)
    }

    /// Files and folders, for other programs too.
    pub fn files<P: AsRef<Path>>(paths: impl IntoIterator<Item = P>) -> Carried {
        let list: String = paths
            .into_iter()
            .map(|path| format!("file://{}\r\n", escaped(path.as_ref())))
            .collect();
        Carried::new(FILES, list)
    }

    /// The same in another form, for those who don't understand the first one.
    pub fn also(mut self, form: impl Into<String>, data: impl AsRef<[u8]>) -> Carried {
        self.forms.push((form.into(), data.as_ref().into()));
        self
    }

    pub fn icon(mut self, name: impl Into<String>) -> Carried {
        self.icon = name.into();
        self
    }

    pub fn temporary(mut self, temporary: bool) -> Carried {
        self.temporary = temporary;
        self
    }

    pub fn words(mut self, words: impl Into<String>) -> Carried {
        self.words = words.into();
        self
    }

    pub(crate) fn data(&self, form: &str) -> Option<Arc<[u8]>> {
        let (_, data) = self.forms.iter().find(|(own, _)| own == form)?;
        Some(data.clone())
    }
}

impl Dropped {
    /// The files and folders on this computer that were dropped, if they came as such.
    pub fn files(&self) -> Vec<PathBuf> {
        if self.kind != FILES {
            return Vec::new();
        }
        self.data
            .split(|byte| matches!(byte, b'\r' | b'\n' | 0))
            .filter_map(|line| {
                let path = line.strip_prefix(b"file://")?;
                // Some programs name the computer before the path.
                let start = path.iter().position(|byte| *byte == b'/')?;
                Some(PathBuf::from(std::ffi::OsString::from_vec(plain(
                    &path[start..],
                ))))
            })
            .collect()
    }
}

/// A path as part of an address.
fn escaped(path: &Path) -> String {
    let mut text = String::new();
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            text.push(char::from(*byte));
        } else {
            text.push_str(&format!("%{byte:02X}"));
        }
    }
    text
}

fn plain(text: &[u8]) -> Vec<u8> {
    let digit = |at: usize| char::from(*text.get(at)?).to_digit(16);
    let mut bytes = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match (text[at], digit(at + 1), digit(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push((high * 16 + low) as u8);
                at += 3;
            }
            (byte, ..) => {
                bytes.push(byte);
                at += 1;
            }
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dropped(kind: &str, data: &[u8]) -> Dropped {
        Dropped {
            kind: kind.into(),
            data: data.to_vec(),
            row: None,
            group: None,
            at: (0.0, 0.0),
            copy: false,
        }
    }

    #[test]
    fn any_path_arrives_as_it_was() {
        let odd = std::ffi::OsString::from_vec(b"/tmp/\xff 100% #1\nnew".to_vec());
        let paths = [
            PathBuf::from("/home/ada/Bilder & Töne.txt"),
            PathBuf::from(odd),
        ];
        let carried = Carried::files(&paths);
        let data = carried.data(FILES).unwrap();
        assert!(data.is_ascii());
        assert_eq!(dropped(FILES, &data).files(), paths);
    }

    #[test]
    fn what_isnt_a_file_here_is_left_out() {
        let list = b"# a comment\r\nhttps://doma.os/\r\nfile://studio/srv/a%20b\r\nfile:///x%2\r\nfile://studio\r\n";
        assert_eq!(
            dropped(FILES, list).files(),
            [PathBuf::from("/srv/a b"), PathBuf::from("/x%2")]
        );
        assert!(dropped("text/plain", b"file:///etc").files().is_empty());
    }
}
