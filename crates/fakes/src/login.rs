//! greetd without PAM: its protocol, one user and one password, both `amber`.
//!
//! A message is its length as 32 bits in the byte order of the computer, then JSON. The names are greetd's, with
//! underscores. What is being signed in belongs to the service and not to a connection, so a greeter that starts again finds
//! the attempt of the one before.

use crate::calls::Calls;
use crate::screen::Screen;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::cell::RefCell;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{SignalKind, signal};

const USER: &str = "amber";
const PASSWORD: &str = "amber";
/// No message is anywhere near this long.
const LONGEST: u32 = 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    CreateSession {
        username: String,
    },
    PostAuthMessageResponse {
        #[serde(default)]
        response: Option<String>,
    },
    StartSession {
        cmd: Vec<String>,
        #[serde(default)]
        env: Vec<String>,
    },
    CancelSession,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Answer {
    Success,
    Error {
        error_type: &'static str,
        description: &'static str,
    },
    AuthMessage {
        auth_message_type: &'static str,
        auth_message: &'static str,
    },
}

/// How far somebody got with signing in.
#[derive(Debug, Default, PartialEq)]
enum Attempt {
    #[default]
    None,
    Asked {
        username: String,
    },
    /// The password was wrong. greetd wants to hear `cancel_session` before the next attempt.
    Failed,
    Granted,
}

/// What greetd would start once the greeter has ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Session {
    cmd: Vec<String>,
    env: Vec<String>,
}

#[derive(Default)]
struct Login {
    attempt: Attempt,
    session: Option<Session>,
}

impl Login {
    fn answer(&mut self, request: Request) -> Answer {
        let error = |description| Answer::Error {
            error_type: "error",
            description,
        };
        match request {
            Request::CancelSession => {
                *self = Login::default();
                Answer::Success
            }
            Request::CreateSession { username } => {
                if self.attempt != Attempt::None || self.session.is_some() {
                    return error("a session is already being configured");
                }
                self.attempt = Attempt::Asked { username };
                Answer::AuthMessage {
                    auth_message_type: "secret",
                    auth_message: "Password: ",
                }
            }
            Request::PostAuthMessageResponse { response } => match &self.attempt {
                // A user that doesn't exist looks the same as a wrong password.
                Attempt::Asked { username } => {
                    if username == USER && response.as_deref() == Some(PASSWORD) {
                        self.attempt = Attempt::Granted;
                        return Answer::Success;
                    }
                    self.attempt = Attempt::Failed;
                    Answer::Error {
                        error_type: "auth_error",
                        description: "pam_authenticate: AUTH_ERR",
                    }
                }
                _ => error("no session is being configured"),
            },
            Request::StartSession { cmd, env } => {
                if self.attempt != Attempt::Granted {
                    return error("session is not ready");
                }
                self.attempt = Attempt::None;
                self.session = Some(Session { cmd, env });
                Answer::Success
            }
        }
    }
}

/// Serves until it is stopped, or, with a program, until that has ended. As greetd, it tells the program where the socket
/// is. The session that somebody has signed in to isn't started, but written to standard output.
pub async fn run(screen: &Screen, program: &[OsString]) -> Result<ExitCode, String> {
    let socket = match std::env::var_os("GREETD_SOCK").filter(|path| !path.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => return Err("GREETD_SOCK isn't set. It has to say where the socket goes.".into()),
    };
    let listener = listen(&socket)
        .await
        .map_err(|e| format!("{} can't be opened: {e}.", socket.display()))?;
    let socket = Socket(socket);
    let login = Rc::new(RefCell::new(Login::default()));
    let calls = Rc::new(Calls::new("login", &screen.state));
    let mut terminate = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
    let mut greeter = match program.split_first() {
        Some((name, arguments)) => Some(
            tokio::process::Command::new(name)
                .args(arguments)
                .env("GREETD_SOCK", &socket.0)
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("{} can't be started: {e}.", name.display()))?,
        ),
        None => None,
    };
    let serve = async {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let (login, calls) = (login.clone(), calls.clone());
                    tokio::task::spawn_local(async move {
                        // The greeter has hung up, or said something that greetd would hang up for.
                        let _ = talk(stream, &login, &calls).await;
                    });
                }
                Err(e) => return format!("Nobody can sign in any more: {e}."),
            }
        }
    };
    let ended = async {
        match &mut greeter {
            Some(greeter) => greeter.wait().await,
            None => std::future::pending().await,
        }
    };
    let ended = tokio::select! {
        why = serve => return Err(why),
        _ = terminate.recv() => return Ok(ExitCode::SUCCESS),
        _ = interrupt.recv() => return Ok(ExitCode::SUCCESS),
        ended = ended => ended.map_err(|e| e.to_string())?,
    };
    if !ended.success() {
        return Err(format!("The greeter has failed: {ended}."));
    }
    if let Some(session) = &login.borrow().session {
        println!("{}", json!(session));
    }
    Ok(ExitCode::SUCCESS)
}

/// Takes the place of a socket that nobody listens on any more, and of nothing else.
async fn listen(path: &Path) -> io::Result<UnixListener> {
    if std::fs::symlink_metadata(path).is_ok_and(|found| found.file_type().is_socket())
        && UnixStream::connect(path)
            .await
            .is_err_and(|e| e.kind() == ErrorKind::ConnectionRefused)
    {
        std::fs::remove_file(path)?;
    }
    UnixListener::bind(path)
}

/// Goes away with the program.
struct Socket(PathBuf);

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn talk(mut stream: UnixStream, login: &RefCell<Login>, calls: &Calls) -> io::Result<()> {
    loop {
        let mut length = [0; 4];
        stream.read_exact(&mut length).await?;
        let length = u32::from_ne_bytes(length);
        if length > LONGEST {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut message = vec![0; length as usize];
        stream.read_exact(&mut message).await?;
        let request: Request = serde_json::from_slice(&message)?;
        // Without the password. Nothing that is typed there gets written down, not even in a test.
        let (call, arguments) = match &request {
            Request::CreateSession { username } => ("create_session", json!([username])),
            Request::PostAuthMessageResponse { .. } => ("post_auth_message_response", json!([])),
            Request::StartSession { cmd, env } => ("start_session", json!([cmd, env])),
            Request::CancelSession => ("cancel_session", json!([])),
        };
        let answer = login.borrow_mut().answer(request);
        let answer = match calls.note(call, arguments, Ok(answer)) {
            Ok(answer) => serde_json::to_vec(&answer)?,
            Err(_) => return Ok(()),
        };
        let mut reply = Vec::with_capacity(4 + answer.len());
        reply.extend((answer.len() as u32).to_ne_bytes());
        reply.extend(answer);
        stream.write_all(&reply).await?;
    }
}
