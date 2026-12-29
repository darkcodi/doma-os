//! Whether files behave as programs expect, and what happens when somebody is gone.

mod common;

use common::{DEADLINE, World, c, errno, names, start, within, world};
use doma_permissions::May;
use rustix::fs::{FallocateFlags, FlockOperation, SeekFrom as To};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

fn both(path: &Path) -> File {
    let mut how = OpenOptions::new();
    how.read(true).write(true).create(true).open(path).unwrap()
}

/// An app that may do everything in these folders.
fn open_world(name: &str, test: impl FnOnce(&World)) {
    world(name, |w| {
        w.gate.allow("~/Documents", May::ReadAndChange);
        w.gate.allow("~/Pictures", May::ReadAndChange);
        test(w);
        assert!(w.gate.asked().is_empty());
    });
}

#[test]
fn files_behave() {
    open_world("files_behave", |w| {
        for folder in ["Documents", "."] {
            let path = w.home.join(folder).join("big");
            let real = match folder {
                "." => w.own.join("big"),
                _ => w.owner.join("Documents/big"),
            };
            let mut file = both(&path);
            // More than one request, and not at a round place.
            let data: Vec<u8> = (0..5_000_000u32).map(|n| (n % 251) as u8).collect();
            file.write_all(&data).unwrap();
            assert!(fs::read(&real).unwrap() == data);
            assert!(fs::read(&path).unwrap() == data);
            file.write_all_at(b"hello", 1_234_567).unwrap();
            let mut five = [0; 5];
            File::open(&real)
                .unwrap()
                .read_exact_at(&mut five, 1_234_567)
                .unwrap();
            assert_eq!(&five, b"hello");
            file.set_len(10).unwrap();
            assert_eq!(fs::metadata(&real).unwrap().len(), 10);

            // Holes, and space that is taken before it is needed
            file.set_len(0).unwrap();
            file.write_all_at(b"x", 1 << 20).unwrap();
            assert_eq!(rustix::fs::seek(&file, To::Data(0)), Ok(1 << 20));
            assert_eq!(rustix::fs::seek(&file, To::Hole(0)), Ok(0));
            let result = rustix::fs::fallocate(&file, FallocateFlags::empty(), 0, 2 << 20);
            assert_eq!(result, Ok(()));
            assert_eq!(file.metadata().unwrap().len(), 2 << 20);

            // Adding at the end, also behind what somebody else has added
            fs::write(&path, "one ").unwrap();
            let mut end = OpenOptions::new().append(true).open(&path).unwrap();
            end.write_all(b"two ").unwrap();
            let mut other = OpenOptions::new().append(true).open(&real).unwrap();
            other.write_all(b"three ").unwrap();
            end.write_all(b"four").unwrap();
            assert_eq!(fs::read_to_string(&real).unwrap(), "one two three four");
            // What another program has changed is there when the file is opened next.
            assert_eq!(fs::read_to_string(&path).unwrap(), "one two three four");

            // Copies inside of the disk
            let copy = both(&path.with_extension("copy"));
            let n = rustix::fs::copy_file_range(&File::open(&path).unwrap(), None, &copy, None, 99);
            assert_eq!(n, Ok(18));
            assert_eq!(
                fs::read(path.with_extension("copy")).unwrap(),
                b"one two three four"
            );

            // A file without a name goes on
            let mut open = both(&path);
            fs::remove_file(&path).unwrap();
            open.write_all(b"ONE").unwrap();
            assert_eq!(open.metadata().unwrap().len(), 18);
            open.set_len(3).unwrap();
            open.seek(SeekFrom::Start(0)).unwrap();
            let mut text = String::new();
            open.read_to_string(&mut text).unwrap();
            assert_eq!(text, "ONE");
            assert!(!real.exists());

            // Notes, and how much room there is
            let copy = path.with_extension("copy");
            let flags = rustix::fs::XattrFlags::empty();
            if rustix::fs::setxattr(&copy, "user.from", b"web", flags).is_ok() {
                let mut value = [0; 10];
                assert_eq!(rustix::fs::getxattr(&copy, "user.from", &mut value), Ok(3));
                let mut list = vec![0; 100];
                let n = rustix::fs::listxattr(&copy, &mut list).unwrap();
                assert_eq!(&list[..n], b"user.from\0");
                rustix::fs::removexattr(&copy, "user.from").unwrap();
            }
            let (here, there) = (
                rustix::fs::statvfs(&copy).unwrap(),
                rustix::fs::statvfs(&w.owner).unwrap(),
            );
            assert_eq!(
                here.f_blocks * here.f_frsize,
                there.f_blocks * there.f_frsize
            );
        }
    });
}

