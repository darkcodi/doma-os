//! What comes out of a machine, line by line: its console, and the answers of its shell.
//!
//! A thread reads all the time, because QEMU throws away what a console says while nobody listens.

use std::io::{BufRead, BufReader, Read};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

#[derive(Default)]
pub(crate) struct Lines {
    heard: Mutex<Heard>,
    news: Condvar,
}

#[derive(Default)]
struct Heard {
    lines: Vec<String>,
    /// The first one that nobody has asked for yet.
    next: usize,
    /// Nobody is on the other side any more.
    over: bool,
}

/// Why there is no next line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Silence {
    TooLate,
    Over,
}

impl Lines {
    /// Reads until the other side is gone. `also` gets every line, too.
    pub fn listen(
        from: impl Read + Send + 'static,
        also: impl Fn(&str) + Send + 'static,
    ) -> Arc<Lines> {
        let lines = Arc::new(Lines::default());
        let heard = lines.clone();
        thread::spawn(move || {
            let mut from = BufReader::new(from);
            let mut line = Vec::new();
            while from
                .read_until(b'\n', &mut line)
                .is_ok_and(|length| length > 0)
            {
                let text = String::from_utf8_lossy(&line).replace('\r', "");
                let text = text.trim_end();
                also(text);
                heard.lock().lines.push(text.to_owned());
                heard.news.notify_all();
                line.clear();
            }
            heard.lock().over = true;
            heard.news.notify_all();
        });
        lines
    }

    /// The next line that nobody has asked for yet. Waits for it.
    pub fn next(&self, deadline: Option<Instant>) -> Result<String, Silence> {
        let mut heard = self.lock();
        loop {
            if let Some(line) = heard.lines.get(heard.next).cloned() {
                heard.next += 1;
                return Ok(line);
            }
            if heard.over {
                return Err(Silence::Over);
            }
            heard = match deadline {
                None => self
                    .news
                    .wait(heard)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(Silence::TooLate);
                    }
                    let (heard, _) = self
                        .news
                        .wait_timeout(heard, left)
                        .unwrap_or_else(PoisonError::into_inner);
                    heard
                }
            };
        }
    }

    /// The end of all there is, whether somebody has asked for it or not.
    pub fn last(&self, most: usize) -> Vec<String> {
        let heard = self.lock();
        heard.lines[heard.lines.len().saturating_sub(most)..].to_vec()
    }

    fn lock(&self) -> MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Write, pipe};
    use std::time::Duration;

    #[test]
    fn lines_come_once_and_in_order() {
        let (from, mut to) = pipe().unwrap();
        let lines = Lines::listen(from, |_| ());
        let soon = || Some(Instant::now() + Duration::from_millis(20));
        assert_eq!(lines.next(soon()), Err(Silence::TooLate));
        to.write_all(b"one\r\ntwo \nthree").unwrap();
        assert_eq!(lines.next(None).unwrap(), "one");
        assert_eq!(lines.next(None).unwrap(), "two");
        assert_eq!(lines.next(soon()), Err(Silence::TooLate));
        drop(to);
        assert_eq!(lines.next(None).unwrap(), "three");
        assert_eq!(lines.next(None), Err(Silence::Over));
        assert_eq!(lines.last(2), ["two", "three"]);
    }
}
