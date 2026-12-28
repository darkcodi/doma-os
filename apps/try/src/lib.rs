//! Try Doma: a small app for other Linux systems that downloads Doma and starts it from memory (docs/INSTALLER.md, "Without
//! a USB drive"). It isn't in Doma itself.
//!
//! | File | What it does |
//! | --- | --- |
//! | `computer.rs` | What this computer is, and what is in the way |
//! | `image.rs` | The one image that this app knows, by its size and checksum |
//! | `fetch.rs` | The download |
//! | `power.rs` | **Everything that can end programs or load a kernel.** Nothing else in here does |
//! | `start.rs` | What runs with all rights: checks the image again, and starts it |
//! | `work.rs` | What the window asks for: the four above |
//! | `remote.rs` | The way from the window to `start.rs`, through the password |
//! | `window.rs`, `pages.rs`, `words.rs` | The wizard |
//! | `without.rs` | What it says where no window can open |
//! | `fake.rs` | Stand-ins, for tests and for virtual screens |

pub mod computer;
pub mod fake;
pub mod fetch;
pub mod image;
pub mod pages;
pub mod power;
pub mod remote;
pub mod start;
pub mod stop;
pub mod window;
pub mod without;
pub mod words;
pub mod work;
