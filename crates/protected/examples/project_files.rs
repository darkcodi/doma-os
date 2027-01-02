//! Privileged proof in a disposable test machine only. See docs/PROOF_FILES.md.

#[path = "project_files/display.rs"]
mod display;

use doma_permissions::{Asking, Gate, Request, Verdict};
use doma_protected::projects::{Access, Listener, Projects, ReadFolder};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, chown, symlink};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::time::timeout;

const OWNER: u32 = 1000;

struct Answer(Verdict);

impl Gate for Answer {
    fn look(&self, _: &Request) -> Verdict {
        self.0
    }
    fn ask(&self, _: Request) -> Asking {
        panic!("the listener must send the deadline")
    }
    fn ask_until(&self, _: Request, _: std::time::Instant) -> Asking {
        Box::pin(std::future::pending())
    }
    fn closed_inside(&self, _: &str) -> Option<bool> {
        Some(false)
    }
}

fn refused<T>(result: io::Result<T>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        _ => Err(io::Error::other("expected an access error")),
    }
}

// The subject starts only after joining its protected group and dropping all
// privileges and inherited descriptors except the private test connection.
fn subject() -> io::Result<()> {
    if fs::read("read/note")? != b"read" {
        return Err(io::Error::other("read"));
    }
    refused(fs::write("read/note", "changed"))?;
    refused(fs::write("read/new", "changed"))?;
    refused(fs::read_dir("other"))?;
    refused(fs::read("other/private"))?;
    refused(fs::read("work/symlink"))?;
    refused(fs::read("work/alias"))?;
    refused(fs::hard_link("other/private", "work/new"))?;
    refused(symlink("other/private", "work/new"))?;
    refused(fs::create_dir("other/new"))?;
    refused(fs::write("other/new", "changed"))?;
    refused(fs::remove_file("other/private"))?;
    refused(fs::rename("work/note", "other/private"))?;
    refused(fs::rename("other/private", "work/note"))?;
    refused(File::open("/dev/null"))?;
    fs::write("work/note", "edited")?;
    fs::write("work/saving", "saved")?;
    fs::rename("work/saving", "work/note")?;
    if fs::read("work/note")? != b"saved" {
        return Err(io::Error::other("atomic save"));
    }
    fs::create_dir("work/new")?;
    fs::write("work/new/file", "data")?;
    fs::remove_file("work/new/file")?;
    fs::remove_dir("work/new")?;
    // One call only, without an EACCES retry. An approval must not carry
    // across to the following open of the same file.
    if fs::read("ask/note")? != b"ask" {
        return Err(io::Error::other("approved open"));
    }
    refused(fs::read("ask/note"))?;
    refused(fs::read("ask/note"))?;
    refused(fs::read("lost/note"))?;
    refused(fs::read("lost/note"))
}

struct Child(libc::pid_t);

impl Drop for Child {
    fn drop(&mut self) {
        // SAFETY: Until reaped, our own child keeps this PID.
        unsafe {
            libc::kill(self.0, libc::SIGKILL);
            libc::waitpid(self.0, std::ptr::null_mut(), 0);
        }
    }
}

fn start(
    group: &Path,
    home: &Path,
    socket: UnixStream,
    check: impl FnOnce(&UnixStream) -> io::Result<()>,
) -> io::Result<Child> {
    // SAFETY: This standalone proof is single threaded, including the runtime.
    // No forked code resumes the runtime or runs the parent's destructors.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        let child = || -> io::Result<()> {
            std::env::set_current_dir(home)?;
            fs::write(group.join("cgroup.procs"), "0")?;
            // SAFETY: Only this child gives up its descriptors and credentials.
            unsafe {
                if libc::dup2(socket.as_raw_fd(), 0) != 0
                    || libc::syscall(libc::SYS_close_range, 1u32, u32::MAX, 0u32) != 0
                    || libc::setgroups(0, std::ptr::null()) != 0
                    || libc::setgid(OWNER) != 0
                    || libc::setuid(OWNER) != 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            // SAFETY: dup2 gave this child its own socket at descriptor zero.
            check(&unsafe { UnixStream::from_raw_fd(0) })
        };
        // SAFETY: Terminate only the subject, without running any destructors.
        unsafe { libc::_exit(i32::from(child().is_err())) };
    }
    Ok(Child(pid))
}

