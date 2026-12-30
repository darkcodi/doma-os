//! Doma Keys, the part that has the secrets. It runs as a system user of its own, so no program of the owner can read its files
//! or its memory.
//!
//! **Every front end is the same function:** `serve(listener, core)` waits for its socket until the service ends, in a thread of its own, and
//! knows nothing but [`doma_keys::Core`]. `main.rs` starts all of them.
//!
//! | File | What it is | Package |
//! | --- | --- | --- |
//! | [`core`] | [`doma_keys::Core`] on top of the vault and the guard | 1 |
//! | [`guard`] | Asks the guard who somebody is, asks the owner through it, and writes the log | 1 |
//! | [`lock`] | Hears that the screen is locked, that the computer sleeps, and that the session has ended | 1 |
//! | [`desk`] | The lists and balloons that wait for a click | 1 |
//! | [`firefox`] | The socket of the add-on: which logins fit, and what was typed | 3 |
//! | [`passkeys`] | Makes them and signs with them | 4 |
//! | [`ssh`] | The SSH agent | 5 |
//! | [`travel`] | The set for the repository, the other computers and the 24 words | 7 |
//! | [`apps`] | The passwords of apps, as the Secret Service on the owner's session bus | 8 |
//! | [`saved`] | The same on the disk | 8 |
//! | [`old`] | What oo7 had before Doma Keys | 8 |
//! | [`checks`] | Weak, reused, leaked and ending ones, for **To look at** | 9 |
//!
//! The rest is from the trial, and packages 1 and 8 make the real one out of it:
//!
//! - [`slots`]: the key of the vault, and the passwords that open it
//! - [`gate`]: the two sockets. One is for root, where PAM hands over the password of the sign-in, and one is for the owner

pub mod apps;
pub mod checks;
pub mod core;
pub mod desk;
pub mod firefox;
pub mod gate;
pub mod guard;
pub mod lock;
pub mod old;
pub mod passkeys;
pub mod saved;
pub mod slots;
pub mod ssh;
pub mod travel;

/// For the socket of root.
pub const SIGN_IN: &str = "/run/doma-keys/sign-in";
/// For the socket of the owner.
pub const OWNER: &str = "/run/doma-keys/owner";
/// As long as PAM lets a password be.
pub const LONGEST: usize = 512;
