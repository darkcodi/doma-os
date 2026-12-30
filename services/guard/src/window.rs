//! Shows a question on the owner's desktop, and brings the answer back.

use doma_guard::{Answer, Shown};
use doma_who::{End, Reader};
use rustix::fd::{AsRawFd, OwnedFd};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::net::sockopt::socket_peercred;
use serde::Deserialize;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

/// Where the window can write. Nobody needs what it remembers.
const STATE: &str = "/run/doma-question";

/// How the window gets onto the desktop.
#[derive(Debug, Clone)]
pub enum Desktop {
    /// The owner's session: its private socket, and the user and group that the window runs as.
    Session {
        socket: PathBuf,
        user: u32,
        group: u32,
    },
    /// As this service, with what is in its environment. For tests and virtual screens, where nobody is root.
    Own,
}

#[derive(Debug, Clone)]
pub struct Window {
    pub program: PathBuf,
    pub desktop: Desktop,
}

/// What the window prints.
#[derive(Deserialize)]
struct Said {
    answer: Answer,
}

impl Window {
    /// `kind` is `root` or `key`. The window closes as soon as nobody waits for this any more.
    pub async fn ask(&self, reader: &Reader, kind: &str, shown: &Shown) -> Result<Answer, String> {
        let text = serde_json::to_vec(shown).map_err(|error| error.to_string())?;
        let mut command = Command::new(&self.program);
        command
            .arg(kind)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        // Until the program has it.
        let mut _connection = None;
        if let Desktop::Session {
            socket,
            user,
            group,
        } = &self.desktop
        {
            let connection = connect(reader, socket)?;
            let number = connection.as_raw_fd();
            // The groups of root stay behind as well.
            command
                .env_clear()
                .env("WAYLAND_SOCKET", number.to_string())
                .env("HOME", "/var/empty")
                .env("DOMA_STATE", STATE)
                // It has no other connection to the desktop, because programs of the owner can say things there, too.
                .env("DOMA_FOREIGN", "1")
                .current_dir("/")
                .uid(*user)
                .gid(*group);
            // SAFETY: between the fork and the start of the program, this only calls the kernel.
            unsafe {
                command.pre_exec(move || {
                    let connection = std::os::fd::BorrowedFd::borrow_raw(number);
                    fcntl_setfd(connection, FdFlags::empty())?;
                    Ok(())
                });
            }
            _connection = Some(connection);
        }
        let said =
            |error: std::io::Error| format!("{} can't be started: {error}", self.program.display());
        let mut child = command.spawn().map_err(said)?;
        if let Some(mut question) = child.stdin.take() {
            // Dropping it is the end of the question.
            question.write_all(&text).await.map_err(said)?;
        }
        let mut line = String::new();
        if let Some(answer) = child.stdout.take() {
            let mut answer = BufReader::new(answer);
            answer.read_line(&mut line).await.map_err(said)?;
        }
        if line.is_empty() {
            let end = child.wait().await.map_err(said)?;
            return Err(format!("the window ended without an answer: {end}"));
        }
        let said: Said = serde_json::from_str(&line).map_err(|error| error.to_string())?;
        // It has said all it has to say.
        let _ = child.start_kill();
        let _ = child.wait().await;
        Ok(said.answer)
    }
}

/// Opens the private socket of the desktop, and makes sure that it is the owner's real one. The owner's programs can put a socket of
/// their own in its place, with a desktop behind it that clicks by itself.
fn connect(reader: &Reader, socket: &PathBuf) -> Result<OwnedFd, String> {
    let nobody = |error: std::io::Error| format!("nobody is signed in: {error}");
    let connection = UnixStream::connect(socket).map_err(nobody)?;
    // Whoever has made the socket. The compositor gets it from there.
    let peer = socket_peercred(&connection).map_err(|error| error.to_string())?;
    let chain = reader.of_pid(peer.pid.as_raw_nonzero().get());
    let is_real = chain.is_some_and(|chain| {
        chain.end == End::Desktop
            && chain.programs.len() == 1
            && chain.first().name == "doma-session-manager"
    });
    if !is_real {
        return Err(format!(
            "another program than Doma's session manager listens on {}",
            socket.display()
        ));
    }
    Ok(connection.into())
}
