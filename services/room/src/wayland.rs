//! The windows of the app, and what it may read of the clipboard. Owned by the worker `desktop`.
//!
//! The app talks to a small proxy of its own, `doma-app-proxy --room`, which stays while the desktop is replaced. It comes to the
//! compositor through a security context, so the compositor knows that this is an app in a room, and which one. The compositor holds
//! back what others have copied, see `compositor/src/protocols/paste.rs`, and asks here if a person seems to want that.

use crate::{Extras, Room};
use anyhow::{Context, Result, bail};
use doma_desktop::{Client, ClientEvent, Refusal, ToCompositor, ToProgram, code};
use doma_permissions::{Gate, Request, Verdict};
use std::{
    io::{BufRead, BufReader},
    os::fd::{AsFd, AsRawFd},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::{io::unix::AsyncFd, sync::mpsc, task::JoinHandle};

/// The name of the socket in the app's `XDG_RUNTIME_DIR`.
const SOCKET: &str = "wayland-0";
/// The pause after a desktop that couldn't be reached, and the longest one after many of them.
const FIRST_PAUSE: Duration = Duration::from_millis(100);
const LONGEST_PAUSE: Duration = Duration::from_secs(30);

/// Lives as long as the room does.
#[derive(Debug)]
pub struct Wayland {
    socket: PathBuf,
    proxy: Child,
    clipboard: JoinHandle<()>,
}

impl Wayland {
    /// Where the socket is outside of the room.
    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

impl Drop for Wayland {
    fn drop(&mut self) {
        self.clipboard.abort();
        // The app has gone by now, so there is nothing that it could still say.
        let _ = self.proxy.kill();
        let _ = self.proxy.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// Before the room is made. Starts the proxy, and adds the socket and `WAYLAND_DISPLAY`.
pub async fn open(room: &Arc<Room>, extras: &mut Extras) -> Result<Wayland> {
    let program = doma_beside::program()?.with_file_name("doma-app-proxy");
    let compositor = compositor(&room.runtime)?;
    // Not in the app's own runtime folder. It could put a link there that leads the X server past the room.
    let socket = room.folder.join(SOCKET);
    let app = room.app.clone();
    let at = socket.clone();
    let started = tokio::task::spawn_blocking(move || start(&program, &at, &compositor, &app));
    let proxy = started.await??;
    extras.read(&socket, room.in_runtime(SOCKET));
    extras.set("WAYLAND_DISPLAY", SOCKET);
    extras.set("XDG_SESSION_TYPE", "wayland");
    Ok(Wayland {
        socket,
        proxy,
        clipboard: tokio::spawn(answer_for_the_clipboard(
            room.runtime.join("doma/desktop.sock"),
            room.app.clone(),
            room.gate.clone(),
        )),
    })
}

/// The compositor's own socket. The usual one for apps belongs to the app proxy of the session, which knows nothing of rooms.
fn compositor(runtime: &Path) -> Result<PathBuf> {
    let direct = runtime.join("doma/wayland-direct");
    if direct.exists() {
        return Ok(direct);
    }
    let name = std::env::var_os("WAYLAND_DISPLAY").filter(|name| !name.is_empty());
    let name = name.context("There is no desktop here, because WAYLAND_DISPLAY isn't set.")?;
    Ok(runtime.join(name))
}

/// Returns once the app can connect.
fn start(program: &Path, socket: &Path, compositor: &Path, app: &str) -> Result<Child> {
    let (ready, tells) = std::io::pipe()?;
    let number = tells.as_raw_fd();
    let mut command = Command::new(program);
    command
        .arg("--listen")
        .arg(socket)
        .arg("--compositor")
        .arg(compositor)
        .args(["--room", app])
        .args(["--ready-fd", &number.to_string()])
        // It ends with this, also if the room ends without a word.
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    let mut proxy = keep_open(&mut command, number)
        .spawn()
        .with_context(|| format!("{} can't be started.", program.display()))?;
    drop((command, tells));
    let mut line = String::new();
    BufReader::new(ready).read_line(&mut line)?;
    let said: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
    if said["pid"].is_u64() {
        return Ok(proxy);
    }
    let _ = proxy.kill();
    let _ = proxy.wait();
    match said["failed"].as_str() {
        Some(why) => bail!("The app has no way to the desktop: {why}"),
        None => bail!("The app has no way to the desktop, because its proxy has stopped."),
    }
}

/// The program that is started has this descriptor, too.
pub(crate) fn keep_open(command: &mut Command, number: i32) -> &mut Command {
    use std::os::unix::process::CommandExt;
    // SAFETY: only a system call runs between the fork and the program, and it touches no memory.
    unsafe {
        command.pre_exec(move || match libc::fcntl(number, libc::F_SETFD, 0) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        })
    }
}

/// The root launcher calls this with the Gate of exactly this verified
/// group. A desktop connection from the app itself cannot register it.
pub async fn managed_clipboard(
    desktop: PathBuf,
    who: &doma_launch_proof::Identity,
    gate: Arc<dyn Gate>,
) {
    answer_for_the_clipboard(desktop, who.clipboard(), gate).await
}

/// Answers the compositor for as long as the room is there. After a desktop comes the next one.
async fn answer_for_the_clipboard(desktop: PathBuf, app: String, gate: Arc<dyn Gate>) {
    let mut failures = 0;
    loop {
        match serve(&desktop, &app, &gate).await {
            Ok(()) => failures = 0,
            Err(error) => {
                if failures == 0 {
                    tracing::warn!("The app gets the clipboard only with keys: {error}");
                }
                let pause = FIRST_PAUSE.saturating_mul(1 << failures.min(10));
                failures += 1;
                tokio::time::sleep(pause.min(LONGEST_PAUSE)).await;
            }
        }
    }
}

/// Returns once this desktop has gone.
async fn serve(desktop: &Path, app: &str, gate: &Arc<dyn Gate>) -> Result<()> {
    let mut client = Client::connect_to(desktop, "room", env!("CARGO_PKG_VERSION"))?;
    client.send(&ToCompositor::GuardClipboard { app: app.into() });
    // The client itself says when something is there, so this only has to wake up.
    let wakes = client.as_fd().try_clone_to_owned()?;
    // SAFETY: the descriptor belongs to the `AsyncFd` alone, and stays open for as long as that exists.
    let wakes = unsafe { AsyncFd::register(wakes) }?;
    let (decided, mut answers) = mpsc::unbounded_channel::<(u64, bool)>();
    loop {
        tokio::select! {
            ready = wakes.readable() => {
                // Before reading, or something that comes meanwhile is missed.
                ready?.clear_ready();
                for event in client.dispatch() {
                    match event {
                        ClientEvent::Line(ToProgram::WantsClipboard { request, by_hand }) => {
                            let (gate, decided) = (gate.clone(), decided.clone());
                            tokio::spawn(async move {
                                let yes = may_read(&*gate, by_hand).await;
                                let _ = decided.send((request, yes));
                            });
                        }
                        ClientEvent::Line(line) => {
                            if let Some(request) = line.request() {
                                let no = Refusal::new(code::UNSUPPORTED, "A room can't do that.");
                                client.answer(request, Err::<(), _>(no));
                            }
                        }
                        ClientEvent::Gone => return Ok(()),
                    }
                }
            }
            Some((request, yes)) = answers.recv() => {
                let no = Refusal::new(code::DENIED, "The app may not read the clipboard.");
                client.answer(request, yes.then_some(()).ok_or(no));
            }
        }
    }
}

/// Without a click or a key before, nobody is asked: then the app is only curious.
async fn may_read(gate: &dyn Gate, by_hand: bool) -> bool {
    let verdict = match by_hand {
        true => gate.may(Request::Clipboard).await,
        false => gate.look(&Request::Clipboard),
    };
    verdict == Verdict::Yes
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_desktop::{Server, ServerEvent};
    use doma_permissions::Asking;
    use std::os::unix::net::UnixListener;
    use tokio::sync::Mutex;

    /// The owner takes a while to answer.
    struct Owner(Arc<Mutex<mpsc::UnboundedReceiver<Verdict>>>);

    impl Gate for Owner {
        fn look(&self, _: &Request) -> Verdict {
            Verdict::Ask
        }
        fn ask(&self, request: Request) -> Asking {
            assert_eq!(request, Request::Clipboard);
            let owner = self.0.clone();
            Box::pin(async move { owner.lock().await.recv().await.unwrap() })
        }
    }

    #[tokio::test]
    async fn the_owner_is_asked_only_after_a_click_and_every_desktop_gets_an_answer() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("desktop.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (says, hears) = mpsc::unbounded_channel();
        let gate: Arc<dyn Gate> = Arc::new(Owner(Arc::new(Mutex::new(hears))));
        let room = tokio::spawn(answer_for_the_clipboard(path, "blender".into(), gate));
        for _desktop in 0..2 {
            let taken = listener.try_clone().unwrap();
            let accept = tokio::task::spawn_blocking(move || taken.accept().unwrap().0);
            let mut server = Server::new().unwrap();
            let program = server.add(accept.await.unwrap()).unwrap();
            let wakes = server.as_fd().try_clone_to_owned().unwrap();
            // SAFETY: the descriptor belongs to it alone.
            let wakes = unsafe { AsyncFd::register(wakes) }.unwrap();
            let mut lines = Vec::new();
            let mut asked = false;
            let mut by_hand = 0;
            let mut answers = Vec::new();
            while answers.len() < 2 {
                let next = tokio::time::timeout(Duration::from_secs(30), wakes.readable());
                next.await
                    .expect("the room is silent")
                    .unwrap()
                    .clear_ready();
                for event in server.dispatch() {
                    match event {
                        ServerEvent::Line(_, ToCompositor::Done(done)) => {
                            answers.push((done.request, done.ok));
                        }
                        ServerEvent::Line(_, line) => lines.push(line),
                        ServerEvent::Gone(_) => panic!("the room has gone"),
                    }
                }
                let guards = ToCompositor::GuardClipboard {
                    app: "blender".into(),
                };
                if !asked && lines.contains(&guards) {
                    asked = true;
                    let wants =
                        |by_hand| move |request| ToProgram::WantsClipboard { request, by_hand };
                    by_hand = server.ask(program, wants(true));
                    server.ask(program, wants(false));
                }
                // The other question has its answer before this one.
                if answers.len() == 1 {
                    assert_eq!(answers[0], (by_hand + 1, false));
                    says.send(Verdict::Yes).unwrap();
                }
            }
            assert_eq!(answers[1], (by_hand, true));
        }
        room.abort();
    }
}
