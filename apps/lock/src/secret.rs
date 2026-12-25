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

    /// Hands the text on and leaves nothing behind.
    pub fn take(&mut self) -> Secret {
        std::mem::take(self)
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
    fn taking_leaves_nothing() {
        let mut secret = Secret::new("amber");
        assert_eq!(secret.take().expose(), "amber");
        assert!(secret.is_empty());
    }
}
