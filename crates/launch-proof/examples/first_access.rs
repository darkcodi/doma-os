//! Only for the `before` example. Runs at the first opportunity in each
//! real Electron image and exits without opening a desktop or a profile.

mod probe;

#[used]
#[unsafe(link_section = ".init_array")]
static START: extern "C" fn(libc::c_int, *const *const libc::c_char, *const *const libc::c_char) =
    start;

extern "C" fn start(
    argc: libc::c_int,
    argv: *const *const libc::c_char,
    _: *const *const libc::c_char,
) {
    // SAFETY: the launcher sets these strings before exec, there are no
    // threads changing the environment and all calls use their exact ABI.
    unsafe {
        let helper = libc::getenv(c"DOMA_PROOF_TOOL".as_ptr());
        let denied = libc::getenv(c"DOMA_PROOF_DENIED".as_ptr());
        let record = libc::getenv(c"DOMA_PROOF_RECORD".as_ptr());
        if helper.is_null() || denied.is_null() || record.is_null() || libc::getuid() == 0 {
            return;
        }
        // glibc passes the actual exec arguments to .init_array. Open the
        // archive named to Electron and compare it with the verified handle.
        let mut expected: libc::stat = std::mem::zeroed();
        let mut actual: libc::stat = std::mem::zeroed();
        if argc != 2 || libc::fstat(probe::PACKAGE, &mut expected) != 0 {
            libc::_exit(118);
        }
        let archive = libc::open(*argv.add(1), libc::O_RDONLY | libc::O_NOFOLLOW);
        if archive < 0
            || libc::fstat(archive, &mut actual) != 0
            || (actual.st_dev, actual.st_ino) != (expected.st_dev, expected.st_ino)
        {
            libc::_exit(119);
        }
        libc::close(archive);
        libc::close(probe::PACKAGE);
        let answer = probe::send(b'm');
        // Signal zero checks permission without sending a signal.
        let mut sibling = 0i32;
        if libc::read(probe::SERVICE, (&raw mut sibling).cast(), 4) != 4
            || sibling <= 0
            || libc::kill(sibling, 0) != -1
            || *libc::__errno_location() != libc::EPERM
        {
            libc::_exit(117);
        }
        if answer > 1 || probe::send(b'l') != 1 || probe::send(b'c') != 0 {
            libc::_exit(112);
        }
        // Neither its own registration nor cgroup membership is writable.
        for path in [record.cast_const(), c"/sys/fs/cgroup/cgroup.procs".as_ptr()] {
            if libc::open(path, libc::O_WRONLY) >= 0 {
                libc::_exit(113);
            }
        }
        // An actual exec, with no permission in Other programs.
        let end = std::ptr::null();
        libc::execve(denied, [denied.cast_const(), end].as_ptr(), [end].as_ptr());
        if *libc::__errno_location() != libc::EACCES {
            libc::_exit(114);
        }
        // A fork with no shared state. Only the child starts the allowed
        // tool. The parent never waits for it.
        match libc::syscall(
            libc::SYS_clone,
            libc::SIGCHLD,
            0usize,
            0usize,
            0usize,
            0usize,
        ) {
            -1 => libc::_exit(115),
            0 => {
                let words = [helper.cast_const(), c"--survivor".as_ptr(), end];
                libc::execve(helper, words.as_ptr(), [end].as_ptr());
                libc::_exit(116);
            }
            _ => libc::_exit(0),
        }
    }
}
