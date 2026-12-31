//! Doma Keys, the part that has the secrets. It runs as a system user of its own, so no program of the owner can read its files
//! or its memory.
//!
//! **Every front end is the same function:** `serve(listener, core)` waits for its socket until the service ends, in a thread of its own, and
//! knows nothing but [`doma_keys::Core`]. `main.rs` starts all of them.
//!
//! | File | What it is |
//! | --- | --- |
//! | [`service`] | **Open or closed:** the sign-in, the lock, the sign-out, a new password, and what no password opens any more |
//! | [`core`] | [`doma_keys::Core`] on top of the vault and the guard: the only place where an entry is opened |
//! | [`slots`] | The main key, and the passwords that open it |
//! | [`disk`], [`own`] | The folder of the service, and the small files in it that are sealed for this computer alone |
//! | [`shelf`] | What systemd holds while the service is replaced |
//! | [`away`] | What stays in memory while the screen is locked |
//! | [`lock`] | Hears that the screen is locked and that the last session has ended |
//! | [`guard`] | Asks the guard who somebody is, asks the owner through it, and writes the log |
//! | [`desk`] | The lists and balloons that wait for a click |
//! | [`gate`] | The socket of root, where PAM hands over the password of the sign-in |
//! | [`firefox`] | The socket of the add-on: which logins fit, and what was typed |
//! | [`passkeys`] | Makes them and signs with them |
//! | [`ssh`] | The SSH agent |
//! | [`apps`] | The passwords of apps, as the Secret Service on the owner's session bus |
//! | [`saved`], [`old`] | Those passwords on the disk, and what oo7 had |
//! | [`travel`] | The set for the repository, the other computers and the 24 words |
//! | [`one_password`] | Keeps it the same as 1Password |
//! | [`checks`] | Weak, reused, leaked and ending ones, for **To look at** |

pub mod apps;
pub mod away;
pub mod checks;
pub mod core;
pub mod desk;
pub mod disk;
pub mod firefox;
pub mod gate;
pub mod guard;
pub mod lock;
pub mod old;
pub mod one_password;
pub mod own;
pub mod passkeys;
pub mod saved;
pub mod service;
pub mod shelf;
pub mod slots;
pub mod ssh;
pub mod travel;

use doma_keys::{Asker, Core};
use std::sync::Arc;

/// For the socket of root.
pub const SIGN_IN: &str = "/run/doma-keys/sign-in";
/// As long as PAM lets a password be.
pub const LONGEST: usize = 512;

/// The socket of the owner. Who it is comes from the guard, for each connection.
pub fn door_of_owner(
    listener: std::os::unix::net::UnixListener,
    service: Arc<service::Service>,
) -> std::io::Result<()> {
    let core: Arc<dyn Core> = service;
    let asks = core.clone();
    doma_keys::door::serve(listener, core, move |peer| {
        // If nobody knows who it is, it may still hear what is the matter, as every program may.
        let nobody = || Asker::of(doma_guard::Who::default(), Some(peer.process()));
        Some(asks.who(peer.process()).unwrap_or_else(nobody))
    })
}
