//! What a program of Doma gives up, for good. From then on the kernel refuses it, whatever happens to the program, and refuses it
//! to everything that the program starts.
//!
//! - [`only`] leaves a program the few calls that it names. That is for whoever reads a file from a stranger.
//! - [`folders`] leaves it a few files and folders.
//! - [`give_up`] is the first line of an app that reads files itself. [`of`] has what each of them can do without, and Control Panel
//!   shows it.
//!
//! All of this counts for the thread that calls it, and for those that it starts afterwards. So it comes before there are any.

mod apps;
mod calls;
mod folders;

pub use apps::{Limits, give_up, of};
pub use calls::{Call, ChildCalls, only};
pub use folders::{folders, loader};

use rustix::process::{Resource, Rlimit};
use std::io;

/// Closes what whoever started this process has left open by mistake. Only the three usual ends stay, so this comes before anything
/// is opened.
pub fn inherit_nothing() -> io::Result<()> {
    // SAFETY: nothing in this process has opened anything yet, so nobody owns what is closed.
    match unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The most that this process ever gets of these. And if the memory of the computer runs out, it ends before the desktop does.
pub fn at_most(limits: &[(Resource, u64)]) -> io::Result<()> {
    // Not worth giving up for.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    for (what, most) in limits {
        let limit = Rlimit {
            current: Some(*most),
            maximum: Some(*most),
        };
        rustix::process::setrlimit(*what, limit)?;
    }
    Ok(())
}
