//! One process per window.
//!
//! `doma-portal dialog` reads one [`Request`] as a line of JSON, shows it, and writes one [`Answer`] as a line of JSON.
//! Whoever asked can end the process at any time, which closes the window.
//!
//! **An answer opens protected files,** so it has to come from the owner. The window is the very program that asks, it opens only on the desktop of
//! the session, which the toolkit makes sure of, and it answers over a pair of sockets that nobody else can write to.

use super::{Answer, Request};
use std::io::{self, BufRead, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Semaphore;

/// The first argument that makes this program show a window.
pub const DIALOG: &str = "dialog";
/// Windows at the same time. An app that asks again and again fills no screen with them.
const AT_ONCE: usize = 8;
/// No question and no answer is longer.
const LONGEST: u64 = 16 * 1024 * 1024;

static OPEN: Semaphore = Semaphore::const_new(AT_ONCE);

/// Shows a window and waits for the owner. **Drop the future to close the window**, for example when the app takes its
/// question back.
///
/// A window that crashed counts as an error and never as an answer. The text is for the log.
pub async fn ask(request: &Request) -> Result<Answer, String> {
    let lost = |error: io::Error| format!("This program can't find itself: {error}");
    let program = std::env::current_exe().map_err(lost)?;
    let called = doma_beside::program().map_err(lost)?;
    ask_with(window(&program, &called, &crate::screen::socket()), request).await
}

/// This program once more, for one window. `called` only tells it which build it belongs to: what is there can be something else by now.
///
/// The bus gives every program the socket for third-party apps. A window that came through that one would be a stranger's:
/// tests, agents and screen readers would learn nothing about its controls.
fn window(program: &Path, called: &Path, socket: &Path) -> Command {
    let mut command = Command::new(program);
    command.arg0(called).arg(DIALOG);
    if socket.exists() {
        command.env("WAYLAND_DISPLAY", socket);
    }
    command
}

async fn ask_with(mut command: Command, request: &Request) -> Result<Answer, String> {
    let _place = OPEN
        .try_acquire()
        .map_err(|_| "There are too many open questions already".to_string())?;
    let mut line = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    line.push(b'\n');
    let failed = |error: io::Error| format!("The window didn't start: {error}");
    // Sockets and no pipes, because nobody else can open one of these.
    let (own, other) = UnixStream::pair().map_err(failed)?;
    own.set_nonblocking(true).map_err(failed)?;
    let mut own = tokio::net::UnixStream::from_std(own).map_err(failed)?;
    let other = OwnedFd::from(other);
    let mut window = command
        .stdin(other.try_clone().map_err(failed)?)
        .stdout(other)
        .kill_on_drop(true)
        .spawn()
        .map_err(failed)?;
    // It has the other end as well, and only the window may keep that.
    drop(command);
    // A window that ends before it has read everything says so with its missing answer.
    let _ = own.write_all(&line).await;
    let _ = own.shutdown().await;
    let mut answer = Vec::new();
    own.take(LONGEST)
        .read_to_end(&mut answer)
        .await
        .map_err(|error| error.to_string())?;
    let ended = window.wait().await.map_err(|error| error.to_string())?;
    let answer = answer
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    serde_json::from_slice(answer)
        .map_err(|_| format!("The window ended without an answer ({ended})"))
}

/// In the window's own process: what to ask.
pub fn read_request(from: impl Read) -> Result<Request, String> {
    let mut line = String::new();
    std::io::BufReader::new(from.take(LONGEST))
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    serde_json::from_str(&line)
        .map_err(|error| format!("That isn't a question for the owner: {error}"))
}

/// In the window's own process: what the owner decided.
pub fn write_answer(mut to: impl Write, answer: &Answer) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(answer)?;
    line.push(b'\n');
    to.write_all(&line)?;
    to.flush()
}

#[cfg(test)]
mod tests {
    use super::super::{Asking, ShareRequest};
    use super::*;
    use std::time::{Duration, Instant};

    fn request() -> Request {
        Request::Share(ShareRequest {
            picture: false,
            asking: Asking::default(),
            screens: true,
            windows: false,
            multiple: false,
            remember: false,
            always: false,
        })
    }

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_window_uses_the_socket_for_the_parts_of_the_desktop() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("wayland-shell");
        let given = |command: Command| {
            let mut all = command.as_std().get_envs();
            let found = all.find(|(name, _)| *name == "WAYLAND_DISPLAY");
            found.and_then(|(_, value)| value.map(ToOwned::to_owned))
        };
        let program = Path::new("doma-portal");
        // Without a desktop of Doma around it, it goes where everybody goes.
        assert_eq!(given(window(program, program, &socket)), None);
        std::fs::write(&socket, "").unwrap();
        let command = window(program, program, &socket);
        assert_eq!(given(command), Some(socket.into_os_string()));
    }

    #[tokio::test]
    async fn an_answer_comes_back() {
        // Repeats the question first, so this also shows that it arrived.
        let script = r#"read q; case "$q" in *'"dialog":"share"'*) echo '{"answer":"no"}';; esac"#;
        assert_eq!(ask_with(shell(script), &request()).await, Ok(Answer::No));
    }

    #[tokio::test]
    async fn a_window_that_crashes_is_an_error_and_no_answer() {
        for script in [
            "exit 3",
            "echo nonsense",
            "kill -9 $$",
            "head -c 40000000 /dev/zero",
        ] {
            let answer = ask_with(shell(script), &request()).await;
            assert!(answer.is_err(), "{script}: {answer:?}");
        }
    }

    #[tokio::test]
    async fn taking_the_question_back_ends_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pid");
        let script = format!(
            "echo $$ > {0}.new; mv {0}.new {0}; exec sleep 600",
            file.display()
        );
        let deadline = Instant::now() + Duration::from_secs(20);
        let asking = tokio::spawn(async move { ask_with(shell(&script), &request()).await });
        let pid = loop {
            if let Ok(pid) = std::fs::read_to_string(&file) {
                break pid.trim().to_string();
            }
            assert!(Instant::now() < deadline);
            tokio::task::yield_now().await;
        };
        asking.abort();
        let _ = asking.await;
        // Gone, or dead and only waiting to be collected.
        loop {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            if stat.is_empty() || stat.contains(") Z ") {
                break;
            }
            assert!(Instant::now() < deadline, "{stat}");
            tokio::task::yield_now().await;
        }
    }

    #[test]
    fn questions_and_answers_survive_the_way_through_json() {
        let mut bytes = serde_json::to_vec(&request()).unwrap();
        bytes.push(b'\n');
        assert_eq!(read_request(bytes.as_slice()), Ok(request()));
        assert!(read_request(&b"{}\n"[..]).is_err());
        let answer = Answer::Files {
            files: vec!["/a b/\u{e9}".into()],
            filter: Some(1),
            choices: vec![],
        };
        let mut line = Vec::new();
        write_answer(&mut line, &answer).unwrap();
        assert_eq!(serde_json::from_slice::<Answer>(&line).unwrap(), answer);
    }
}
