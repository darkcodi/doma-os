//! The owner's projects, and the packages in their lock files.
//!
//! [`projects`] looks for Git repositories and folders with a lock file below the home folder. [`Kind::read`] says which packages
//! a lock file names, and also takes one that is only text, such as an old one from Git's history.
//!
//! Lock files come with the projects of strangers. So nothing here follows a link, waits for a device or runs a program, sizes have
//! a limit, and a name or version that nobody would publish is left out.

mod find;
pub mod hit;
mod lock;

pub use find::{Found, Limits, LockFile, Project, elsewhere, projects, projects_in};
pub use lock::{Ecosystem, Kind, Package, Source, Unreadable};
