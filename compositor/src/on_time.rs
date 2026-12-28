//! The thread that takes input and puts the picture together never waits for a processor, however much others want one.
//!
//! For that it has the lowest of the kernel's real-time priorities (`SCHED_RR`, 1). Every ordinary program waits for it, and sound,
//! which has more, doesn't. Nothing that this thread starts inherits it, neither threads nor programs.
//!
//! **A mistake that runs in circles would hold a processor for good.** So the kernel counts how long the thread runs without a
//! pause. After [`LONGEST`] it sends a signal, and the thread is an ordinary one again before anything else happens. That is said
//! in the journal. As soon as the thread has finished what kept it so long, it gets its priority back, but only [`TIMES`] times in
//! all.
//!
//! The system has to allow it (`nix/modules/first.nix`). Without that, everything works as before. It doesn't come from `rtkit`,
//! where most programs get it: the kernel would end the whole desktop after such a stretch.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::time::Duration;

use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

const PRIORITY: i32 = 1;
/// Twelve pictures at 60 Hz. Reading or waiting for the graphics card is a pause.
pub const LONGEST: Duration = Duration::from_millis(200);
/// So often it gets its priority. After that, something is wrong with it.
const TIMES: u32 = 3;

/// The thread that is on time, for the signal.
static THREAD: AtomicI32 = AtomicI32::new(0);
/// It has run for too long, and is an ordinary one again.
static HAS_FALLEN: AtomicBool = AtomicBool::new(false);

const SAID: &[u8] = b"<4>The compositor has been busy for 0.2 seconds without a pause. It waits for its turn now, like every other program.\n";

/// The priority of the thread that made it.
#[derive(Debug)]
pub struct OnTime {
    /// So often it can still get it.
    left: u32,
}

impl OnTime {
    /// Gives this thread its priority. `None` if the system doesn't allow it.
    pub fn start() -> Option<OnTime> {
        // SAFETY: it only makes system calls and writes to atomics.
        let old = unsafe { libc::signal(libc::SIGXCPU, falls as *const () as libc::sighandler_t) };
        if old == libc::SIG_ERR {
            return None;
        }
        HAS_FALLEN.store(false, SeqCst);
        // SAFETY: it has no conditions.
        THREAD.store(unsafe { libc::gettid() }, SeqCst);
        match take() {
            Ok(()) => {
                tracing::info!("Input and pictures go before every ordinary program.");
                Some(OnTime { left: TIMES - 1 })
            }
            Err(error) => {
                tracing::info!(
                    "Input and pictures wait for their turn like every other program: {error}"
                );
                None
            }
        }
    }

    /// The end of a turn of the loop, just before it waits for something to happen.
    pub fn settled(&mut self) {
        if !HAS_FALLEN.swap(false, SeqCst) {
            return;
        }
        if self.left == 0 {
            tracing::warn!(
                "The compositor was busy for too long again and again. Input and pictures wait for their turn until the next start."
            );
            return;
        }
        self.left -= 1;
        if let Err(error) = take() {
            tracing::warn!("Input and pictures wait for their turn from now on: {error}");
        }
    }
}

fn take() -> std::io::Result<()> {
    // Before anything else, because without it nothing would stop the thread. The kernel raises it with each signal.
    let own = getrlimit(Resource::Rttime);
    let current = Some(LONGEST.as_micros() as u64);
    setrlimit(Resource::Rttime, Rlimit { current, ..own })?;
    set(libc::SCHED_RR, PRIORITY)
}

/// Whoever this thread starts is ordinary (`SCHED_RESET_ON_FORK`). The kernel lets nobody take that back.
fn set(policy: libc::c_int, priority: libc::c_int) -> std::io::Result<()> {
    let priority = libc::sched_param {
        sched_priority: priority,
    };
    let policy = policy | libc::SCHED_RESET_ON_FORK;
    // SAFETY: a system call that reads the priority.
    match unsafe { libc::sched_setscheduler(THREAD.load(SeqCst), policy, &priority) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// The kernel says that the thread has run for too long. It may be in the middle of anything, so this makes only system calls.
extern "C" fn falls(_: libc::c_int) {
    // SAFETY: the place of the number belongs to this thread, and `write` reads a text that is always there.
    unsafe {
        let error = *libc::__errno_location();
        let _ = set(libc::SCHED_OTHER, 0);
        HAS_FALLEN.store(true, SeqCst);
        libc::write(libc::STDERR_FILENO, SAID.as_ptr().cast(), SAID.len());
        *libc::__errno_location() = error;
    }
}

/// A program that was started from here can't take the priority either. Makes only system calls, for between fork and exec.
pub(crate) fn not_for_others() {
    let none = Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    let _ = setrlimit(Resource::Rtprio, none);
}
