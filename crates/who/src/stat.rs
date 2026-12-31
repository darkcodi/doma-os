//! What the kernel says about one process.

use std::fs;
use std::path::Path;

/// `/proc/<pid>/stat`, as far as it matters here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    /// The name that the kernel has for it. The process can change that.
    pub name: String,
    pub state: char,
    pub parent: i32,
    /// Its job, as shells call it.
    pub group: i32,
    pub session: i32,
    /// The terminal that it belongs to, as a number of the kernel. 0 for none.
    pub terminal: i32,
    /// The job that has the keyboard of that terminal.
    pub foreground: i32,
    /// In ticks since the computer started. With this, a number that was given away again isn't mistaken for the process that had it
    /// before.
    pub start: u64,
}

impl Stat {
    pub fn read(folder: &Path) -> Option<Stat> {
        let text = fs::read(folder.join("stat")).ok()?;
        Stat::parse(&String::from_utf8_lossy(&text))
    }

    /// The name stands in brackets, and can have any letters in it, also brackets.
    fn parse(text: &str) -> Option<Stat> {
        let (before, after) = text.rsplit_once(')')?;
        let (_, name) = before.split_once('(')?;
        let fields: Vec<&str> = after.split_whitespace().collect();
        // The first one is the third of `man 5 proc_pid_stat`.
        let number = |field: usize| fields.get(field - 3)?.parse::<i32>().ok();
        Some(Stat {
            name: name.to_owned(),
            state: fields.first()?.chars().next()?,
            parent: number(4)?,
            group: number(5)?,
            session: number(6)?,
            terminal: number(7)?,
            foreground: number(8)?,
            start: fields.get(22 - 3)?.parse().ok()?,
        })
    }

    pub fn has_ended(&self) -> bool {
        matches!(self.state, 'Z' | 'X' | 'x')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cant_pretend_to_be_numbers() {
        let text = "7 (a) S 1 1 1) S 4 7 4 34818 7 0 0 0 0 0 0 0 0 0 20 0 1 0 85 0";
        let stat = Stat::parse(text).unwrap();
        assert_eq!(stat.name, "a) S 1 1 1");
        assert_eq!((stat.parent, stat.group, stat.session), (4, 7, 4));
        assert_eq!((stat.terminal, stat.foreground), (34818, 7));
        assert_eq!(stat.start, 85);
        assert_eq!(Stat::parse("7 (a"), None);
    }
}
