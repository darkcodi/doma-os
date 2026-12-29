//! What a file is, going by its name. Decides the icon, and which app opens it.

use serde::{Deserialize, Serialize};

/// The kinds that have an icon of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Folder,
    Text,
    Settings,
    Image,
    Video,
    Audio,
    Table,
    Pdf,
    Document,
    Slides,
    Model,
    Archive,
    Key,
    Font,
    Program,
    Disk,
    Other,
}

impl Kind {
    /// The kind in plain words, for Properties.
    pub fn words(self) -> &'static str {
        match self {
            Kind::Folder => "Folder",
            Kind::Text => "Text",
            Kind::Settings => "Settings",
            Kind::Image => "Picture",
            Kind::Video => "Video",
            Kind::Audio => "Sound",
            Kind::Table => "Table",
            Kind::Pdf => "PDF",
            Kind::Document => "Document",
            Kind::Slides => "Slides",
            Kind::Model => "3D model",
            Kind::Archive => "Archive",
            Kind::Key => "Key",
            Kind::Font => "Font",
            Kind::Program => "Program",
            Kind::Disk => "Disk image",
            Kind::Other => "File",
        }
    }

    /// The name of its icon. Folders have those of [`Home::icon`](crate::home::Home::icon).
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Folder => "folder",
            Kind::Text => "text",
            Kind::Settings => "toml",
            Kind::Image => "image",
            Kind::Video => "video",
            Kind::Audio => "audio",
            Kind::Table => "sheet",
            Kind::Pdf => "pdf",
            Kind::Document => "document",
            Kind::Slides => "slides",
            Kind::Model => "model",
            Kind::Archive => "archive",
            Kind::Key => "key-file",
            Kind::Font => "font",
            Kind::Program => "app",
            Kind::Disk => "disk-image",
            Kind::Other => "file",
        }
    }
}

pub(crate) const THREE_MF: &str = "model/3mf";

pub(crate) fn is_3mf(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|end| end.eq_ignore_ascii_case("3mf"))
}

