//! What a program or the kernel inside says. Only the end is kept, however much it is.

use std::io::{ErrorKind, Read};
use std::os::fd::{AsFd, BorrowedFd};

/// Enough for the last words of a kernel.
const MOST: usize = 32 * 1024;

#[derive(Debug)]
pub(crate) struct Tail<R> {
    from: Option<R>,
    text: Vec<u8>,
}

impl<R: Read + AsFd> Tail<R> {
    pub fn new(from: R) -> Tail<R> {
        Tail {
            from: Some(from),
            text: Vec::new(),
        }
    }

    /// `None` once everyone on the other side is gone.
    pub fn source(&self) -> Option<BorrowedFd<'_>> {
        self.from.as_ref().map(AsFd::as_fd)
    }

    /// Reads once. There has to be something.
    pub fn read(&mut self) {
        let mut buffer = [0; 4096];
        let Some(from) = &mut self.from else {
            return;
        };
        match from.read(&mut buffer) {
            Ok(0) => self.from = None,
            Ok(length) => {
                self.text.extend_from_slice(&buffer[..length]);
                if self.text.len() > 2 * MOST {
                    self.text.drain(..self.text.len() - MOST);
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => self.from = None,
        }
    }

    /// Reads what is there already, without waiting for more.
    pub fn drain(&mut self) {
        let now = std::time::Instant::now();
        while let Some(source) = self.source()
            && crate::process::ready(&source, Some(now))
        {
            self.read();
        }
    }

    /// The text without anything that would move a cursor.
    pub fn text(&self) -> String {
        let start = self.text.len().saturating_sub(MOST);
        String::from_utf8_lossy(&self.text[start..])
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect::<String>()
            .trim()
            .into()
    }
}
