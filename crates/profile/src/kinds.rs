//! What people call the files of a kind, for `[open-with]` of a profile.

/// Sorted, for the binary search.
const KINDS: &[(&str, &str)] = &[
    ("application/epub+zip", "E-books"),
    ("application/gzip", "Gzip archives"),
    ("application/json", "JSON files"),
    ("application/msword", "Word documents"),
    ("application/pdf", "PDF files"),
    ("application/rtf", "RTF documents"),
    ("application/toml", "TOML files"),
    ("application/vnd.efi.img", "Disk images"),
    ("application/vnd.efi.iso", "ISO images"),
    ("application/vnd.ms-excel", "Excel tables"),
    ("application/vnd.ms-powerpoint", "PowerPoint slides"),
    (
        "application/vnd.oasis.opendocument.presentation",
        "ODP slides",
    ),
    (
        "application/vnd.oasis.opendocument.spreadsheet",
        "ODS tables",
    ),
    ("application/vnd.oasis.opendocument.text", "ODT documents"),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "PowerPoint slides (.pptx)",
    ),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "Excel tables (.xlsx)",
    ),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "Word documents (.docx)",
    ),
    ("application/vnd.rar", "RAR archives"),
    ("application/x-7z-compressed", "7z archives"),
    ("application/x-blender", "Blender files"),
    ("application/x-compressed-tar", "TGZ archives"),
    ("application/x-krita", "Krita pictures"),
    ("application/x-shellscript", "Shell scripts"),
    ("application/x-subrip", "Subtitles"),
    ("application/x-tar", "TAR archives"),
    ("application/xhtml+xml", "XHTML pages"),
    ("application/xml", "XML files"),
    ("application/yaml", "YAML files"),
    ("application/zip", "ZIP archives"),
    ("application/zstd", "Zstandard archives"),
    ("image/jpeg", "JPEG pictures"),
    ("image/vnd.adobe.photoshop", "Photoshop pictures"),
    ("image/vnd.microsoft.icon", "Icons"),
    ("inode/directory", "Folders"),
    ("text/calendar", "Calendars"),
    ("text/csv", "CSV tables"),
    ("text/html", "Web pages"),
    ("text/markdown", "Markdown files"),
    ("text/plain", "Text files"),
    ("text/x-c++src", "C++ files"),
    ("text/x-log", "Logs"),
    ("video/mpeg", "MPEG videos"),
    ("video/quicktime", "QuickTime videos"),
    ("video/vnd.avi", "AVI videos"),
    ("video/x-matroska", "MKV videos"),
    ("x-scheme-handler/ftp", "FTP addresses"),
    ("x-scheme-handler/http", "Web addresses (http)"),
    ("x-scheme-handler/https", "Web addresses"),
    ("x-scheme-handler/mailto", "E-mail addresses"),
    ("x-scheme-handler/msteams", "Teams links"),
    ("x-scheme-handler/sgnl", "Signal links"),
    ("x-scheme-handler/sms", "Text messages"),
    ("x-scheme-handler/tel", "Phone numbers"),
    ("x-scheme-handler/tg", "Telegram links"),
    ("x-scheme-handler/vscode", "VS Code links"),
    ("x-scheme-handler/zoommtg", "Zoom links"),
];

/// What stands before the slash for an address, such as `x-scheme-handler/https`.
const LINK: &str = "x-scheme-handler";

/// Whether this is a kind of link, or a web page. Whoever opens those gets addresses with what is secret in them, so another app needs
/// the yes of the owner.
pub fn opens_the_web(kind: &str) -> bool {
    let group = kind.split_once('/').map(|(group, _)| group);
    group == Some(LINK) || ["text/html", "application/xhtml+xml"].contains(&kind)
}

/// Whether `[open-with]` takes this as a kind of file or link. What an app says about itself can be anything.
pub fn is_file_kind(kind: &str) -> bool {
    crate::Format::FileKind.check(kind).is_ok()
}

/// `Text files` for `text/plain`, at the beginning of a sentence. What nobody has a name for is called by its type.
pub fn files_called(kind: &str) -> String {
    if let Ok(at) = KINDS.binary_search_by_key(&kind, |(known, _)| known) {
        return KINDS[at].1.into();
    }
    let (group, name) = kind.split_once('/').unwrap_or(("", kind));
    let what = match group {
        "image" => "pictures",
        "video" => "videos",
        "audio" => "sounds",
        "font" => "fonts",
        "model" => "3D models",
        "text" => "files",
        LINK => {
            let mut letters = name.chars();
            let first = letters.next().map(|first| first.to_ascii_uppercase());
            let name: String = first.into_iter().chain(letters).collect();
            return format!("{name} links");
        }
        _ => return format!("Files of the type {kind}"),
    };
    // `image/svg+xml` is SVG, and `image/x-xcf` is XCF.
    let name = name.split('+').next().unwrap_or(name);
    let name = name.strip_prefix("x-").unwrap_or(name);
    let name = name.rsplit('.').next().unwrap_or(name);
    format!("{} {what}", name.to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_called_as_people_call_them() {
        assert!(KINDS.windows(2).all(|two| two[0].0 < two[1].0));
        for (kind, name) in [
            ("text/plain", "Text files"),
            ("image/svg+xml", "SVG pictures"),
            ("image/x-xcf", "XCF pictures"),
            ("audio/vnd.wave", "WAVE sounds"),
            ("text/rust", "RUST files"),
            ("application/x-odd", "Files of the type application/x-odd"),
            ("x-scheme-handler/claude", "Claude links"),
            ("x-scheme-handler/tg", "Telegram links"),
        ] {
            assert_eq!(files_called(kind), name);
        }
    }
}