/// Ending, kind and MIME type. The types are those of the
/// [shared MIME database](https://specifications.freedesktop.org/shared-mime-info-spec/latest/), which desktop files use.
const ENDINGS: &[(&str, Kind, &str)] = &[
    ("txt", Kind::Text, "text/plain"),
    ("text", Kind::Text, "text/plain"),
    ("log", Kind::Text, "text/x-log"),
    ("md", Kind::Text, "text/markdown"),
    ("rst", Kind::Text, "text/x-rst"),
    ("tex", Kind::Text, "text/x-tex"),
    ("srt", Kind::Text, "application/x-subrip"),
    ("html", Kind::Text, "text/html"),
    ("htm", Kind::Text, "text/html"),
    ("css", Kind::Text, "text/css"),
    ("js", Kind::Text, "text/javascript"),
    ("ts", Kind::Text, "application/x-typescript"),
    ("rs", Kind::Text, "text/rust"),
    ("py", Kind::Text, "text/x-python"),
    ("c", Kind::Text, "text/x-csrc"),
    ("h", Kind::Text, "text/x-chdr"),
    ("cpp", Kind::Text, "text/x-c++src"),
    ("go", Kind::Text, "text/x-go"),
    ("java", Kind::Text, "text/x-java"),
    ("nix", Kind::Text, "text/x-nix"),
    ("sh", Kind::Text, "application/x-shellscript"),
    ("diff", Kind::Text, "text/x-patch"),
    ("patch", Kind::Text, "text/x-patch"),
    ("toml", Kind::Settings, "application/toml"),
    ("json", Kind::Settings, "application/json"),
    ("yaml", Kind::Settings, "application/yaml"),
    ("yml", Kind::Settings, "application/yaml"),
    ("xml", Kind::Settings, "application/xml"),
    ("ini", Kind::Settings, "text/plain"),
    ("conf", Kind::Settings, "text/plain"),
    ("cfg", Kind::Settings, "text/plain"),
    ("lock", Kind::Settings, "text/plain"),
    ("desktop", Kind::Settings, "application/x-desktop"),
    ("png", Kind::Image, "image/png"),
    ("jpg", Kind::Image, "image/jpeg"),
    ("jpeg", Kind::Image, "image/jpeg"),
    ("jpe", Kind::Image, "image/jpeg"),
    ("jfif", Kind::Image, "image/jpeg"),
    ("apng", Kind::Image, "image/apng"),
    ("gif", Kind::Image, "image/gif"),
    ("webp", Kind::Image, "image/webp"),
    ("svg", Kind::Image, "image/svg+xml"),
    ("svgz", Kind::Image, "image/svg+xml-compressed"),
    ("bmp", Kind::Image, "image/bmp"),
    ("dib", Kind::Image, "image/bmp"),
    ("tif", Kind::Image, "image/tiff"),
    ("tiff", Kind::Image, "image/tiff"),
    ("heic", Kind::Image, "image/heif"),
    ("heif", Kind::Image, "image/heif"),
    ("hif", Kind::Image, "image/heif"),
    ("avif", Kind::Image, "image/avif"),
    ("jxl", Kind::Image, "image/jxl"),
    ("ico", Kind::Image, "image/vnd.microsoft.icon"),
    ("psd", Kind::Image, "image/vnd.adobe.photoshop"),
    ("xcf", Kind::Image, "image/x-xcf"),
    ("exr", Kind::Image, "image/x-exr"),
    ("kra", Kind::Image, "application/x-krita"),
    ("mp4", Kind::Video, "video/mp4"),
    ("m4v", Kind::Video, "video/mp4"),
    ("mkv", Kind::Video, "video/x-matroska"),
    ("webm", Kind::Video, "video/webm"),
    ("mov", Kind::Video, "video/quicktime"),
    ("avi", Kind::Video, "video/vnd.avi"),
    ("mpg", Kind::Video, "video/mpeg"),
    ("mpeg", Kind::Video, "video/mpeg"),
    ("ogv", Kind::Video, "video/ogg"),
    ("flac", Kind::Audio, "audio/flac"),
    ("wav", Kind::Audio, "audio/vnd.wave"),
    ("mp3", Kind::Audio, "audio/mpeg"),
    ("ogg", Kind::Audio, "audio/ogg"),
    ("opus", Kind::Audio, "audio/x-opus+ogg"),
    ("m4a", Kind::Audio, "audio/mp4"),
    ("aac", Kind::Audio, "audio/aac"),
    ("mid", Kind::Audio, "audio/midi"),
    (
        "ods",
        Kind::Table,
        "application/vnd.oasis.opendocument.spreadsheet",
    ),
    (
        "xlsx",
        Kind::Table,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    ("xls", Kind::Table, "application/vnd.ms-excel"),
    ("csv", Kind::Table, "text/csv"),
    ("tsv", Kind::Table, "text/tab-separated-values"),
    ("pdf", Kind::Pdf, "application/pdf"),
    ("epub", Kind::Document, "application/epub+zip"),
    (
        "odt",
        Kind::Document,
        "application/vnd.oasis.opendocument.text",
    ),
    (
        "docx",
        Kind::Document,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    ("doc", Kind::Document, "application/msword"),
    ("rtf", Kind::Document, "application/rtf"),
    (
        "odp",
        Kind::Slides,
        "application/vnd.oasis.opendocument.presentation",
    ),
    (
        "pptx",
        Kind::Slides,
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("ppt", Kind::Slides, "application/vnd.ms-powerpoint"),
    ("blend", Kind::Model, "application/x-blender"),
    ("3mf", Kind::Model, THREE_MF),
    ("obj", Kind::Model, "model/obj"),
    ("stl", Kind::Model, "model/stl"),
    ("gltf", Kind::Model, "model/gltf+json"),
    ("glb", Kind::Model, "model/gltf-binary"),
    ("fbx", Kind::Model, "application/vnd.autodesk.fbx"),
    ("zip", Kind::Archive, "application/zip"),
    ("tar", Kind::Archive, "application/x-tar"),
    ("gz", Kind::Archive, "application/gzip"),
    ("tgz", Kind::Archive, "application/x-compressed-tar"),
    ("txz", Kind::Archive, "application/x-xz-compressed-tar"),
    ("tzst", Kind::Archive, "application/x-zstd-compressed-tar"),
    ("tbz2", Kind::Archive, "application/x-bzip2-compressed-tar"),
    ("xz", Kind::Archive, "application/x-xz"),
    ("zst", Kind::Archive, "application/zstd"),
    ("bz2", Kind::Archive, "application/x-bzip2"),
    ("7z", Kind::Archive, "application/x-7z-compressed"),
    ("rar", Kind::Archive, "application/vnd.rar"),
    ("doma", Kind::Archive, "application/x-doma-bundle"),
    ("ttf", Kind::Font, "font/ttf"),
    ("otf", Kind::Font, "font/otf"),
    ("woff", Kind::Font, "font/woff"),
    ("woff2", Kind::Font, "font/woff2"),
    ("iso", Kind::Disk, "application/vnd.efi.iso"),
    ("img", Kind::Disk, "application/vnd.efi.img"),
    ("qcow2", Kind::Disk, "application/x-qemu-disk"),
    ("appimage", Kind::Program, "application/vnd.appimage"),
];

fn by_ending(name: &str) -> Option<&'static (&'static str, Kind, &'static str)> {
    let (stem, ending) = name.rsplit_once('.')?;
    // `.toml` is a hidden file without an ending.
    if stem.is_empty() {
        return None;
    }
    let ending = ending.to_ascii_lowercase();
    ENDINGS.iter().find(|(known, ..)| *known == ending)
}

/// The kind of a file, and never [`Kind::Folder`]. `runs` says that it has the right to run.
pub fn kind_of(name: &str, runs: bool) -> Kind {
    // The name alone is enough for the usual places of keys, and costs no look into every file.
    if doma_profile::looks_secret(name, &[]).is_some() {
        return Kind::Key;
    }
    if let Some((_, kind, _)) = by_ending(name) {
        return *kind;
    }
    let plain = name.to_ascii_lowercase();
    let known = [
        "readme",
        "license",
        "copying",
        "changelog",
        "makefile",
        "todo",
        "known_hosts",
    ];
    if known.contains(&plain.as_str()) {
        Kind::Text
    } else if runs {
        Kind::Program
    } else if name.starts_with('.') && !name[1..].contains('.') {
        Kind::Settings
    } else {
        Kind::Other
    }
}

/// Whether Explorer offers to extract this. RAR is one of them, although Doma can't: then it says why.
pub fn is_archive(name: &str) -> bool {
    by_ending(name).is_some_and(|(ending, kind, _)| *kind == Kind::Archive && *ending != "doma")
}

/// The MIME type by name, for finding the app that opens it. `head` is the beginning of the file.
pub fn mime_of(name: &str, head: &[u8]) -> &'static str {
    if let Some((_, _, mime)) = by_ending(name) {
        return mime;
    }
    let starts: [(&[u8], &'static str); 9] = [
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xff\xd8\xff", "image/jpeg"),
        (b"GIF8", "image/gif"),
        (b"%PDF-", "application/pdf"),
        (b"PK\x03\x04", "application/zip"),
        (b"BLENDER", "application/x-blender"),
        (b"\x1f\x8b", "application/gzip"),
        (b"fLaC", "audio/flac"),
        (b"\x7fELF", "application/x-executable"),
    ];
    if let Some((_, mime)) = starts.iter().find(|(start, _)| head.starts_with(start)) {
        return mime;
    }
    // A cut in the middle of a letter isn't a sign of something else than text.
    let is_text = match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    };
    if is_text && !head.contains(&0) {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

/// Where the ending of a name begins, so that a new name keeps it: `notes.txt` is `notes` and `.txt`.
pub fn stem(name: &str) -> (&str, &str) {
    // `backup.tar.gz` has two endings that belong together.
    if let Some(at) = name.rfind(".tar.")
        && at > 0
        && !name[at + 5..].contains(['.', ' '])
        && name.len() > at + 5
    {
        return name.split_at(at);
    }
    match name.rfind('.') {
        Some(at) if at > 0 && at + 1 < name.len() && !name[at..].contains(' ') => name.split_at(at),
        _ => (name, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_files_are() {
        let all = [
            ("studio-notes.txt", Kind::Text),
            ("blocks.blend", Kind::Model),
            ("budget.ods", Kind::Table),
            ("contract.PDF", Kind::Pdf),
            ("voice-over.flac", Kind::Audio),
            ("shots.toml", Kind::Settings),
            ("walk-01.mp4", Kind::Video),
            ("old-export.zip", Kind::Archive),
            (".env", Kind::Key),
            ("id_ed25519", Kind::Key),
            ("id_ed25519.pub", Kind::Other),
            (".bashrc", Kind::Settings),
            ("README", Kind::Text),
            ("nonsense.", Kind::Other),
            ("", Kind::Other),
        ];
        for (name, kind) in all {
            assert_eq!(kind_of(name, false), kind, "{name}");
        }
        assert_eq!(kind_of("render", true), Kind::Program);
        assert_eq!(kind_of("render.py", true), Kind::Text);
    }

    #[test]
    fn archives_are_offered_to_be_extracted() {
        for name in ["a.zip", "b.TAR.GZ", "c.tgz", "d.7z", "e.rar", "f.txt.xz"] {
            assert!(is_archive(name), "{name}");
        }
        for name in ["a.doma", "b.docx", "zip", ".zip", "c.iso"] {
            assert!(!is_archive(name), "{name}");
        }
    }

    #[test]
    fn a_look_inside_helps_where_the_name_doesnt() {
        assert_eq!(mime_of("a.png", b""), "image/png");
        assert_eq!(mime_of("scan", b"%PDF-1.7"), "application/pdf");
        assert_eq!(mime_of("notes", "Grüße".as_bytes()), "text/plain");
        assert_eq!(mime_of("notes", &"ü".as_bytes()[..1]), "text/plain");
        assert_eq!(
            mime_of("thing", b"\x00\x01\x02"),
            "application/octet-stream"
        );
    }

    #[test]
    fn endings_stay_with_the_name() {
        let all = [
            ("notes.txt", ("notes", ".txt")),
            ("backup.tar.gz", ("backup", ".tar.gz")),
            (".bashrc", (".bashrc", "")),
            ("Mr. Smith", ("Mr. Smith", "")),
            ("plain", ("plain", "")),
            ("dot.", ("dot.", "")),
            (".tar.gz", (".tar", ".gz")),
        ];
        for (name, parts) in all {
            assert_eq!(stem(name), parts, "{name}");
        }
    }
}