async fn wait(child: Child) -> io::Result<()> {
    let pid = child.0;
    let pidfd = pidfd_open(Pid::from_raw(pid).unwrap(), PidfdFlags::NONBLOCK)?;
    // SAFETY: AsyncFd owns this descriptor for its full lifetime.
    let exit = unsafe { AsyncFd::register(pidfd)? };
    exit.readable().await?.retain_ready();
    let mut status = 0;
    // SAFETY: The process is ours and status is writable.
    if unsafe { libc::waitpid(pid, &mut status, 0) } != pid {
        return Err(io::Error::last_os_error());
    }
    std::mem::forget(child);
    if status != 0 {
        return Err(io::Error::other("the file proof failed"));
    }
    Ok(())
}

async fn run(policy: &mut Projects, group: &Path, home: &Path) -> io::Result<()> {
    let yes = Answer(Verdict::Yes);
    policy.pick(&yes, home, &home.join("work"), Access::Change)?;
    policy.pick(&yes, home, &home.join("read"), Access::Read)?;
    let ask_folder = ReadFolder::open(home, &home.join("ask"), OWNER)?;
    let ask = Listener::watch(policy, &ask_folder)?;
    let lost_folder = ReadFolder::open(home, &home.join("lost"), OWNER)?;
    let lost = Listener::watch(policy, &lost_folder)?;
    let child = display::without(group, home)?;
    let patience = Duration::from_millis(100);
    ask.next().await?.answer(&yes, patience).await?;
    ask.next()
        .await?
        .answer(&Answer(Verdict::No), patience)
        .await?;
    ask.next()
        .await?
        .answer(&Answer(Verdict::Ask), patience)
        .await?;
    lost.ready().await?;
    drop(lost); // Close the listener with the kernel still waiting on its first event.
    wait(child).await?;
    display::with(policy, group, home).await?;
    if fs::read(home.join("other/private"))? != b"private"
        || fs::read(home.join("read/note"))? != b"read"
        || fs::read(home.join("work/note"))? != b"saved"
    {
        return Err(io::Error::other("unexpected contents after the proof"));
    }
    Ok(())
}

fn setup(home: &Path) -> io::Result<()> {
    for folder in ["work", "read", "ask", "lost", "other"] {
        let dir = home.join(folder);
        fs::create_dir(&dir)?;
        let file = dir.join("note");
        fs::write(&file, folder)?;
        chown(&file, Some(OWNER), None)?;
        chown(&dir, Some(OWNER), None)?;
    }
    let secret = home.join("other/private");
    fs::write(&secret, "private")?;
    chown(&secret, Some(OWNER), None)?;
    symlink("../other/private", home.join("work/symlink"))?;
    fs::hard_link(home.join("other/note"), home.join("work/alias"))?;
    chown(home, Some(OWNER), None)
}

fn main() -> io::Result<()> {
    if std::env::var_os("DOMA_TEST_VM").is_none() || !rustix::process::geteuid().is_root() {
        return Err(io::Error::other(
            "runs only in a disposable Doma test machine as root",
        ));
    }
    let id = format!("doma-file-proof-{}", std::process::id());
    let home = Path::new("/tmp").join(&id);
    let group = Path::new("/sys/fs/cgroup").join(&id);
    fs::create_dir(&group)?;
    let proof = || -> io::Result<()> {
        fs::create_dir(&home)?;
        let check = || -> io::Result<()> {
            setup(&home)?;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let mut policy = Projects::start(fs::metadata(&group)?.ino())?;
            let result = runtime.block_on(async {
                timeout(Duration::from_secs(10), run(&mut policy, &group, &home)).await
            });
            policy.finish(&group)?;
            result?
        };
        let result = check();
        fs::remove_dir_all(&home)?;
        result
    };
    let result = proof();
    fs::remove_dir(&group)?;
    result
}