#[test]
fn memory_and_disk_are_the_same() {
    open_world("memory_and_disk_are_the_same", |w| {
        let path = w.home.join("Documents/map");
        fs::write(&path, vec![b'a'; 100_000]).unwrap();
        let file = both(&path);
        let map = |how| {
            // SAFETY: a new mapping of an open file. It is only used below, while the file has this length.
            let at = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    100_000,
                    libc::PROT_READ | libc::PROT_WRITE,
                    how,
                    file.as_raw_fd(),
                    0,
                )
            };
            assert_ne!(at, libc::MAP_FAILED);
            // SAFETY: as above, and nobody else has this mapping.
            unsafe { std::slice::from_raw_parts_mut(at.cast::<u8>(), 100_000) }
        };
        let shared = map(libc::MAP_SHARED);
        let private = map(libc::MAP_PRIVATE);
        private[70_000] = b'p';
        shared[50_000] = b's';
        // SAFETY: the whole mapping from above.
        assert_eq!(
            unsafe { libc::msync(shared.as_mut_ptr().cast(), 100_000, libc::MS_SYNC) },
            0
        );
        let real = fs::read(w.owner.join("Documents/map")).unwrap();
        assert_eq!((real[50_000], real[70_000]), (b's', b'a'));
        file.write_all_at(b"w", 60_000).unwrap();
        assert_eq!((shared[60_000], private[70_000]), (b'w', b'p'));
    });
}

fn lock(file: &File, kind: libc::c_int, command: libc::c_int) -> i32 {
    // SAFETY: all zeros are a lock for the whole file, and it lives as long as the call.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = kind as libc::c_short;
    // SAFETY: as above.
    match unsafe { libc::fcntl(file.as_raw_fd(), command, &mut lock) } {
        0 => 0,
        _ => std::io::Error::last_os_error().raw_os_error().unwrap(),
    }
}

/// A program outside and the app must not write the same database at once.
#[test]
fn locks_count_inside_and_outside() {
    open_world("locks_count_inside_and_outside", |w| {
        let path = w.home.join("Documents/a.txt");
        let (inside, outside) = (both(&path), both(&w.owner.join("Documents/a.txt")));
        // `flock`
        let (shut, try_shut) = (
            FlockOperation::LockExclusive,
            FlockOperation::NonBlockingLockExclusive,
        );
        rustix::fs::flock(&inside, shut).unwrap();
        assert!(rustix::fs::flock(&outside, try_shut).is_err());
        let second = both(&path);
        assert!(rustix::fs::flock(&second, try_shut).is_err());
        drop(inside);
        within({
            let outside = outside.try_clone().unwrap();
            move || rustix::fs::flock(&outside, shut).unwrap()
        });
        // Waiting for it, while everything else goes on
        let waits = start(move || rustix::fs::flock(&second, shut));
        within({
            let path = path.clone();
            move || assert_eq!(fs::read_to_string(path).unwrap(), "about a")
        });
        assert!(waits.try_recv().is_err());
        rustix::fs::flock(&outside, FlockOperation::Unlock).unwrap();
        waits.recv_timeout(DEADLINE).unwrap().unwrap();

        // `fcntl`: from outside, a lock of a descriptor, because all of this is one process.
        let inside = both(&path);
        assert_eq!(lock(&inside, libc::F_WRLCK, libc::F_SETLK), 0);
        assert_eq!(
            lock(&outside, libc::F_WRLCK, libc::F_OFD_SETLK),
            libc::EAGAIN
        );
        // The same process may lock it again through another descriptor, and closing that one gives up all.
        let other = both(&path);
        assert_eq!(lock(&other, libc::F_WRLCK, libc::F_SETLK), 0);
        drop(other);
        assert_eq!(lock(&outside, libc::F_WRLCK, libc::F_OFD_SETLK), 0);
        assert_eq!(lock(&inside, libc::F_RDLCK, libc::F_SETLK), libc::EAGAIN);
        let waits = start(move || lock(&inside, libc::F_WRLCK, libc::F_SETLKW));
        assert_eq!(lock(&outside, libc::F_UNLCK, libc::F_OFD_SETLK), 0);
        assert_eq!(waits.recv_timeout(DEADLINE).unwrap(), 0);
    });
}

