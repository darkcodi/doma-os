//! Doma Keys, the part that has the secrets. It runs as a system user of its own, so no program of the owner can read its files
//! or its memory.
//!
//! - [`slots`]: the key of the vault, and the passwords that open it
//! - [`vault`]: open or closed, and the entries on the disk
//! - [`gate`]: the two sockets. One is for root, where PAM hands over the password of the sign-in, and one is for the owner
//! - [`apps`]: the passwords of apps, as the Secret Service on the owner's session bus
//! - [`old`]: takes over what oo7 has

pub mod apps;
pub mod gate;
pub mod old;
pub mod slots;
pub mod vault;

/// For the socket of root.
pub const SIGN_IN: &str = "/run/doma-keys/sign-in";
/// For the socket of the owner.
pub const OWNER: &str = "/run/doma-keys/owner";
/// As long as PAM lets a password be.
pub const LONGEST: usize = 512;
