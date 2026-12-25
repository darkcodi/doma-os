//! Talks to greetd, the login service, in greetd's own protocol.
//!
//! The socket is in `GREETD_SOCK`. A message is its length as 32 bits in the byte order of the computer, then JSON. Each
//! request gets one answer. The names in the messages are greetd's, with underscores.
//!
//! Every call here waits for its answer, and PAM takes its time. So they belong on a thread beside the interface.
//! [`Greetd::stop`] may be called from another thread and ends the wait.

use doma_lock::secret::Secret;
use doma_lock::talk::Say;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use zeroize::Zeroize;

/// No answer of greetd is anywhere near this long.
const LONGEST: u32 = 1024 * 1024;
/// So many messages without a question in between are a mistake.
const MOST_MESSAGES: usize = 100;
/// Starting the session is quick: greetd only takes note of it.
const START_WITHIN: Duration = Duration::from_secs(30);

const SILENT: &str = "The sign-in service doesn't answer. Try again, or restart the computer.";

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request<'a> {
    CreateSession {
        username: &'a str,
    },
    PostAuthMessageResponse {
        #[serde(skip_serializing_if = "Option::is_none")]
        response: Option<&'a str>,
    },
    StartSession {
        cmd: &'a [String],
        env: &'a [String],
    },
    CancelSession,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Response {
    Success,
    Error {
        error_type: ErrorType,
        #[serde(default)]
        description: String,
    },
    AuthMessage {
        auth_message_type: MessageType,
        #[serde(default)]
        auth_message: String,
    },
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum ErrorType {
    AuthError,
    #[serde(other)]
    Error,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum MessageType {
    Visible,
    Secret,
    Info,
    Error,
}

/// The login service.
#[derive(Debug)]
pub struct Greetd {
    path: Option<PathBuf>,
    /// The connection of the present attempt. Whoever waits for an answer holds the lock.
    line: Mutex<Option<UnixStream>>,
    /// The same connection, to cut it off while somebody waits.
    cut: Mutex<Option<UnixStream>>,
}

impl Greetd {
    pub fn new(path: Option<PathBuf>) -> Greetd {
        Greetd {
            path,
            line: Mutex::default(),
            cut: Mutex::default(),
        }
    }

    pub fn here() -> Greetd {
        Greetd::new(std::env::var_os("GREETD_SOCK").map(PathBuf::from))
    }

    /// Begins to sign in `account`. Returns the first question or the verdict. Messages on the way go to `tell`.
    pub fn begin(&self, account: &str, tell: &dyn Fn(Say)) -> Say {
        let mut line = lock(&self.line);
        // A new connection for each attempt, so that nothing is left of the one before.
        *line = None;
        let answer = self.connect().and_then(|stream| {
            let stream = line.insert(stream);
            // greetd remembers a half-finished attempt, also of a greeter that crashed, and refuses a second one.
            exchange(stream, &Request::CancelSession)?;
            let answer = exchange(stream, &Request::CreateSession { username: account })?;
            follow(stream, answer, tell)
        });
        verdict(&mut line, answer)
    }

    /// Hands over what the last question asked for.
    pub fn answer(&self, secret: &Secret, tell: &dyn Fn(Say)) -> Say {
        let mut line = lock(&self.line);
        let Some(stream) = &mut *line else {
            return silent();
        };
        let request = Request::PostAuthMessageResponse {
            response: Some(secret.expose()),
        };
        let answer = exchange(stream, &request).and_then(|answer| follow(stream, answer, tell));
        verdict(&mut line, answer)
    }

    /// Has the session started, once the greeter has ended.
    pub fn start(&self, command: &[String], environment: &[String]) -> Result<(), String> {
        let mut line = lock(&self.line);
        let answer = line.as_mut().map_or_else(
            || Err(io::ErrorKind::NotConnected.into()),
            |stream| {
                stream.set_read_timeout(Some(START_WITHIN))?;
                let request = Request::StartSession {
                    cmd: command,
                    env: environment,
                };
                exchange(stream, &request)
            },
        );
        match answer {
            Ok(Response::Success) => Ok(()),
            Ok(Response::Error { description, .. }) => {
                Err(format!("Your session can't start: {description}."))
            }
            Ok(Response::AuthMessage { .. }) => {
                Err("Your session can't start: the sign-in service still has a question.".into())
            }
            Err(e) => {
                tracing::warn!("greetd didn't start the session: {e}");
                *line = None;
                Err(SILENT.into())
            }
        }
    }

    /// Ends the attempt, also while another thread waits for an answer to it.
    pub fn stop(&self) {
        if let Some(stream) = lock(&self.cut).take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn connect(&self) -> io::Result<UnixStream> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("GREETD_SOCK isn't set"))?;
        let stream = UnixStream::connect(path)?;
        *lock(&self.cut) = Some(stream.try_clone()?);
        Ok(stream)
    }
}

/// Answers messages that want no answer, until there is a question or a verdict.
fn follow(stream: &mut UnixStream, first: Response, tell: &dyn Fn(Say)) -> io::Result<Say> {
    let mut answer = first;
    for _ in 0..MOST_MESSAGES {
        let (text, wrong) = match answer {
            Response::Success => return Ok(Say::Granted),
            Response::Error {
                error_type,
                description,
            } => {
                // Otherwise greetd would keep the failed attempt.
                let _ = exchange(stream, &Request::CancelSession);
                if error_type == ErrorType::AuthError {
                    return Ok(Say::Denied);
                }
                let text = format!("Signing in doesn't work right now: {description}.");
                return Ok(Say::Failed { text });
            }
            Response::AuthMessage {
                auth_message_type,
                auth_message: text,
            } => match auth_message_type {
                MessageType::Secret => return Ok(Say::Ask { text, hidden: true }),
                MessageType::Visible => {
                    return Ok(Say::Ask {
                        text,
                        hidden: false,
                    });
                }
                MessageType::Info => (text, false),
                MessageType::Error => (text, true),
            },
        };
        tell(Say::Tell { text, wrong });
        answer = exchange(stream, &Request::PostAuthMessageResponse { response: None })?;
    }
    Err(io::Error::other("greetd sends messages without end"))
}

/// Turns a lost connection into words, and forgets it.
fn verdict(line: &mut Option<UnixStream>, answer: io::Result<Say>) -> Say {
    answer.unwrap_or_else(|e| {
        tracing::warn!("greetd can't be reached: {e}");
        *line = None;
        silent()
    })
}

fn silent() -> Say {
    Say::Failed {
        text: SILENT.into(),
    }
}

/// One request and its answer.
fn exchange(stream: &mut UnixStream, request: &Request<'_>) -> io::Result<Response> {
    // Large enough for any password, so that the text isn't copied around while it grows.
    let mut message = Vec::with_capacity(4096);
    message.extend([0; 4]);
    serde_json::to_writer(&mut message, request)?;
    let length = u32::try_from(message.len() - 4).map_err(io::Error::other)?;
    message[..4].copy_from_slice(&length.to_ne_bytes());
    let sent = stream.write_all(&message);
    message.zeroize();
    sent?;

    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_ne_bytes(length);
    if length > LONGEST {
        return Err(io::Error::other(format!("an answer of {length} bytes")));
    }
    let mut answer = vec![0; length as usize];
    stream.read_exact(&mut answer)?;
    Ok(serde_json::from_slice(&answer)?)
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_look_as_greetd_reads_them() {
        let text = |request: &Request<'_>| serde_json::to_string(request).unwrap();
        assert_eq!(
            text(&Request::CreateSession { username: "ana" }),
            r#"{"type":"create_session","username":"ana"}"#
        );
        assert_eq!(
            text(&Request::PostAuthMessageResponse {
                response: Some("amber")
            }),
            r#"{"type":"post_auth_message_response","response":"amber"}"#
        );
        assert_eq!(
            text(&Request::PostAuthMessageResponse { response: None }),
            r#"{"type":"post_auth_message_response"}"#
        );
        assert_eq!(
            text(&Request::StartSession {
                cmd: &["doma".into()],
                env: &["A=1".into()]
            }),
            r#"{"type":"start_session","cmd":["doma"],"env":["A=1"]}"#
        );
        assert_eq!(
            text(&Request::CancelSession),
            r#"{"type":"cancel_session"}"#
        );
    }

    #[test]
    fn an_unknown_kind_of_error_is_no_wrong_password() {
        let text = r#"{"type":"error","error_type":"new_kind","description":"x"}"#;
        let answer: Response = serde_json::from_str(text).unwrap();
        assert!(
            matches!(answer, Response::Error { error_type, .. } if error_type == ErrorType::Error)
        );
    }
}
