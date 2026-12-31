//! A password on its way from the keyboard to whoever checks it.

use zeroize::Zeroize;

/// Text that is wiped when it is dropped, and that never shows up in a log, a saved state or a control tree.
///
/// There is no `Clone`, `Display` or `Serialize` on purpose: whoever needs the text has to call [`Secret::expose`], and that is
/// easy to search for.
#[derive(Default)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Self {
        Secret(text.into())
    }

    /// The text itself, for the one who checks it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// How many characters it has, for as many dots.
    pub fn letters(&self) -> usize {
        self.0.chars().count()
    }

    /// Adds to the end. When the text outgrows its place, the old place is wiped, which `String` wouldn't do.
    pub fn push(&mut self, more: &str) {
        let needed = self.0.len() + more.len();
        if needed > self.0.capacity() {
            let mut larger = String::with_capacity(needed.next_power_of_two().max(256));
            larger.push_str(&self.0);
            self.0.zeroize();
            self.0 = larger;
        }
        self.0.push_str(more);
    }

    /// Takes the last character away.
    pub fn pop(&mut self) {
        // What is cut off stays in memory until the text is dropped, which wipes the whole place.
        self.0.pop();
    }

    /// Hands the text on and leaves nothing behind.
    pub fn take(&mut self) -> Secret {
        std::mem::take(self)
    }
}

/// Keeps other programs of the same user from looking into the memory of this one, and a crash from leaving a copy of it on the
/// disk. For programs in which somebody types a password.
pub fn keep_out() {
    use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};
    let none = Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    let _ = setrlimit(Resource::Core, none);
    let _ = set_dumpable_behavior(DumpableBehavior::NotDumpable);
}

/// The same as [`keep_out`], and only for as long as this lives. For a program in which somebody types a password now and then,
/// such as Control Panel. Meanwhile, others can't tell which program it is, so it can't ask them for anything big. A crash leaves
/// no copy on the disk afterwards either, because what was typed may still be somewhere.
#[derive(Debug)]
pub struct KeptOut(());

impl KeptOut {
    pub fn begin() -> KeptOut {
        use rustix::process::{DumpableBehavior, Resource, Rlimit};
        let none = Rlimit {
            current: Some(0),
            // Another program of the owner could raise it again up to this.
            maximum: Some(0),
        };
        let _ = rustix::process::setrlimit(Resource::Core, none);
        let _ = rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable);
        KeptOut(())
    }
}

impl Drop for KeptOut {
    fn drop(&mut self) {
        use rustix::process::DumpableBehavior;
        let _ = rustix::process::set_dumpable_behavior(DumpableBehavior::Dumpable);
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not even the length.
        f.write_str("Secret")
    }
}

/// For tests, and for asking whether two fields hold the same.
impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_never_shows_up_in_a_log() {
        let secret = Secret::new("amber");
        assert_eq!(format!("{secret:?}"), "Secret");
        assert_eq!(format!("{:?}", Some(&secret)), "Some(Secret)");
    }

    #[test]
    fn it_grows_and_shrinks_by_whole_characters() {
        let mut secret = Secret::default();
        for _ in 0..300 {
            secret.push("ü");
        }
        assert_eq!((secret.letters(), secret.len()), (300, 600));
        secret.pop();
        assert_eq!(secret.letters(), 299);
        Secret::default().pop();
    }

    #[test]
    fn others_are_kept_out_only_for_a_while() {
        use rustix::process::{DumpableBehavior, dumpable_behavior};
        // As the profile service finds out who asks for something.
        let is_known = || {
            let exe = format!("/proc/{}/exe", std::process::id());
            let asks = std::process::Command::new("readlink").arg(exe).output();
            asks.unwrap().status.success()
        };
        let kept = KeptOut::begin();
        assert_eq!(dumpable_behavior().unwrap(), DumpableBehavior::NotDumpable);
        assert!(!is_known());
        drop(kept);
        assert_eq!(dumpable_behavior().unwrap(), DumpableBehavior::Dumpable);
        assert!(is_known());
    }

    #[test]
    fn a_crash_leaves_no_copy_afterwards_either() {
        use rustix::process::{Resource, getrlimit};
        drop(KeptOut::begin());
        let limit = getrlimit(Resource::Core);
        assert_eq!((limit.current, limit.maximum), (Some(0), Some(0)));
    }

    #[test]
    fn taking_leaves_nothing() {
        let mut secret = Secret::new("amber");
        assert_eq!(secret.take().expose(), "amber");
        assert!(secret.is_empty());
    }
}
