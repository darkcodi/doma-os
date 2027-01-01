//! The guard: decides as root what programs may do with the owner's consent. `crates/guard` has the types, and is how others ask.
//!
//! | File | What it does |
//! | --- | --- |
//! | `guard.rs` | Puts it together: is it allowed, or does somebody have to be asked? |
//! | `typed.rs` | Whether the owner has really typed it |
//! | `root.rs` | What a program needs to become root |
//! | `door.rs` | The socket for hooks that run as root, such as the one in `sudo` |
//! | `proof.rs` | The socket where services of Doma prove which connections are their own |
//! | `polkit.rs` | The other door to root: `systemctl`, `pkexec`, `run0` and services that ask polkit |
//! | `visit.rs` | Gets into a session, because polkit wants an agent from in there |
//! | `bus.rs` | `os.doma.Guard1` on the system bus |
//! | `window.rs` | Starts `doma-question` on the owner's desktop |
//! | `grants.rs` | What is allowed for a while |
//! | `always.rs` | What is allowed without an end, and the proof that it is this program |
//! | `log.rs` | The log |
//! | `look.rs` | What a program of the owner is about to do, for Doma Keys |
//! | `files/` | Protected files, which has a table of its own |
//! | `people.rs` | Who has an account |
//!
//! **Who may answer.** Only the window that this service has started, over a pipe of its own. It runs as a user of its own, so no
//! program of the owner can look into it, change it or end it. It gets a connection to the desktop that this service has opened, after
//! asking the kernel who listens there: Doma's session manager, which the sign-in has started. The compositor lets only a real keyboard
//! and mouse into such a window.
//!
//! **Who may ask.** Root, and the vault of Doma Keys. Who wants something is never what they say, but what the kernel says about a
//! process that they hold.

pub mod always;
pub mod bus;
pub mod door;
pub mod files;
pub mod grants;
pub mod guard;
pub mod log;
pub mod look;
pub mod people;
pub mod polkit;
pub mod proof;
pub mod root;
pub mod typed;
pub mod visit;
pub mod window;

pub use guard::Guard;
