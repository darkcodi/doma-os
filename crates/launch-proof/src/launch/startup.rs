//! The signed guest can classify one bounded sample of standard error.
//! Its contents are untrusted and never decide a permission or test result.
use rustix::fs::{OFlags, fcntl_setfl};
use std::io::{self, PipeReader, PipeWriter, Read};

/// Only this module can make the pair. No caller supplies a descriptor.
pub struct Startup {
    reader: PipeReader,
    pub(super) writer: PipeWriter,
}

impl Startup {
    pub fn new() -> io::Result<Self> {
        let (reader, writer) = io::pipe()?;
        fcntl_setfl(&reader, OFlags::NONBLOCK)?;
        fcntl_setfl(&writer, OFlags::NONBLOCK)?;
        Ok(Self { reader, writer })
    }

    /// Sample once even if the app lives on or a descendant holds the pipe.
    /// No bytes from the app can be returned to the caller.
    pub fn category(mut self) -> io::Result<Option<&'static str>> {
        let mut bytes = [0; 8192];
        match self.reader.read(&mut bytes) {
            Ok(n) => Ok(classify(&bytes[..n])),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }
}

fn classify(bytes: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(bytes);
    let fatal = text.lines().find(|line| {
        line.contains("FATAL:") || line.contains("Check failed:") || line.contains("Fatal error")
    })?;
    for (marker, category) in [
        ("No usable sandbox", "no usable sandbox"),
        ("namespace", "namespace setup"),
        ("sandbox_host_linux.cc", "sandbox channel"),
        ("zygote", "zygote startup"),
        ("sandbox", "sandbox check"),
        ("pthread_create", "thread creation"),
        ("platform_thread", "thread startup"),
        ("pipe", "pipe setup"),
        ("wayland", "Wayland connection"),
        ("ozone", "display setup"),
    ] {
        if fatal.contains(marker) {
            return Some(category);
        }
    }
    Some("other fatal error")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_fixed_categories_leave_the_private_pipe() -> io::Result<()> {
        assert_eq!(Startup::new()?.category()?, None);
        for (bytes, expected) in [
            ("ERROR: private text", None),
            ("Check failed: pipe() private text", Some("pipe setup")),
            (
                "FATAL:private source] private text",
                Some("other fatal error"),
            ),
            (
                "FATAL:sandbox_host_linux.cc:41] private text",
                Some("sandbox channel"),
            ),
            (
                "FATAL:zygote.cc:1] No usable sandbox!",
                Some("no usable sandbox"),
            ),
        ] {
            let mut sample = Startup::new()?;
            sample.writer.write_all(bytes.as_bytes())?;
            assert_eq!(sample.category()?, expected);
        }
        Ok(())
    }
}