fn cat(path: &Path) -> Child {
    let mut command = Command::new("cat");
    command
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn().unwrap()
}

fn signal(child: &Child, signal: i32) {
    // SAFETY: a process of ours that nobody has waited for yet, so the number is still its own.
    assert_eq!(unsafe { libc::kill(child.id() as i32, signal) }, 0);
}

#[test]
fn a_killed_app_ends_while_it_waits() {
    world("a_killed_app_ends_while_it_waits", |w| {
        w.gate.thinks();
        let file = w.home.join("Documents/a.txt");
        for (n, kill) in [libc::SIGKILL, libc::SIGTERM].iter().enumerate() {
            let mut app = cat(&file);
            w.gate.wait_for(n + 1);
            signal(&app, *kill);
            assert_eq!(within(move || app.wait().unwrap()).signal(), Some(*kill));
        }
        w.gate.asked();

        // A signal that the app handles doesn't end the wait. But then it can still be killed.
        let mut shell = Command::new("sh");
        shell
            .arg("-c")
            .arg("trap : USR1; read -r line < \"$0\"; echo \"$line\"");
        shell.arg(&file).stdout(Stdio::piped());
        for ends in [false, true] {
            let mut app = shell.spawn().unwrap();
            w.gate.wait_for(1);
            w.gate.asked();
            signal(&app, libc::SIGUSR1);
            let other = w.home.join("Documents/b.txt");
            assert_eq!(errno(within(move || fs::metadata(other))), 0);
            if ends {
                signal(&app, libc::SIGKILL);
                assert_eq!(
                    within(move || app.wait().unwrap()).signal(),
                    Some(libc::SIGKILL)
                );
                continue;
            }
            w.gate.says(May::Read);
            let mut text = String::new();
            app.stdout
                .take()
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            assert_eq!(text.trim(), "about a");
            assert!(within(move || app.wait().unwrap()).success());
            w.gate.thinks();
        }
    });
}

/// `doma-room` ends at some moment, while files are open and a question is, too.
#[test]
fn everything_ends_with_the_room() {
    world("everything_ends_with_the_room", |w| {
        w.gate.allow("~/Documents/a.txt", May::ReadAndChange);
        w.gate.thinks();
        let mut open = both(&w.home.join("Documents/a.txt"));
        let own = both(&w.home.join("own"));
        let waits = start({
            let file = w.home.join("Documents/b.txt");
            move || errno(File::open(file))
        });
        w.gate.wait_for(1);
        rustix::fs::flock(&own, FlockOperation::LockExclusive).unwrap();
        w.stop();
        let error = waits.recv_timeout(DEADLINE).unwrap();
        assert!(
            [libc::EINTR, libc::ENOTCONN, libc::ECONNABORTED].contains(&error),
            "{error}"
        );
        let home = w.home.clone();
        within(move || {
            // The threads are done very soon after that, and the kernel says so.
            while errno(fs::metadata(&home)) != libc::ENOTCONN {
                std::thread::yield_now();
            }
            assert_ne!(errno(open.write_all(b"x")), 0);
            drop(open);
            drop(own);
        });
        assert_eq!(
            fs::read_to_string(w.owner.join("Documents/a.txt")).unwrap(),
            "about a"
        );
        let home = c(&w.home);
        // SAFETY: a whole C string. It is the bind mount from the start of the test.
        assert_eq!(unsafe { libc::umount2(home.as_ptr(), libc::MNT_DETACH) }, 0);
        assert!(names(&w.home).contains(&"Secret".into()));
    });
}

#[test]
fn a_big_folder_has_every_name_once() {
    open_world("a_big_folder_has_every_name_once", |w| {
        for n in 0..3000 {
            fs::write(
                w.owner
                    .join(format!("Pictures/{n:05}-a-rather-long-name.png")),
                "x",
            )
            .unwrap();
        }
        let all = names(&w.home.join("Pictures"));
        assert_eq!(all, names(&w.owner.join("Pictures")));
        let mut size = 0;
        for name in &all {
            let file = fs::symlink_metadata(w.home.join("Pictures").join(name)).unwrap();
            let real = fs::symlink_metadata(w.owner.join("Pictures").join(name)).unwrap();
            assert_eq!((file.ino(), file.mtime()), (real.ino(), real.mtime()));
            size += file.len();
        }
        assert_eq!(size, 3004);
        // Deleting while going through it
        for entry in fs::read_dir(w.home.join("Pictures")).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        assert_eq!(names(&w.owner.join("Pictures")).len(), 0);
    });
}
