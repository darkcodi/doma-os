//! Gives up everything but reading, writing and memory. For good, and before anybody looks at the first byte of a file.
//!
//! Whoever takes over a decoder then holds an open picture, a piece of memory to write to, and nothing else: no files, no
//! network, no other programs, and only so much memory and time.

use std::{collections::BTreeMap, fs::File, io, os::fd::AsFd};

use doma_pictures::answer::Want;
use memmap2::Mmap;
use rustix::process::{Resource, Rlimit};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule,
};

/// Everything a decoder may ask of the kernel.
const ALLOWED: &[libc::c_long] = &[
    // What is open.
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_writev,
    libc::SYS_close,
    libc::SYS_lseek,
    // Memory.
    libc::SYS_mmap,
    libc::SYS_munmap,
    libc::SYS_mremap,
    libc::SYS_mprotect,
    libc::SYS_madvise,
    libc::SYS_brk,
    // Threads of its own. `clone` has a condition below, and `clone3` always fails, so that `clone` is used.
    libc::SYS_clone3,
    libc::SYS_futex,
    libc::SYS_sched_yield,
    libc::SYS_sched_getaffinity,
    libc::SYS_set_robust_list,
    libc::SYS_rseq,
    libc::SYS_gettid,
    // Ending, also with a panic.
    libc::SYS_getpid,
    libc::SYS_tgkill,
    libc::SYS_sigaltstack,
    libc::SYS_rt_sigreturn,
    libc::SYS_rt_sigprocmask,
    libc::SYS_rt_sigaction,
    libc::SYS_getrandom,
    libc::SYS_exit,
    libc::SYS_exit_group,
];

/// The most memory. Photos of 200 million pixels take 600 MB, and their half on top.
pub const MEMORY: u64 = 3 << 30;
/// For a small picture. A photo of 48 million pixels fits.
const MEMORY_SMALL: u64 = 3 << 29;
/// How many threads a decoder may have. More would only take more memory on a laptop.
pub const THREADS: usize = 4;

fn limits(want: Want) -> [(Resource, u64); 4] {
    let (memory, seconds) = match want {
        Want::Small(_) => (MEMORY_SMALL, 15),
        Want::Whole(_) => (MEMORY, 60),
        // Whoever looks at it for longer gets a new one.
        Want::Moving(_) => (MEMORY_SMALL, 300),
    };
    [
        (Resource::As, memory),
        // Counts all threads together.
        (Resource::Cpu, seconds),
        // The answer, which is a file in memory.
        (Resource::Fsize, memory),
        (Resource::Core, 0),
    ]
}

/// Closes the cage.
pub fn close(want: Want) -> io::Result<()> {
    // If memory runs out, this has to go and not the desktop. Small pictures also wait for whatever else wants to run.
    // Neither is worth giving up for.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    if let Want::Small(_) = want {
        let _ = rustix::process::nice(5);
    }
    for (what, most) in limits(want) {
        let limit = Rlimit {
            current: Some(most),
            maximum: Some(most),
        };
        rustix::process::setrlimit(what, limit)?;
    }
    let mut rules: BTreeMap<libc::c_long, Vec<SeccompRule>> =
        ALLOWED.iter().map(|call| (*call, Vec::new())).collect();
    // A new thread, never a new process.
    let thread = libc::CLONE_THREAD as u64;
    let is_thread = SeccompCondition::new(
        0,
        SeccompCmpArgLen::Dword,
        SeccompCmpOp::MaskedEq(thread),
        thread,
    );
    let is_thread = is_thread.and_then(|is_thread| SeccompRule::new(vec![is_thread]));
    rules.insert(libc::SYS_clone, vec![is_thread.map_err(io::Error::other)?]);
    // What `clone3` should do is in memory, where a filter can't look. The C library asks for `clone` if there is none.
    let only = BTreeMap::from([(libc::SYS_clone3, Vec::new())]);
    let missing = SeccompAction::Errno(libc::ENOSYS as u32);
    apply(only, SeccompAction::Allow, missing)?;
    let refused = SeccompAction::Errno(libc::EPERM as u32);
    apply(rules, refused, SeccompAction::Allow)
}

fn apply(
    rules: BTreeMap<libc::c_long, Vec<SeccompRule>>,
    others: SeccompAction,
    these: SeccompAction,
) -> io::Result<()> {
    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(io::Error::other)?;
    let filter = SeccompFilter::new(rules, others, these, arch).map_err(io::Error::other)?;
    let filter: BpfProgram = filter.try_into().map_err(io::Error::other)?;
    // Also sets no_new_privs, which the kernel asks for.
    seccompiler::apply_filter(&filter).map_err(io::Error::other)
}

/// The file.
pub fn input() -> io::Result<Mmap> {
    let file = crate::standing(io::stdin().as_fd())?;
    // SAFETY: if somebody makes the file shorter meanwhile, this process ends with a signal, and that is what it is for.
    unsafe { Mmap::map(&file) }
}

/// Where the answer goes.
pub fn output() -> io::Result<File> {
    crate::standing(io::stdout().as_fd())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::process::{Command, Stdio};

    /// This test program again, and what it does in the cage.
    fn in_the_cage(what: &str) -> Option<i32> {
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cage::tests::inside", "--nocapture", "--", what])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        status.unwrap().code()
    }

    /// Not a test of its own: what the others start as another process.
    #[test]
    fn inside() {
        let words: Vec<String> = std::env::args().collect();
        if words.iter().any(|word| word == "break-out") {
            std::process::exit(break_out());
        }
        if words.iter().any(|word| word == "threads") {
            close(Want::Whole(1)).unwrap();
            let sums: Vec<_> = (0..THREADS as u64)
                .map(|n| std::thread::spawn(move || (0..1000 * n).sum::<u64>()))
                .collect();
            let all: u64 = sums.into_iter().map(|sum| sum.join().unwrap()).sum();
            std::process::exit(i32::from(all == 0));
        }
        if words.iter().any(|word| word == "too-much") {
            close(Want::Small(1)).unwrap();
            let mut much: Vec<u8> = Vec::new();
            let refused = much.try_reserve_exact(MEMORY_SMALL as usize).is_err();
            std::process::exit(i32::from(!refused));
        }
    }

    /// Tries what a decoder that was taken over would try. The number says what worked.
    fn break_out() -> i32 {
        let port = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = port.local_addr().unwrap();
        // Asking for it later is refused, too.
        let parent = rustix::process::getppid().unwrap();
        close(Want::Whole(1)).unwrap();
        let tries: [&dyn Fn() -> bool; 7] = [
            &|| std::fs::read("/etc/passwd").is_ok(),
            &|| std::fs::read_dir("/").is_ok(),
            &|| std::fs::write("/tmp/doma-was-here", "").is_ok(),
            &|| std::net::TcpStream::connect(address).is_ok(),
            &|| Command::new("/bin/true").status().is_ok(),
            &|| rustix::process::test_kill_process(parent).is_ok(),
            // SAFETY: a copy of this process would end at once.
            &|| match unsafe { libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0) } {
                0 => std::process::exit(0),
                pid => pid > 0,
            },
        ];
        let worked = tries.iter().position(|works| works());
        worked.map_or(0, |at| at as i32 + 1)
    }

    #[test]
    fn whoever_takes_over_a_decoder_reaches_nothing() {
        assert_eq!(
            in_the_cage("break-out"),
            Some(0),
            "the number says what worked"
        );
    }

    #[test]
    fn a_decoder_has_threads_but_not_all_the_memory() {
        assert_eq!(in_the_cage("threads"), Some(0));
        assert_eq!(in_the_cage("too-much"), Some(0));
    }
}
