//! The worker runs the installed Git and SSH. Only the disposable server
//! and Doma Keys know private material. No request supplies its own identity.
#[path = "../../../../crates/room-net/tests/common/mod.rs"]
mod network;

use super::kernel::{OWNER, expect};
use anyhow::{Context, Result, ensure};
use doma_guard::{Answer, Launch, Who};
use doma_key_programs::keys::Key;
use doma_keys::{Asker, Id, NewEntry, Secret, fake::Fake, field};
use doma_launch_proof::{Identity, group::Group, registered};
use doma_room::managed::Live;
use doma_who::Reader;
use std::{
    ffi::CString,
    fs,
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{
            fs::{MetadataExt, PermissionsExt, chown, symlink},
            net::{UnixDatagram, UnixListener, UnixStream},
        },
    },
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{net::TcpListener, process::Command};

const BIN: &str = "/run/current-system/sw/bin";
const SERVER: &str = "/opt/proof/server";
const RECEIVER: u32 = 65533;

fn caller(process: Arc<OwnedFd>, expected: &Identity) -> Option<Asker> {
    let identity = registered(process.as_fd()).ok()??;
    let chain = Reader::default().of_pidfd(process.as_fd())?;
    if &identity != expected || chain.first().user != OWNER {
        return None;
    }
    let mut who = Who::of(&chain, String::new());
    for program in who.programs.iter_mut().take(2) {
        if matches!(program.name.as_str(), "git" | "ssh") {
            let running = fs::metadata(format!("/proc/{}/exe", program.pid)).ok()?;
            let tool = fs::metadata(Path::new(BIN).join(&program.name)).ok()?;
            program.of_system = running.dev() == tool.dev() && running.ino() == tool.ino();
        }
    }
    if registered(process.as_fd()).ok()?? != identity {
        return None;
    }
    who.launched(Launch::Managed {
        user: chain.first().user,
        group: identity.group,
        app: identity.app,
    });
    Some(Asker::of(who, Some(process)))
}

pub struct Agent {
    keys: Fake,
    who: Identity,
    direct: Arc<AtomicBool>,
    _wrong: UnixListener,
}

impl Agent {
    pub fn start(root: &Path, group: &Group, live: Live) -> Result<(Live, Self)> {
        let path = root.join("doma-keys/ssh");
        fs::create_dir(path.parent().unwrap())?;
        let listener = UnixListener::bind(&path)?;
        let wrong = UnixListener::bind(path.with_file_name("blocked"))?;
        chown(path.with_file_name("blocked"), Some(OWNER), Some(OWNER))?;
        chown(path, Some(OWNER), Some(OWNER))?;
        let live = live.with_ssh_agent(group, listener.try_clone()?)?;
        let who = group.identity().clone();
        let keys = Fake::new();
        let expected = who.clone();
        let direct = Arc::new(AtomicBool::new(false));
        let seen = direct.clone();
        keys.finds_with(move |process| {
            let by = caller(process, &expected)?;
            if let [ssh, parent, ..] = &by.who.programs[..]
                && ssh.name == "ssh"
                && ssh.of_system
                && parent.name != "git"
            {
                seen.store(true, Ordering::Relaxed);
            }
            Some(by)
        });
        keys.looks_with(|_| panic!("An unrestricted configuration lookup was requested."));
        let core = Arc::new(keys.clone());
        std::thread::Builder::new().spawn(move || doma_keys_service::ssh::serve(listener, core))?;
        Ok((
            live,
            Self {
                keys,
                who,
                direct,
                _wrong: wrong,
            },
        ))
    }

