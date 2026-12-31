//! Fresh Cargo units and shared libraries can contain Cranelift traps without
//! repeating the warning. Inspect the same bytes that feed the executable hash.

use memchr::memmem;
use std::io::{self, Read};

// Leave room for the LLVM intrinsic name and diagnostic split across reads.
const OVERLAP: usize = 256;

pub(crate) fn executable<'a>(name: &'a str, input: impl Read + 'a) -> impl Read + 'a {
    Checked {
        name,
        input,
        tail: Vec::with_capacity(OVERLAP * 2),
        suffix: memmem::Finder::new(b" is not yet supported."),
    }
}

struct Checked<'a, R> {
    name: &'a str,
    input: R,
    tail: Vec<u8>,
    suffix: memmem::Finder<'static>,
}

impl<R> Checked<'_, R> {
    fn check(&self, bytes: &[u8]) -> io::Result<()> {
        for end in self.suffix.find_iter(bytes) {
            // Compiler messages can be adjacent in read-only data without
            // separators. An unrelated unsupported-feature message is fine.
            let before = &bytes[end.saturating_sub(OVERLAP)..end];
            if let Some(start) = memmem::rfind(before, b"llvm.") {
                let intrinsic = &before[start..];
                if intrinsic.len() > b"llvm.".len()
                    && intrinsic
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "{} contains a compiler trap for {}. Use LLVM for the affected package.",
                            self.name,
                            String::from_utf8_lossy(intrinsic)
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for Checked<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.input.read(buf)?;
        self.tail.extend_from_slice(&buf[..n.min(OVERLAP)]);
        self.check(&self.tail)?;
        if n > OVERLAP {
            self.check(&buf[..n])?;
            self.tail.clear();
            self.tail.extend_from_slice(&buf[n - OVERLAP..n]);
        } else {
            self.tail.drain(..self.tail.len().saturating_sub(OVERLAP));
        }
        Ok(n)
    }
}
