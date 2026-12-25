//! Who gets the keys while a preview has the focus (docs/DESIGN.md, "Share and About Doma").
//!
//! Every key goes to the preview, `Super` included. The way out is `Ctrl + Alt`, pressed and released without another key
//! in between, so that `Ctrl + Alt + T` still works inside. A key that is down when the preview loses the keyboard is
//! released there, or it would go on repeating.

use std::collections::BTreeSet;

/// What happens to a key. The numbers are Linux key codes (`input-event-codes.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Out {
    Press(u32),
    Release(u32),
    /// The person wants out. From now on, keys go to Doma again.
    LetGo,
}

const CTRL: [u32; 2] = [29, 97];
const ALT: [u32; 2] = [56, 100];

#[derive(Debug, Default)]
pub struct Keys {
    inside: bool,
    held: BTreeSet<u32>,
    /// `Ctrl` and `Alt` are down, and nothing else was pressed since.
    way_out: bool,
}

impl Keys {
    /// Whether the preview gets the keys.
    pub fn are_inside(&self) -> bool {
        self.inside
    }

    /// A click into the preview, or the window got the focus.
    pub fn enter(&mut self) {
        self.inside = true;
        self.way_out = false;
    }

    /// The window lost the focus, or somebody clicked outside.
    pub fn leave(&mut self) -> Vec<Out> {
        self.inside = false;
        self.way_out = false;
        std::mem::take(&mut self.held)
            .into_iter()
            .map(Out::Release)
            .collect()
    }

    pub fn key(&mut self, code: u32, down: bool) -> Vec<Out> {
        if !self.inside {
            return Vec::new();
        }
        if down {
            // The system inside repeats keys by itself.
            if !self.held.insert(code) {
                return Vec::new();
            }
            let held = |keys: [u32; 2]| keys.iter().any(|k| self.held.contains(k));
            let only = self
                .held
                .iter()
                .all(|k| CTRL.contains(k) || ALT.contains(k));
            self.way_out = only && held(CTRL) && held(ALT);
            return vec![Out::Press(code)];
        }
        if !self.held.remove(&code) {
            // It was pressed before the preview had the keyboard.
            return Vec::new();
        }
        let mut out = vec![Out::Release(code)];
        if self.way_out {
            out.extend(self.leave());
            out.push(Out::LetGo);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u32 = 20;
    const SUPER: u32 = 125;

    fn inside() -> Keys {
        let mut keys = Keys::default();
        keys.enter();
        keys
    }

    #[test]
    fn every_key_goes_in_and_super_too() {
        let mut keys = inside();
        assert_eq!(keys.key(SUPER, true), [Out::Press(SUPER)]);
        assert_eq!(keys.key(SUPER, true), [], "repeated by the system inside");
        assert_eq!(keys.key(SUPER, false), [Out::Release(SUPER)]);
    }

    #[test]
    fn ctrl_and_alt_lead_out() {
        let mut keys = inside();
        keys.key(29, true);
        keys.key(56, true);
        assert_eq!(
            keys.key(29, false),
            [Out::Release(29), Out::Release(56), Out::LetGo]
        );
        assert!(!keys.are_inside());
        assert_eq!(keys.key(56, false), []);
        assert_eq!(keys.key(T, true), [], "Doma gets the keys now");
    }

    #[test]
    fn a_shortcut_with_ctrl_and_alt_stays_inside() {
        let mut keys = inside();
        for code in [97, 100, T] {
            keys.key(code, true);
        }
        for code in [T, 100, 97] {
            assert_eq!(keys.key(code, false), [Out::Release(code)]);
        }
        assert!(keys.are_inside());
    }

    #[test]
    fn no_key_stays_down_when_the_focus_goes() {
        let mut keys = inside();
        keys.key(T, true);
        keys.key(29, true);
        assert_eq!(keys.leave(), [Out::Release(T), Out::Release(29)]);
        keys.enter();
        assert_eq!(keys.key(T, false), [], "it was let go outside");
    }
}
