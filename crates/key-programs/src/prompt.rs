//! Asks somebody at a terminal for something secret. Nothing that they type shows.

use doma_keys::Secret;
use rustix::termios::{LocalModes, OptionalActions, Termios, tcgetattr, tcsetattr};
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use zeroize::Zeroizing;

const LONGEST: usize = 64 * 1024;

/// The terminal shows again what somebody types, whatever happens.
struct Quiet<'a>(&'a File, Termios);

impl Quiet<'_> {
    fn on(terminal: &File) -> io::Result<Quiet<'_>> {
        let before = tcgetattr(terminal)?;
        let mut quiet = before.clone();
        // Ctrl+C comes as a sign, so that this program can put the terminal back first.
        quiet
            .local_modes
            .remove(LocalModes::ECHO | LocalModes::ICANON | LocalModes::ISIG);
        tcsetattr(terminal, OptionalActions::Flush, &quiet)?;
        Ok(Quiet(terminal, before))
    }
}

impl Drop for Quiet<'_> {
    fn drop(&mut self) {
        let _ = tcsetattr(self.0, OptionalActions::Flush, &self.1);
    }
}

/// Asks at the terminal of this program, also if its input comes from somewhere else. [`ErrorKind::Interrupted`] after Ctrl+C.
pub fn hidden(question: &str) -> io::Result<Secret> {
    let terminal = File::options().read(true).write(true).open("/dev/tty")?;
    let mut to = &terminal;
    // First, or it shows what somebody types right after the question, and forgets it.
    let quiet = Quiet::on(&terminal)?;
    to.write_all(question.as_bytes())?;
    let said = typed(&terminal);
    drop(quiet);
    to.write_all(b"\n")?;
    said
}

/// One line, with the keys that take something back.
fn typed(mut from: impl Read) -> io::Result<Secret> {
    // It never grows, so that no copy stays behind.
    let mut line = Zeroizing::new(Vec::with_capacity(LONGEST));
    let mut byte = Zeroizing::new([0]);
    loop {
        if from.read(&mut *byte)? == 0 {
            break;
        }
        match byte[0] {
            b'\r' | b'\n' => break,
            // Ctrl+C
            3 => return Err(ErrorKind::Interrupted.into()),
            // Ctrl+D
            4 if line.is_empty() => return Err(ErrorKind::UnexpectedEof.into()),
            4 => break,
            // Backspace, with all bytes of a letter such as ü.
            8 | 127 => while line.pop().is_some_and(|byte| byte & 0xc0 == 0x80) {},
            // Ctrl+U
            21 => line.clear(),
            byte if line.len() < LONGEST => line.push(byte),
            _ => return Err(io::Error::other("that is too long")),
        }
    }
    let text = std::str::from_utf8(&line).map_err(|_| io::Error::other("that isn't text"))?;
    Ok(Secret::new(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_with_mistakes() {
        for (keys, text) in [
            (&b"amber\r"[..], "amber"),
            (b"wrong\x15amber\n", "amber"),
            (b"amx\x7f\xc3\xbc\x7fber\nmore", "amber"),
            (b"\x7f\x7fa\x04", "a"),
        ] {
            assert_eq!(typed(keys).unwrap().reveal(), text);
        }
        assert_eq!(
            typed(&b"am\x03"[..]).unwrap_err().kind(),
            ErrorKind::Interrupted
        );
        assert_eq!(
            typed(&b"\x04"[..]).unwrap_err().kind(),
            ErrorKind::UnexpectedEof
        );
    }
}
