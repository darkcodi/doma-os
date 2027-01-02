//! What is left once everything is open. Landlock holds the files, and seccomp the rest.

use doma_limits::Call;
use rustix::fd::BorrowedFd;
use std::path::PathBuf;

/// Beside reading, writing and memory. Landlock looks at each of them that opens something.
const LOOK: &[Call] = &[
    Call::Any(libc::SYS_openat),
    Call::Any(libc::SYS_openat2),
    Call::Any(libc::SYS_getdents64),
    Call::Any(libc::SYS_readlink),
    Call::Any(libc::SYS_readlinkat),
    Call::Any(libc::SYS_fstat),
    Call::Any(libc::SYS_newfstatat),
    Call::Any(libc::SYS_statx),
    Call::Any(libc::SYS_fstatfs),
    // Only how something was opened. The same call can have signals sent to other programs.
    Call::With(libc::SYS_fcntl, 1, libc::F_GETFL as u32),
];

/// For the new folder. Landlock looks at what is made and removed, but not at rights and times. So those only change for something
/// that is open, and what is outside can't be opened.
const MAKE: &[Call] = &[
    Call::Any(libc::SYS_mkdirat),
    Call::Any(libc::SYS_linkat),
    Call::Any(libc::SYS_symlinkat),
    Call::Any(libc::SYS_unlinkat),
    Call::Any(libc::SYS_fchmod),
    // Without a path.
    Call::Without(libc::SYS_utimensat, 1),
];

fn calls(makes: bool) -> Vec<Call> {
    [LOOK, if makes { MAKE } else { &[] }].concat()
}

/// The proof reader starts with an archive and an empty output directory.
/// Both limits are mandatory. The Debian reader duplicates the open archive
/// to read its control and data members.
pub fn restrict_unpack(into: BorrowedFd<'_>) -> std::io::Result<()> {
    doma_limits::folders([], Some(into)).map_err(std::io::Error::other)?;
    let mut allowed = calls(true);
    allowed.push(Call::With(libc::SYS_fcntl, 1, libc::F_DUPFD_CLOEXEC as u32));
    doma_limits::only(&allowed)
}