    pub async fn exercise(self, line: &tokio::net::UnixDatagram, project: &Path) -> Result<()> {
        let (listener, id) = server(project, &self.keys)?;
        let receiver = Path::new(SERVER).join("test.git");
        git(&receiver, RECEIVER, &["init", "-q", "--bare", "-b", "main"]).await?;
        git(project, OWNER, &["init", "-q", "-b", "main"]).await?;
        let url = format!(
            "ssh://receiver@{listener}{SERVER}/test.git",
            listener = listener.local_addr()?
        );
        git(project, OWNER, &["remote", "add", "origin", &url]).await?;
        git(project, OWNER, &["add", "Cargo.toml", "src/main.rs"]).await?;
        let launch = Launch::Managed {
            user: OWNER,
            app: self.who.app.clone(),
            group: self.who.group,
        };
        line.send(&listener.local_addr()?.port().to_be_bytes())
            .await?;
        tokio::try_join!(accept(&listener), expect(line, b'd'))?;
        ensure!(self.direct.load(Ordering::Relaxed) && self.keys.asked().is_empty());
        ensure!(!receiver.join("refs/heads/main").try_exists()?);
        let mut first = String::new();
        for (i, answer) in [Answer::Once, Answer::No].into_iter().enumerate() {
            git(
                project,
                OWNER,
                &[
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    if i == 0 {
                        "Outside edit"
                    } else {
                        "Refuse this"
                    },
                ],
            )
            .await?;
            let commit = git(project, OWNER, &["rev-parse", "HEAD"]).await?;
            ensure!(commit != first);
            self.keys.will_say(answer);
            line.send(if i == 0 { b"1" } else { b"2" }).await?;
            tokio::try_join!(accept(&listener), expect(line, b'd'))?;
            if i == 0 {
                first = commit;
                ensure!(
                    git(&receiver, RECEIVER, &["show", "main:src/main.rs"]).await?
                        == fs::read_to_string(project.join("src/main.rs"))?
                );
            }
            ensure!(git(&receiver, RECEIVER, &["rev-parse", "refs/heads/main"]).await? == first);
            let asked = self.keys.asked();
            let logged = self.keys.logged();
            ensure!(asked.len() == i + 1 && logged.len() == i + 1);
            let question = &asked[i];
            ensure!(
                question.launch.as_ref() == Some(&launch)
                    && !question.always
                    && !question.seen
                    && question.minutes == 0
                    && question.wants.starts_with("push to ")
                    && Some(&logged[i].by) == launch.by().as_ref()
                    && logged[i].answer == answer
            );
            let secret = self
                .keys
                .value(&id, field::PRIVATE_KEY)
                .context("Missing test key")?;
            let marker = secret
                .reveal()
                .lines()
                .nth(4)
                .context("Missing private key material")?;
            let log = fs::read_to_string(project.join(".git/push.log"))?;
            ensure!(!log.contains(marker) && !format!("{asked:?}{logged:?}").contains(marker));
        }
        println!(
            "Doma Keys signed the selected edit once for the verified group. The refused push left the bare repository unchanged."
        );
        Ok(())
    }
}

