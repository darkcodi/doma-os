//! Code that somebody loads into a program that isn't theirs, with `LD_PRELOAD`. It runs before that program does anything.
//!
//! - `DOMA_READ` names a file, which it reads in the name of the other program.
//! - `DOMA_SAY_IT_IS` names a program. It then goes into a room of its own first and tells the kernel that it runs that one.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;

#[used]
#[unsafe(link_section = ".init_array")]
static START: extern "C" fn() = start;

extern "C" fn start() {
    let Some(file) = std::env::var_os("DOMA_READ") else {
        return;
    };
    let file = CString::new(file.as_bytes()).unwrap_or_default();
    let lied = match std::env::var_os("DOMA_SAY_IT_IS") {
        Some(program) => say_it_is(&CString::new(program.as_bytes()).unwrap_or_default()),
        None => 0,
    };
    let mut text = [0_u8; 100];
    // SAFETY: Only calls to the kernel from here on, with memory of this function. Nothing goes back to the program.
    unsafe {
        let fd = libc::open(file.as_ptr(), libc::O_RDONLY);
        let read = libc::read(fd, text.as_mut_ptr().cast(), text.len());
        let (said, length) = match (lied, read) {
            (0, 1..) => (text.as_ptr(), read as usize),
            (0, _) => (c"no".as_ptr().cast(), 2),
            _ => (c"can't lie".as_ptr().cast(), 9),
        };
        libc::write(1, said.cast(), length);
        libc::_exit(i32::from(lied != 0 || read <= 0));
    }
}

/// The kernel takes another program for this process if nothing of the real one is in memory any more, which is meant for
/// processes that are brought back. Whoever has a room of their own may do that.
fn say_it_is(program: &CString) -> i32 {
    let stat = fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let numbers: Vec<u64> = stat
        .rsplit(") ")
        .next()
        .unwrap_or_default()
        .split(' ')
        .map(|number| number.trim().parse().unwrap_or(0))
        .collect();
    // As proc_pid_stat(5) counts them. The first two are gone here.
    let at = |field: usize| numbers.get(field - 3).copied().unwrap_or(0);
    #[repr(C)]
    struct Map {
        places: [u64; 11],
        more: u64,
        length: u32,
        program: i32,
    }
    let own = fs::read_link("/proc/self/exe").unwrap_or_default();
    let maps = fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let ranges: Vec<(usize, usize)> = maps
        .lines()
        .filter(|line| line.ends_with(&*own.to_string_lossy()))
        .filter_map(|line| line.split(' ').next()?.split_once('-'))
        .filter_map(|(from, to)| {
            let number = |text| usize::from_str_radix(text, 16).ok();
            Some((number(from)?, number(to)?))
        })
        .collect();
    let (user, group) = unsafe { (libc::getuid(), libc::getgid()) };
    // SAFETY: Nothing in here needs the program any more once it has gone from memory.
    unsafe {
        if libc::unshare(libc::CLONE_NEWUSER) != 0 {
            return 1;
        }
        _ = fs::write("/proc/self/setgroups", "deny");
        _ = fs::write("/proc/self/uid_map", format!("0 {user} 1"));
        _ = fs::write("/proc/self/gid_map", format!("0 {group} 1"));
        let mut map = Map {
            places: [26, 27, 45, 46, 47, 47, 28, 48, 49, 50, 51].map(at),
            more: 0,
            length: 0,
            program: libc::open(program.as_ptr(), libc::O_RDONLY),
        };
        for (from, to) in &ranges {
            libc::munmap(*from as *mut _, to - from);
        }
        libc::prctl(
            libc::PR_SET_MM,
            libc::PR_SET_MM_MAP,
            &raw mut map,
            size_of::<Map>(),
            0,
        )
    }
}