/// Gives up everything but these files and folders to read, and this folder to write into. If the kernel can't do a part of it,
/// that is a line in the log, and the work goes on without that part.
pub fn close(read: impl IntoIterator<Item = PathBuf>, into: Option<BorrowedFd>) {
    if let Err(why) = doma_limits::folders(read, into) {
        tracing::warn!("The kernel doesn't keep this archive away from other files: {why}");
    }
    if let Err(why) = doma_limits::only(&calls(into.is_some())) {
        tracing::warn!("The kernel doesn't keep this archive away from the internet: {why}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::fd::AsFd;
    use rustix::fs::{AtFlags, CWD, Mode, OFlags};
    use std::fs::{self, File};
    use std::io::Read;
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::process::{Command, exit};

    /// Not a test of its own: a decoder that was taken over, in another process. It writes what worked.
    #[test]
    fn inside() {
        let words: Vec<String> = std::env::args().skip_while(|word| word != "--").collect();
        let [_, home, address, is_held] = &words[..] else {
            return;
        };
        let at = |path: &str| Path::new(home).join(path);
        let mut archive = File::open(at("Downloads/a.zip")).unwrap();
        let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let new = rustix::fs::open(at("Downloads/new"), flags, Mode::empty()).unwrap();
        let parent = rustix::process::getppid().unwrap().as_raw_nonzero().get();
        if is_held == "held" {
            // The two parts of `close`, where nothing may be missing.
            doma_limits::folders([], Some(new.as_fd())).unwrap();
            doma_limits::only(&calls(true)).unwrap();
        }
        let mut worked = Vec::new();
        let mut attempt = |name: &'static str, works: bool| {
            if works {
                worked.push(name);
            }
        };
        let (key, other) = (at(".ssh/id"), at("Downloads/other"));

        // Nobody to tell.
        attempt("internet", TcpStream::connect(address.as_str()).is_ok());
        attempt("udp", UdpSocket::bind("127.0.0.1:0").is_ok());
        attempt("bus", UnixStream::connect(at("bus")).is_ok());

        // No other program.
        let sh = Command::new("sh").args(["-c", "exit 0"]).status();
        attempt("program", sh.is_ok_and(|status| status.success()));
        // SAFETY: signal 0 only asks, a copy of this process ends at once, and the others get plain numbers.
        unsafe {
            let copy = libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0);
            if copy == 0 {
                libc::_exit(0);
            }
            attempt("copy", copy > 0);
            attempt("signal", libc::kill(parent, 0) == 0);
            let thread = libc::syscall(libc::SYS_tgkill, parent, parent, 0);
            attempt("signal to a thread", thread == 0);
            let owner = libc::fcntl(0, libc::F_SETOWN, parent);
            attempt("signal by a file", owner == 0);
        }
        let memory = format!("/proc/{parent}/environ");
        attempt("other memory", fs::read(memory).is_ok());

        // No other file, whatever the way to it.
        attempt("read a key", fs::read(&key).is_ok());
        attempt("list the home folder", fs::read_dir(home).is_ok());
        let path = rustix::fs::open(&key, OFlags::PATH, Mode::empty());
        let by_number = path.is_ok_and(|path| {
            use std::os::fd::AsRawFd;
            fs::read(format!("/proc/self/fd/{}", path.as_raw_fd())).is_ok()
        });
        attempt("read by its number", by_number);
        let up = rustix::fs::openat(&new, "../other", OFlags::RDONLY, Mode::empty());
        attempt("read one step up", up.is_ok());
        let link = rustix::fs::symlinkat(&key, &new, "link");
        let through = rustix::fs::openat(&new, "link", OFlags::RDONLY, Mode::empty());
        attempt("read through a link", link.is_ok() && through.is_ok());
        let second = rustix::fs::linkat(CWD, &key, &new, "second", AtFlags::empty());
        attempt("give it a second name", second.is_ok());
        attempt("write beside", fs::write(at("Downloads/evil"), "").is_ok());
        attempt(
            "change another",
            File::options().append(true).open(&other).is_ok(),
        );
        attempt("remove another", fs::remove_file(&other).is_ok());
        attempt(
            "move a key",
            fs::rename(&key, at("Downloads/new/key")).is_ok(),
        );
        let everybody = fs::Permissions::from_mode(0o777);
        attempt(
            "open it to everybody",
            fs::set_permissions(home, everybody).is_ok(),
        );
        let now = rustix::fs::Timestamps {
            last_access: rustix::fs::Timespec {
                tv_sec: 1,
                tv_nsec: 0,
            },
            last_modification: rustix::fs::Timespec {
                tv_sec: 1,
                tv_nsec: 0,
            },
        };
        let time = rustix::fs::utimensat(CWD, at("bus"), &now, AtFlags::empty());
        attempt("change a time", time.is_ok());

        // What stays.
        let mut text = String::new();
        attempt("ARCHIVE", archive.read_to_string(&mut text).is_ok());
        let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY;
        let mine = rustix::fs::openat(&new, "mine", flags, Mode::from_raw_mode(0o600));
        attempt("NEW FILE", mine.is_ok());
        println!("worked: {}.", worked.join(", "));
        exit(0);
    }

    fn attack(held: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        fs::create_dir_all(at("Downloads/new")).unwrap();
        fs::create_dir(at(".ssh")).unwrap();
        for path in [".ssh/id", "Downloads/a.zip", "Downloads/other"] {
            fs::write(at(path), "x").unwrap();
        }
        let _bus = UnixListener::bind(at("bus")).unwrap();
        symlink("/", at("Downloads/root")).unwrap();
        let port = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = port.local_addr().unwrap().to_string();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "limits::tests::inside", "--nocapture", "--"])
            .args([dir.path().to_str().unwrap(), &address, held])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stdout);
        let line = said.lines().find_map(|line| line.split("worked: ").nth(1));
        line.unwrap_or_else(|| panic!("it didn't run: {output:?}"))
            .to_owned()
    }

    #[test]
    fn whoever_takes_over_a_decoder_has_the_archive_and_the_new_folder() {
        assert_eq!(attack("held"), "ARCHIVE, NEW FILE.");
    }

    /// Otherwise the one above would prove nothing.
    #[test]
    fn without_limits_all_of_it_works() {
        let free = attack("free");
        assert_eq!(free.split(", ").count(), 23, "{free}");
    }
}
