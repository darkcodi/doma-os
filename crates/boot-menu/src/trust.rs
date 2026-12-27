//! Whether the menu got through the last starts. If not, it stays away, and the computer starts as if there were none.
//!
//! `EFI/doma/state` always has the same size and is overwritten in place, so nothing in the file system changes. Before the
//! menu does anything with the display, it writes down that it has begun, and takes that back as soon as it has got through or
//! somebody has pressed a key. A computer that hangs in between is switched off by somebody or by its own watchdog, and then
//! the note is still there.
//!
//! The next start goes without the menu in any case. After that it may try once more, because most likely somebody has only
//! switched the computer off in that second. If it gets stuck again, it stays away until there is another one.

use alloc::string::String;

/// A sector, which a disk writes whole or not at all.
pub const SIZE: usize = 512;
/// After so many tries that got stuck, the menu stays away until another one is installed.
const MOST: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub stuck: u32,
    /// One start has gone without the menu since it got stuck.
    pub rested: bool,
    /// The ID of the version that was started last.
    pub last: Option<String>,
    /// The number of the commit that was started with it, if it was one. A menu from before there were any doesn't write it.
    pub commit: Option<u32>,
    /// How long the start took longer because of the menu, in milliseconds, without the time it waits for a key. For people
    /// who want to know: nothing reads it.
    pub took: Option<u64>,
}

impl State {
    pub fn read(bytes: &[u8]) -> State {
        let text = core::str::from_utf8(bytes).unwrap_or_default();
        let mut state = State::default();
        for (key, value) in crate::entries::lines(text) {
            match key {
                "stuck" => state.stuck = value.parse().unwrap_or(0),
                "rested" => state.rested = true,
                "last" => state.last = Some(value.into()),
                "commit" => state.commit = value.parse().ok(),
                _ => {}
            }
        }
        state
    }

    pub fn write(&self) -> [u8; SIZE] {
        let mut text = alloc::format!("stuck {}\n", self.stuck);
        if self.rested {
            text += "rested yes\n";
        }
        let short = text.len();
        if let Some(last) = &self.last {
            text += &alloc::format!("last {last}\n");
        }
        if let Some(commit) = self.commit {
            text += &alloc::format!("commit {commit}\n");
        }
        if let Some(took) = self.took {
            text += &alloc::format!("took {took}\n");
        }
        let mut bytes = [b'\n'; SIZE];
        // A name that is too long is left out.
        if text.len() > SIZE {
            text.truncate(short);
        }
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        bytes
    }

    /// Whether the menu may show at this start. Has to be written down before anything else happens.
    pub fn begin(&mut self) -> bool {
        if self.stuck >= MOST {
            return false;
        }
        if self.stuck > 0 && !self.rested {
            self.rested = true;
            return false;
        }
        self.stuck += 1;
        self.rested = false;
        true
    }

    /// It got through.
    pub fn passed(&mut self) {
        (self.stuck, self.rested) = (0, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_written_is_read_again() {
        let mut state = State {
            stuck: 1,
            rested: true,
            last: Some("nixos-abc.conf".into()),
            commit: Some(57),
            took: None,
        };
        assert_eq!(State::read(&state.write()), state);
        // Too long to fit. What counts is still there.
        state.last = Some("x".repeat(600));
        assert_eq!(
            State::read(&state.write()),
            State {
                last: None,
                commit: None,
                ..state
            }
        );
        // One that the menu of an earlier Doma has written, and how that one reads a new one: it skips what it doesn't know.
        let before = State::read(b"stuck 0\nlast nixos-abc.conf\ntook 412\n\n\n");
        assert_eq!(
            (before.last.as_deref(), before.commit),
            (Some("nixos-abc.conf"), None)
        );
        state.last = Some(alloc::format!("nixos-{}.conf", "a".repeat(64)));
        (state.commit, state.took) = (Some(u32::MAX), Some(u64::MAX));
        let all = state.write();
        assert_eq!(State::read(&all).last, state.last);
        assert!(all.starts_with(b"stuck 1\nrested yes\nlast nixos-aaa"));
        // A new or a broken file.
        for broken in [
            &[b'\n'; SIZE][..],
            &[0; SIZE],
            &[0xff; 7],
            b"stuck -1\nlast",
        ] {
            assert_eq!(State::read(broken), State::default());
        }
    }

    /// What happens at so many starts in a row. Every time that the menu shows, `ends` says whether it gets through.
    fn starts(count: usize, ends: impl Fn(usize) -> bool) -> Vec<&'static str> {
        let mut disk = State::default().write();
        (0..count)
            .map(|start| {
                let mut state = State::read(&disk);
                let shows = state.begin();
                disk = state.write();
                match (shows, ends(start)) {
                    (false, _) => "without",
                    (true, false) => "stuck",
                    (true, true) => {
                        state.passed();
                        disk = state.write();
                        "good"
                    }
                }
            })
            .collect()
    }

    #[test]
    fn after_a_menu_that_got_stuck_comes_a_start_without_it() {
        assert_eq!(starts(3, |_| true), ["good", "good", "good"]);
        // Never two in a row, and after two in all it stays away.
        assert_eq!(
            starts(6, |_| false),
            ["stuck", "without", "stuck", "without", "without", "without"]
        );
        // Somebody has switched the computer off in the wrong second.
        assert_eq!(
            starts(5, |start| start != 1),
            ["good", "stuck", "without", "good", "good"]
        );
        // And again, months later: that doesn't add up.
        assert_eq!(
            starts(7, |start| start != 0 && start != 4),
            [
                "stuck", "without", "good", "good", "stuck", "without", "good"
            ]
        );
    }
}
