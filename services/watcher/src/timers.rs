//! What the kernel tells by itself: an app has had so much processor time, a program starts, memory runs short.
//!
//! None of it needs any rights beyond those of the person who has signed in.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// Every timer sends this signal, and it is only ever read from a descriptor.
fn signal() -> i32 {
    libc::SIGRTMIN() + 4
}

/// Holds the signal of the timers back, or it would end this program. Before there is a second thread.
pub fn hold_signal() -> io::Result<()> {
    let done =
        unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &only_ours(), std::ptr::null_mut()) };
    match done {
        0 => Ok(()),
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

fn only_ours() -> libc::sigset_t {
    // SAFETY: A set of signals is plain numbers, and `sigemptyset` fills it.
    unsafe {
        let mut set = zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, signal());
        set
    }
}

/// Wakes this program when there is something to read, or when the kernel has something urgent to say.
pub(crate) fn watch<T: AsRawFd + Owned>(file: T, what: Interest) -> io::Result<AsyncFd<T>> {
    // SAFETY: Whatever is `Owned` keeps its descriptor open until it is dropped, and always has the same one.
    unsafe { AsyncFd::register_with_interest(file, what) }.map_err(Into::into)
}

pub(crate) trait Owned {}
impl Owned for File {}
impl Owned for OwnedFd {}

/// The processes whose time is up.
pub struct Alarms(AsyncFd<File>);

impl Alarms {
    /// After [`hold_signal`].
    pub fn new() -> io::Result<Alarms> {
        // SAFETY: The set lives until the call returns, and the new descriptor belongs to nobody else.
        let file = unsafe {
            let flags = libc::SFD_NONBLOCK | libc::SFD_CLOEXEC;
            let fd = libc::signalfd(-1, &only_ours(), flags);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            File::from_raw_fd(fd)
        };
        Ok(Alarms(watch(file, Interest::READABLE)?))
    }

    pub async fn next(&mut self) -> io::Result<i32> {
        let mut bytes = [0; size_of::<libc::signalfd_siginfo>()];
        let read = |file: &File| {
            let mut file = file;
            file.read_exact(&mut bytes)
        };
        self.0.async_io(Interest::READABLE, read).await?;
        // SAFETY: The kernel has filled all of it, and every value of these numbers is allowed.
        let news: libc::signalfd_siginfo =
            unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast()) };
        // What `Timer::new` gave along.
        Ok(news.ssi_ptr as i32)
    }
}

/// Goes off once when a process has had a processor for so long, on however many threads. Costs nothing until then.
#[derive(Debug)]
pub struct Timer(libc::timer_t);

// SAFETY: It is a number of the kernel's, and belongs to the process and not to a thread.
unsafe impl Send for Timer {}

impl Timer {
    pub fn new(pid: i32, after: Duration) -> io::Result<Timer> {
        // SAFETY: The kernel writes the clock and the timer into places that live here, and only reads `event`. The pointer in
        // there is a number that comes back with the signal.
        let timer = unsafe {
            let mut clock = 0;
            let error = libc::clock_getcpuclockid(pid, &mut clock);
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
            let mut event: libc::sigevent = zeroed();
            event.sigev_notify = libc::SIGEV_SIGNAL;
            event.sigev_signo = signal();
            event.sigev_value.sival_ptr = pid as usize as *mut libc::c_void;
            let mut timer: libc::timer_t = zeroed();
            if libc::timer_create(clock, &mut event, &mut timer) != 0 {
                return Err(io::Error::last_os_error());
            }
            Timer(timer)
        };
        timer.set(after)?;
        Ok(timer)
    }

    pub fn set(&self, after: Duration) -> io::Result<()> {
        // SAFETY: The timer is there until it is dropped, and the kernel only reads the time.
        let done = unsafe {
            let mut when: libc::itimerspec = zeroed();
            when.it_value.tv_sec = after.as_secs() as _;
            when.it_value.tv_nsec = after.subsec_nanos() as _;
            libc::timer_settime(self.0, 0, &when, std::ptr::null_mut())
        };
        match done {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: Nobody else has this number.
        unsafe { libc::timer_delete(self.0) };
    }
}

/// Says that some program has started, on the whole computer.
pub struct Starts(AsyncFd<OwnedFd>);

impl Starts {
    /// Kernels before 6.6 tell this only root.
    pub fn new() -> io::Result<Starts> {
        const CONNECTOR: i32 = 11;
        // `CN_IDX_PROC` and `CN_VAL_PROC`.
        const PROCESSES: u32 = 1;
        // `PROC_CN_MCAST_LISTEN`, and of all news only `PROC_EVENT_EXEC`.
        const LISTEN: u32 = 1;
        const STARTS: u32 = 2;
        // SAFETY: Every pointer is to something that lives until its call returns, with the size that is given along.
        let socket = unsafe {
            let kind = libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
            let fd = libc::socket(libc::AF_NETLINK, kind, CONNECTOR);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let socket = OwnedFd::from_raw_fd(fd);
            let mut address: libc::sockaddr_nl = zeroed();
            address.nl_family = libc::AF_NETLINK as _;
            address.nl_groups = PROCESSES;
            let size = size_of::<libc::sockaddr_nl>() as u32;
            if libc::bind(fd, (&raw const address).cast(), size) != 0 {
                return Err(io::Error::last_os_error());
            }
            // The header of netlink with the length of everything and `NLMSG_DONE`, that of the connector, and the wish.
            let message: [u32; 11] = [44, 3, 0, 0, PROCESSES, PROCESSES, 0, 0, 8, LISTEN, STARTS];
            let size = size_of_val(&message);
            if libc::send(fd, message.as_ptr().cast(), size, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            socket
        };
        Ok(Starts(watch(socket, Interest::READABLE)?))
    }

    /// Waits for the next one. What comes after it wakes this program all the same, so drop this then.
    pub async fn next(&mut self) -> io::Result<()> {
        self.0.readable().await?.clear_ready();
        Ok(())
    }
}

/// Says when programs have to wait for memory.
pub struct Shortage(AsyncFd<File>);

impl Shortage {
    /// A fifth of a second within two. Without root, the kernel allows only whole pairs of seconds.
    pub fn new() -> io::Result<Shortage> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/proc/pressure/memory")?;
        file.write_all(b"some 200000 2000000\0")?;
        Ok(Shortage(watch(file, Interest::PRIORITY)?))
    }

    pub async fn next(&mut self) -> io::Result<()> {
        self.0.ready(Interest::PRIORITY).await?.clear_ready();
        Ok(())
    }
}
