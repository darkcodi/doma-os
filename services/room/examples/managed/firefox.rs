//! Offline network and identity check. Only the fixture caller is under the
//! managed file policy. Firefox has a separate disposable guest account.
#[path = "../../../../crates/room-net/tests/common/mod.rs"]
mod common;
#[path = "../../src/workflow/sign_in/firefox/issuer.rs"]
mod issuer;
mod receiver;
pub use receiver::{caller, handler};

use super::{
    End, Fixture, Level,
    kernel::{OWNER, QUEUE, expect},
    profile,
    sign_in::Handler,
};
use anyhow::{Context, Result, ensure};
use doma_launch_proof::{
    Identity,
    group::Group,
    launch::{Callback, Verified, clone_in},
    registered,
};
use doma_permissions::{Change, Kind};
use doma_room::managed::Broker;
use doma_room_net::shared::{Queue, Routes};
use issuer::Issuer;
use rustix::process::{
    PidfdFlags, Signal, WaitId, WaitIdOptions, getpid, pidfd_open, pidfd_send_signal, waitid,
};
use std::{
    ffi::CString,
    fs::{self, File},
    io::{self, Read},
    net::TcpListener,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
        unix::fs::{MetadataExt, PermissionsExt, chown},
    },
    path::{Path, PathBuf},
};
use tokio::{io::unix::AsyncFd, net::UnixListener};

const BROWSER: &str = "firefox";
const PROGRAM: &str = "/opt/proof/managed";
const LINK: &str = "claude://auth";
const RETURN: &str = "/run/firefox-return";
pub const USER: u32 = 65533;

pub async fn prove() -> Result<()> {
    let paths = fs::read_to_string("/work/firefox")?;
    let [image, hash, openssl]: [&str; 3] = paths
        .lines()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| anyhow::anyhow!("Missing browser or issuer"))?;
    let browser = Verified::open(BROWSER, Path::new(image), hash).context("Firefox image")?;
    let digest = std::env::var("DOMA_PROOF_SHA256")?;
    let app = format!("proof.{digest}");
    let caller = Verified::open(&app, Path::new(PROGRAM), &digest)?;
    let world = common::World::new()?;
    let root = tempfile::tempdir()?;
    let folder = root.path().to_owned();
    let openssl = PathBuf::from(openssl);
    let issuer = world
        .internet
        .run(move || Issuer::new(&folder, &openssl, common::ip(common::SITE)))?;
    let incoming = UnixListener::bind(RETURN)?;
    chown(RETURN, Some(USER), Some(USER))?;
    fs::set_permissions(RETURN, fs::Permissions::from_mode(0o600))?;
    // Leave the issuer and its key under the original private root.
    let workspace = tempfile::tempdir()?;
    fs::set_permissions(workspace.path(), fs::Permissions::from_mode(0o711))?;
    let home = workspace.path().join("home");
    private(&home, OWNER)?;
    let original = profile::Original::prepare(&home, &app)?;
    let fixture = Fixture::new(workspace.path()).await?;
    fixture.service.change(
        &app,
        &[Change::OpenWith {
            with: BROWSER.into(),
            level: Some(Level::Yes),
        }],
    )?;
    let browser_home = workspace.path().join("browser");
    let browser_profile = prepare(&browser_home, &app, &issuer)?;
    let test = Test {
        image: Path::new(image),
        browser,
        caller,
        app,
        issuer,
        incoming,
        fixture,
        home,
        browser_home,
        browser_profile,
    };
    Queue::bind(QUEUE)
        .await?
        .during(
            |_| async { Err(io::ErrorKind::PermissionDenied.into()) },
            async |routes| {
                let first = test.pair(routes, None).await.context("Firefox app link")?;
                original.check(&test.home, &test.app)?;
                test.pair(routes, Some(first)).await.context("Firefox loopback")?;
                original.check(&test.home, &test.app)?;
                test.check_profile()?;
                println!("Firefox reopened the same disposable profile. The new caller read its first return marker from private XDG data and kept its answers.");
                Ok(())
            },
        )
        .await
}