async fn git(root: &Path, user: u32, args: &[&str]) -> Result<String> {
    let output = Command::new(format!("{BIN}/git"))
        .args([
            "-c",
            "user.name=Worker",
            "-c",
            "user.email=worker@example.org",
        ])
        .args(args)
        .uid(user)
        .gid(user)
        .env_clear()
        .env("HOME", root)
        .env("PATH", BIN)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(root)
        .kill_on_drop(true)
        .output()
        .await?;
    ensure!(
        output.status.success(),
        "Git fixture {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn server(project: &Path, keys: &Fake) -> Result<(TcpListener, Id)> {
    // Bind to the test internet's private loopback. The app sees a normal
    // routed address through the same NFQUEUE as all its other requests.
    let world = network::World::new()?;
    let listener = world
        .internet
        .run(|| std::net::TcpListener::bind((network::SITE, 0)))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let server = Path::new(SERVER);
    fs::create_dir(server)?;
    fs::set_permissions(server, fs::Permissions::from_mode(0o700))?;
    let host = Key::new("").context("Host key")?;
    fs::write(
        server.join("host"),
        host.file().context("Host key file")?.as_bytes(),
    )?;
    fs::set_permissions(server.join("host"), fs::Permissions::from_mode(0o600))?;
    let key = Key::new("").context("Client key")?;
    fs::write(
        server.join("authorized"),
        format!("restrict {}\n", key.line()),
    )?;
    let id = keys.add(
        NewEntry::ssh_key(
            "Private guest key",
            Secret::new(key.file().context("SSH key")?.as_str()),
        )
        .with(field::PUBLIC_KEY, &key.line()),
    );
    fs::write(
        server.join("config"),
        format!(
            "HostKey {SERVER}/host\nAuthorizedKeysFile {SERVER}/authorized\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nAuthenticationMethods publickey\nDisableForwarding yes\nPermitTTY no\nLogLevel ERROR\nForceCommand {BIN}/git-receive-pack {SERVER}/test.git\n"
        ),
    )?;
    for name in ["host", "authorized", "config", ""] {
        chown(server.join(name), Some(RECEIVER), Some(RECEIVER))?;
    }
    fs::create_dir(server.join("test.git"))?;
    chown(server.join("test.git"), Some(RECEIVER), Some(RECEIVER))?;
    symlink(project, "/opt/proof/client")?;
    let ssh = project.join(".ssh");
    fs::create_dir(&ssh)?;
    fs::write(
        ssh.join("known_hosts"),
        format!("[{}]:{port} {}\n", network::SITE, host.line()),
    )?;
    fs::write(
        ssh.join("config"),
        "BatchMode yes\nStrictHostKeyChecking yes\nConnectTimeout 4\nIdentityFile none\nIPQoS none\nTCPKeepAlive no\n",
    )?;
    Ok((TcpListener::from_std(listener)?, id))
}

// One inetd-style server per connection. No background daemon or port race.
async fn accept(listener: &TcpListener) -> Result<()> {
    let (stream, _) = listener.accept().await?;
    let stream = stream.into_std()?;
    stream.set_nonblocking(false)?;
    let socket = OwnedFd::from(stream);
    let status = Command::new(format!("{BIN}/sshd"))
        .args(["-i", "-e", "-f", &format!("{SERVER}/config")])
        .uid(RECEIVER)
        .gid(RECEIVER)
        .env_clear()
        .env("HOME", SERVER)
        .env("PATH", BIN)
        .stdin(Stdio::from(socket.try_clone()?))
        .stdout(Stdio::from(socket))
        .current_dir(SERVER)
        .kill_on_drop(true)
        .status()
        .await?;
    // In inetd mode sshd can exit nonzero on a normal client disconnect.
    // Git's result, the signed request and the exact remote ref must agree.
    ensure!(
        status.code().is_some(),
        "SSH server terminated by a signal."
    );
    Ok(())
}

pub fn pushes(line: &UnixDatagram) -> Result<()> {
    let socket = std::env::var("SSH_AUTH_SOCK")?;
    let log = Path::new("work/managed_example/.git/push.log");
    let env = [
        format!("HOME={}", std::env::var("HOME")?),
        format!("PATH={BIN}"),
        format!("SSH_AUTH_SOCK={socket}"),
        format!("GIT_EXEC_PATH={BIN}"),
        format!("GIT_SSH={BIN}/ssh"),
        "GIT_SSH_VARIANT=ssh".into(),
        "GIT_CONFIG_NOSYSTEM=1".into(),
        "GIT_TERMINAL_PROMPT=0".into(),
    ]
    .map(CString::new)
    .into_iter()
    .collect::<Result<Vec<_>, _>>()?;
    let mut port = [0; 2];
    ensure!(line.recv(&mut port)? == port.len());
    let port = u16::from_be_bytes(port).to_string();
    let address = format!("receiver@{}", network::SITE);
    let receive = format!("git-receive-pack '{SERVER}/test.git'");
    let args = ["-p", &port, &address, &receive];
    let status = super::worker::tool(
        &format!("{BIN}/ssh"),
        &args,
        &env,
        Some(&fs::File::create(log)?),
    )?;
    ensure!(
        status == 255 && fs::read_to_string(log)?.contains("Permission denied (publickey)"),
        "Direct SSH was not refused."
    );
    line.send(b"d")?;
    for stage in *b"12" {
        let mut byte = [0];
        ensure!(line.recv(&mut byte)? == 1 && byte[0] == stage);
        // This process is in the right group but is not SSH under Git.
        let mut wrong = UnixStream::connect(&socket)?;
        wrong.write_all(&[0, 0, 0, 1, 11])?;
        let mut response = [0; 9];
        wrong.read_exact(&mut response)?;
        ensure!(response == [0, 0, 0, 5, 12, 0, 0, 0, 0]);
        for path in [
            "other/note",
            "/opt/proof/server/host",
            "/dev/urandom",
            "/dev/zero",
        ] {
            ensure!(
                fs::File::open(path)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
            );
        }
        let blocked = Path::new(&socket).with_file_name("blocked");
        ensure!(
            UnixStream::connect(blocked).is_err_and(|e| e.raw_os_error() == Some(libc::EACCES))
        );
        ensure!(UnixStream::pair().is_err() && UnixDatagram::unbound().is_err());
        let output = fs::File::create(log)?;
        let args = [
            "-C",
            "work/managed_example",
            "-c",
            "pack.threads=1",
            "push",
            "origin",
            "main",
        ];
        let status = super::worker::tool(&format!("{BIN}/git"), &args, &env, Some(&output))?;
        let text = fs::read_to_string(log)?;
        ensure!(!text.contains("PRIVATE KEY"));
        ensure!(
            (status == 0) == (stage == b'1'),
            "git push exited {status} on attempt {}",
            char::from(stage)
        );
        line.send(b"d")?;
    }
    Ok(())
}

/// Take the place of the parent for the final wait. The child cannot
/// start its checks until its parent's successful exit has been collected.
pub async fn adopt(
    root: &Path,
    group: &Group,
    exit: &mut tokio::io::unix::AsyncFd<OwnedFd>,
    line: &tokio::net::UnixDatagram,
) -> Result<()> {
    use rustix::process::{
        Pid, WaitId, WaitIdOptions, child_subreaper, set_child_subreaper, waitid,
    };

    expect(line, b'f')
        .await
        .context("Prepare to fork after Git")?;
    let previous = child_subreaper()?;
    set_child_subreaper(Pid::from_raw(1))?;
    line.send(b"f").await?;
    exit.readable().await?.retain_ready();
    set_child_subreaper(previous)?;
    let status = waitid(WaitId::PidFd(exit.get_ref().as_fd()), WaitIdOptions::EXITED)?;
    ensure!(
        status.and_then(|s| s.exit_status()) == Some(0),
        "Push worker failed: {status:?}"
    );
    // No PID from the worker. The same final wait must now see this
    // verified member killed by revocation, not the leader exiting.
    let child = group.member()?;
    // SAFETY: the registration takes ownership of the live member's pidfd.
    *exit = unsafe { tokio::io::unix::AsyncFd::register(child)? };

    // Ordinary access under exactly the same account works. The controls
    // run outside the group, without inheriting any real user's resources.
    let root = root.to_owned();
    std::thread::spawn(move || -> Result<()> {
        use rustix::{
            process::{Gid, Uid},
            thread,
        };
        let (uid, gid) = (Uid::from_raw(OWNER), Gid::from_raw(OWNER));
        thread::set_thread_groups(&[])?;
        thread::set_thread_res_gid(gid, gid, gid)?;
        thread::set_thread_res_uid(uid, uid, uid)?;
        let mut other = fs::File::options()
            .read(true)
            .write(true)
            .open(root.join("home/other/note"))?;
        let mut text = String::new();
        other.read_to_string(&mut text)?;
        ensure!(text == "outside\n");
        super::capture::has_tone(&root.join("server/pipewire-0"))
    })
    .join()
    .unwrap()?;
    ensure!(registered(exit.get_ref().as_fd())?.as_ref() == Some(group.identity()));
    line.send(b"s").await?;
    Ok(())
}
