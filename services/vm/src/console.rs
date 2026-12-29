//! What comes out of the console of a machine. An app that has taken the machine over can write anything there, for as long as it likes.

use std::io::{self, BufRead};

/// Longer lines are cut into pieces.
const LONGEST: u64 = 4096;
/// The first program says a handful of things. After these, nobody listens any more.
const MOST: usize = 200;

/// Calls `hear` for each line, and comes back when the machine is off. `all` is for tests, which want to hear everything.
pub fn listen(mut from: impl BufRead, all: bool, mut hear: impl FnMut(&str)) -> io::Result<()> {
    let mut line = Vec::new();
    let mut count = 0;
    loop {
        line.clear();
        if io::Read::take(&mut from, LONGEST).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        count += 1;
        if all || count <= MOST {
            // The log is for people, so nothing in there may move their cursor or change their colors.
            let text = String::from_utf8_lossy(&line);
            hear(
                &text
                    .trim_end()
                    .replace(|c: char| c.is_control() && c != '\t', "\u{fffd}"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(from: &[u8], all: bool) -> Vec<String> {
        let mut lines = Vec::new();
        listen(from, all, |line| lines.push(line.to_owned())).unwrap();
        lines
    }

    #[test]
    fn lines_come_one_by_one() {
        assert_eq!(
            heard(b"one\r\ntwo\n\nlast", false),
            ["one", "two", "", "last"]
        );
        assert_eq!(heard(b"\x1b[31mred", false), ["\u{fffd}[31mred"]);
    }

    #[test]
    fn a_line_without_an_end_and_too_many_lines_are_cut() {
        let endless = vec![b'x'; 3 * LONGEST as usize];
        let lines = heard(&endless, false);
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|line| line.len() == LONGEST as usize));
        assert_eq!(heard(&b"\n".repeat(MOST + 50), false).len(), MOST);
        assert_eq!(heard(&b"\n".repeat(MOST + 50), true).len(), MOST + 50);
    }
}