struct Test<'a> {
    image: &'a Path,
    browser: Verified,
    caller: Verified,
    app: String,
    issuer: Issuer,
    incoming: UnixListener,
    fixture: Fixture,
    home: PathBuf,
    browser_home: PathBuf,
    browser_profile: File,
}

struct Visit {
    caller: u64,
    browser: u64,
    caller_run: String,
    browser_run: String,
}

struct Firefox {
    pid: i32,
    pin: OwnedFd,
}

impl Drop for Firefox {
    fn drop(&mut self) {
        // Also covers a failed exec, cancellation or a failed group kill.
        let _ = pidfd_send_signal(&self.pin, Signal::KILL);
        let _ = rustix::io::retry_on_intr(|| {
            waitid(WaitId::PidFd(self.pin.as_fd()), WaitIdOptions::EXITED)
        });
    }
}

fn private(path: &Path, owner: u32) -> io::Result<()> {
    fs::create_dir(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    chown(path, Some(owner), Some(owner))
}

// The pidfd on both sides of the lookup excludes PID reuse. The launcher
// compares the running image to the actual file held since verification.
fn running(pid: i32, held: BorrowedFd<'_>, who: &Identity, image: &File) -> io::Result<()> {
    let matches = || registered(held).is_ok_and(|id| id.as_ref() == Some(who));
    if matches() {
        let now = fs::metadata(format!("/proc/{pid}/exe"))?;
        let pin = image.metadata()?;
        if (now.dev(), now.ino()) == (pin.dev(), pin.ino()) && matches() {
            return Ok(());
        }
    }
    Err(io::ErrorKind::PermissionDenied.into())
}

fn prepare(home: &Path, app: &str, issuer: &Issuer) -> Result<File> {
    let profile = home.join("profile");
    private(home, USER)?;
    private(&profile, USER)?;
    // Firefox also creates per-user settings next to mimeapps.list.
    // Prepare those directories and the profile as the browser user.
    std::thread::scope(|scope| {
        scope
            .spawn(|| -> Result<()> {
                use rustix::{
                    process::{Gid, Uid},
                    thread,
                };
                let uid = Uid::from_raw(USER);
                let gid = Gid::from_raw(USER);
                thread::set_thread_groups(&[])?;
                thread::set_thread_res_gid(gid, gid, gid)?;
                thread::set_thread_res_uid(uid, uid, uid)?;
                issuer::desktop(home, app, PROGRAM)?;
                issuer.profile(&profile, PROGRAM)
            })
            .join()
            .unwrap()
    })?;
    Ok(File::open(profile)?)
}

impl Test<'_> {
    fn check_profile(&self) -> Result<PathBuf> {
        let profile = self.browser_home.join("profile");
        let held = self.browser_profile.metadata()?;
        let now = fs::symlink_metadata(&profile)?;
        ensure!(
            now.is_dir() && now.uid() == USER && (now.dev(), now.ino()) == (held.dev(), held.ino())
        );
        Ok(profile)
    }

    fn start(&self, group: &Group, page: &str) -> Result<Firefox> {
        let home = &self.browser_home;
        let directory = File::open(home)?;
        let null = File::open("/dev/null")?;
        let image = self.browser.for_app(BROWSER)?.as_raw_fd();
        let name = CString::new(self.image.as_os_str().as_encoded_bytes())?;
        let profile = CString::new(self.check_profile()?.as_os_str().as_encoded_bytes())?;
        let url = CString::new(format!("https://{}/{page}", self.issuer.address))?;
        let env = CString::new(format!("HOME={}", home.display()))?;
        let argv = [
            name.as_ptr(),
            c"--headless".as_ptr(),
            c"--no-remote".as_ptr(),
            c"--profile".as_ptr(),
            profile.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
        ];
        let envp = [env.as_ptr(), std::ptr::null()];
        let (mut reader, writer) = io::pipe()?;
        let status = writer.as_raw_fd();
        ensure!(image >= 3 && status >= 3 && null.as_raw_fd() >= 3);
        // SAFETY: all allocation happens before clone. Use raw per-thread
        // credential syscalls, never libc's multi-threaded setuid wrapper.
        let (pid, pin) = unsafe {
            clone_in(group, || {
                if libc::fchdir(directory.as_raw_fd()) != 0
                    || libc::syscall(libc::SYS_setgroups, 0, std::ptr::null::<u32>()) != 0
                    || libc::syscall(libc::SYS_setresgid, USER, USER, USER) != 0
                    || libc::syscall(libc::SYS_setresuid, USER, USER, USER) != 0
                    || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                    || libc::syscall(
                        libc::SYS_close_range,
                        3u32,
                        u32::MAX,
                        libc::CLOSE_RANGE_CLOEXEC,
                    ) != 0
                    || libc::dup2(null.as_raw_fd(), 0) != 0
                    || libc::signal(libc::SIGPIPE, libc::SIG_DFL) == libc::SIG_ERR
                    || libc::execveat(
                        image,
                        c"".as_ptr(),
                        argv.as_ptr().cast(),
                        envp.as_ptr().cast(),
                        libc::AT_EMPTY_PATH,
                    ) != 0
                {
                    let error = (*libc::__errno_location()).to_ne_bytes();
                    libc::write(status, error.as_ptr().cast(), error.len());
                }
            })?
        };
        let process = Firefox { pid, pin };
        // Exec closes the only remaining writer. Do not inspect /proc or
        // authorize a handoff while the child could still be the launcher.
        drop(writer);
        let mut error = Vec::new();
        reader.read_to_end(&mut error)?;
        if !error.is_empty() {
            let bytes = error
                .try_into()
                .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
            return Err(io::Error::from_raw_os_error(i32::from_ne_bytes(bytes)))
                .context("Start verified Firefox");
        }
        Ok(process)
    }

    async fn pair(&self, routes: &Routes, previous: Option<Visit>) -> Result<Visit> {
        let http = previous.is_some();
        let fixture = &self.fixture;
        let (first, second) = if http {
            (
                fixture.reopen(&self.app).await?,
                fixture.reopen(BROWSER).await?,
            )
        } else {
            (
                fixture.start(&self.app, Level::No).await?,
                fixture.start(BROWSER, Level::Yes).await?,
            )
        };
        ensure!(first.app.open_level(BROWSER) == Level::Yes);
        for kind in Kind::ALL {
            ensure!(first.app.level(kind) == Level::No);
            ensure!(
                second.app.level(kind)
                    == if kind == Kind::Internet {
                        Level::Yes
                    } else {
                        Level::No
                    }
            );
        }
        let a = Group::create(1, &first.app, OWNER)?;
        let b = Group::create(2, &second.app, USER)?;
        let visit = Visit {
            caller: a.identity().group,
            browser: b.identity().group,
            caller_run: first.run.clone(),
            browser_run: second.run.clone(),
        };
        if let Some(old) = &previous {
            ensure!(old.caller != visit.caller && old.browser != visit.browser);
            ensure!(old.caller_run != visit.caller_run && old.browser_run != visit.browser_run);
        }
        let live = fixture.live(a.identity(), first).await?;
        let web = fixture.live(b.identity(), second).await?;
        let slot = Callback::reserve(&a)?;
        let broker = Broker::install(
            a,
            pidfd_open(getpid(), PidfdFlags::empty())?,
            self.home.clone(),
        )?;
        let _app = broker.register_network(&live, routes)?;
        let (_mark, _web) = web.browser_network(&b, routes)?;
        let mut child = None;
        let mut firefox = None;
        let result = live.supervise_sign_in(&web, async |handoff| {
            let number = if http { slot.number() } else { 0 };
            let args = ["--firefox-caller".into(), number.to_string().into(), self.app.as_str().into()];
            let (peer, line) = if http {
                broker.launch_sign_in_xdg(&live, handoff, &self.caller, OWNER, &args, &slot).await?
            } else {
                broker.launch_xdg(&live, &self.caller, OWNER, &args, &[]).await?
            };
            let worker = child.insert(peer);
            let peer = worker.as_fd();
            if let Some(old) = &previous {
                check_marker(&line, old.caller).await?;
            }
            expect(&line, b'r').await?;
            let socket = http.then(|| slot.listener(peer)).transpose()?;
            let redirect = match &socket {
                Some(listener) => format!("http://{}/callback", listener.local_addr()?),
                None => LINK.to_owned(),
            };
            let (start, response) = self.issuer.request(&redirect)?;
            let page = format!("launch-{}", b.identity().group);
            let process = firefox.insert(self.start(&b, &page)?);
            let pid = process.pid;
            let web = process.pin.as_fd();
            // SAFETY: process owns the same pidfd until after deregistration.
            let exit = unsafe { AsyncFd::register(web) }.map_err(|e| e.into_parts().1)?;
            let image = self.browser.for_app(BROWSER)?;
            running(pid, web, handoff.browser, image)?;
            let handler = Handler(self.app.clone(), "x-scheme-handler/claude");
            if http {
                let wrong = TcpListener::bind("127.0.0.1:0")?;
                let error = handoff.open(peer, web, &handler, start.as_str(), Some(&wrong),
                    async |_, _| panic!("delivered a substituted listener")).await.unwrap_err();
                ensure!(error.kind() == io::ErrorKind::PermissionDenied);
            }
            // The command line only has an empty landing URL. Publish the
            // exact authorization redirect after both live pidfds and the
            // caller's Open answer have been checked, never before.
            handoff.open(peer, web, &handler, start.as_str(), socket.as_ref(), async |who, url| {
                running(pid, web, who, image)?;
                fs::write(self.issuer.responses.join(&page),
                    format!("HTTP/1.1 302 Found\r\nLocation: {url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"))
            }).await?;
            tokio::select! {
                ready = exit.readable() => {
                    ready?.retain_ready();
                    let status = waitid(WaitId::PidFd(web), WaitIdOptions::EXITED | WaitIdOptions::NOWAIT)?;
                    anyhow::bail!("Firefox exited before the return: {status:?}");
                }
                result = self.receive(handoff, peer, &line, http, &response) => result?,
            }
            running(pid, web, handoff.browser, image)?;
            ensure!(registered(peer)?.as_ref() == Some(handoff.caller));
            fs::remove_file(self.issuer.responses.join(page))?;
            let request = &start[url::Position::BeforePath..];
            fs::remove_file(self.issuer.responses.join(&request[1..]))?;
            if !http {
                // Save only a fixture marker issued after the exact return.
                line.send(&visit.caller.to_le_bytes()).await?;
                check_marker(&line, visit.caller).await?;
            }
            Ok(())
        }).await;
        for group in [broker.group(), &b] {
            fs::write(group.folder().join("cgroup.kill"), "1")?;
        }
        drop(firefox);
        if let Some(worker) = child {
            waitid(WaitId::PidFd(worker.as_fd()), WaitIdOptions::EXITED)?;
        }
        b.wait_until_empty()?;
        broker.group().wait_until_empty()?;
        broker.finish()?;
        ensure!(result? == End::Finished);
        println!(
            "Verified Firefox returned the exact code and state by {}.",
            if http { "loopback" } else { "app link" }
        );
        Ok(visit)
    }
}

async fn check_marker(line: &tokio::net::UnixDatagram, group: u64) -> Result<()> {
    let mut bytes = [0; 9];
    let n = line.recv(&mut bytes).await?;
    ensure!(
        bytes[..n] == group.to_le_bytes(),
        "Wrong saved return marker"
    );
    Ok(())
}
