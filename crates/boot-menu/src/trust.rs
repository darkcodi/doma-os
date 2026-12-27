//! Whether the menu got through the last starts. If not, it stays away, and systemd-boot shows its own.
//!
//! `EFI/doma/state` always has the same size and is overwritten in place, so nothing in the file system changes. Before the
//! menu does anything with the display, it writes down one more attempt there, and once it hands over or somebody has
//! pressed a key, it takes that back. A computer that hangs in between is switched off by somebody or by its own watchdog.

use alloc::string::String;

/// A sector, which a disk writes whole or not at all.
pub const SIZE: usize = 512;
/// After so many starts in a row that got stuck, the menu stays away until it is installed again.
const MOST: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub stuck: u32,
    /// The ID of the version that was started last.
    pub last: Option<String>,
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
                "last" => state.last = Some(value.into()),
                _ => {}
            }
        }
        state
    }

    pub fn write(&self) -> [u8; SIZE] {
        let mut text = alloc::format!("stuck {}\n", self.stuck);
        if let Some(last) = &self.last {
            text += &alloc::format!("last {last}\n");
        }
        if let Some(took) = self.took {
            text += &alloc::format!("took {took}\n");
        }
        let mut bytes = [b'\n'; SIZE];
        // A name that is too long is left out.
        if text.len() > SIZE {
            text.truncate(8);
        }
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        bytes
    }

    pub fn stays_away(&self) -> bool {
        self.stuck >= MOST
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_written_is_read_again() {
        let mut state = State {
            stuck: 1,
            last: Some("nixos-abc.conf".into()),
            took: None,
        };
        assert_eq!(State::read(&state.write()), state);
        assert!(!state.stays_away());
        state.stuck = 2;
        assert!(State::read(&state.write()).stays_away());
        state.last = Some("x".repeat(600));
        assert_eq!(State::read(&state.write()).stuck, 2);
        // A new or a broken file.
        assert_eq!(State::read(&[0; SIZE]), State::default());
        assert_eq!(State::read(&[0xff; 7]), State::default());
    }
}
