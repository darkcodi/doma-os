//! Gives up everything but reading, writing and memory. For good, and before anybody looks at the first byte of a file.
//!
//! Whoever takes over a decoder then holds an open picture, a piece of memory to write to, and nothing else: no files, no
//! network, no other programs, and only so much memory and time.

use std::{fs::File, io, os::fd::AsFd};

use doma_pictures::answer::Want;
use memmap2::Mmap;
use rustix::process::Resource;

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

/// Closes the cage. A decoder needs what is open, memory and threads, and nothing else.
pub fn close(want: Want) -> io::Result<()> {
    // Small pictures also wait for whatever else wants to run. That isn't worth giving up for.
    if let Want::Small(_) = want {
        let _ = rustix::process::nice(5);
    }
    doma_limits::at_most(&limits(want))?;
    doma_limits::only(&[])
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
        let tries: [&dyn Fn() -> bool; 8] = [
            &|| std::fs::read("/etc/passwd").is_ok(),
            &|| std::fs::read_dir("/").is_ok(),
            &|| std::fs::write("/tmp/doma-was-here", "").is_ok(),
            &|| std::net::TcpStream::connect(address).is_ok(),
            &|| Command::new("/bin/true").status().is_ok(),
            &|| rustix::process::test_kill_process(parent).is_ok(),
            // Another call for signals. A panic needs it for this process itself. SAFETY: signal 0 only asks.
            &|| unsafe {
                let parent = parent.as_raw_nonzero().get();
                libc::syscall(libc::SYS_tgkill, parent, parent, 0) == 0
            },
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
