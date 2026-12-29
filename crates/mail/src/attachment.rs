//! Attachment names are labels. They never decide the path, permissions,
//! extension or application. Keep only private temporary copies.
use crate::{Error, Id, Mail, Result, message};
use mail_parser::{MessageParser, MimeHeaders};
use std::{io::Write, path::Path};
use tempfile::NamedTempFile;

pub struct Attachment {
    file: NamedTempFile,
    pub kind: &'static str,
}

impl Attachment {
    pub fn path(&self) -> &Path {
        self.file.path()
    }

    pub(crate) fn extract(raw: &[u8], index: usize) -> Result<Self> {
        let parsed = MessageParser::default().parse(raw).ok_or(Error::Message)?;
        let part = message::attachments(&parsed)
            .nth(index)
            .ok_or(Error::Changed)?
            .1;
        let bytes = part.contents();
        let (kind, extension) = if bytes.starts_with(b"%PDF-") {
            ("application/pdf", ".pdf")
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            ("image/png", ".png")
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            ("image/jpeg", ".jpg")
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            ("image/gif", ".gif")
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            ("image/webp", ".webp")
        } else if part.is_content_type("text", "plain")
            && !bytes.contains(&0)
            && std::str::from_utf8(bytes).is_ok()
        {
            ("text/plain", ".txt")
        } else {
            return Err(Error::UnsupportedAttachment);
        };
        let mut file = tempfile::Builder::new()
            .prefix("mail-")
            .suffix(extension)
            .tempfile()
            .map_err(|_| Error::Storage)?;
        file.write_all(bytes).map_err(|_| Error::Storage)?;
        Ok(Self { file, kind })
    }
}

impl Mail {
    pub fn attachment(&mut self, id: &Id, index: usize) -> Result<Attachment> {
        self.query(&id.account, |session| {
            session.fetch(id, |raw, _, _| Attachment::extract(raw, index))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn attachments_cannot_supply_a_path_or_executable_type() {
        let raw = concat!(
            "From: a@example.org\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n",
            "--m\r\nContent-Type: text/plain\r\n\r\nHere you go\r\n",
            "--m\r\nContent-Type: application/octet-stream\r\n",
            "Content-Disposition: attachment; filename=\"../../wrong.desktop\"\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQ=\r\n",
            "--m\r\nContent-Type: application/pdf\r\n",
            "Content-Disposition: attachment; filename=\"page.pdf\"\r\n\r\n",
            "<html>not a document</html>\r\n--m--\r\n",
        )
        .as_bytes();
        let file = Attachment::extract(raw, 0).unwrap();
        let path = file.path().to_owned();
        assert_eq!(file.kind, "application/pdf");
        assert_eq!(path.extension().unwrap(), "pdf");
        assert_eq!(fs::read(&path).unwrap(), b"%PDF-1.4");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(file);
        assert!(!path.exists());
        assert!(matches!(
            Attachment::extract(raw, 1),
            Err(Error::UnsupportedAttachment)
        ));
        assert!(matches!(Attachment::extract(raw, 2), Err(Error::Changed)));
    }
}
