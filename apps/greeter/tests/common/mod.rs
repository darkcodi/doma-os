//! A login service that speaks greetd's protocol and knows one password, `amber`.
//!
//! Other passwords make it behave badly, so that a person at a virtual screen can see every state:
//!
//! | Password | It |
//! | --- | --- |
//! | `late` | says no after a second |
//! | `never` | never answers |
//! | `vanish` | hangs up |
//! | `reason` | says why it refuses |
//! | `broken` | fails without a verdict |
//! | `code` | wants a code after the password. It is `123456` |
//! | `nosession` | is right, but the session can't start |

use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Attempt {
    account: Option<String>,
    refuses_to_start: bool,
    granted: bool,
    wants_code: bool,
}

/// Every request so far, without the answers to questions.
pub type Asked = Arc<Mutex<Vec<Value>>>;

/// Serves on `socket` on threads of its own, until the process ends.
pub fn serve(socket: &Path) -> io::Result<Asked> {
    let listener = UnixListener::bind(socket)?;
    let asked = Asked::default();
    let log = asked.clone();
    // As greetd: what is being signed in belongs to the service and not to the connection.
    let attempt = Arc::new(Mutex::new(Attempt::default()));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (log, attempt) = (log.clone(), attempt.clone());
            std::thread::spawn(move || {
                let _ = talk(stream, &log, &attempt);
            });
        }
    });
    Ok(asked)
}

fn talk(mut stream: UnixStream, log: &Asked, attempt: &Mutex<Attempt>) -> io::Result<()> {
    loop {
        let mut length = [0; 4];
        stream.read_exact(&mut length)?;
        let mut message = vec![0; u32::from_ne_bytes(length) as usize];
        stream.read_exact(&mut message)?;
        let request: Value = serde_json::from_slice(&message)?;
        let kind = request["type"].as_str().unwrap_or_default().to_owned();
        if kind != "post_auth_message_response" {
            log.lock().unwrap().push(request.clone());
        }
        let password = request["response"].as_str();
        match password {
            Some("late") => std::thread::sleep(Duration::from_secs(1)),
            Some("never") => {
                // Until the greeter hangs up.
                let _ = stream.read(&mut [0]);
                return Ok(());
            }
            Some("vanish") => return Ok(()),
            _ => {}
        }
        let answer = reply(&kind, &request, password, &mut attempt.lock().unwrap());
        let answer = serde_json::to_vec(&answer)?;
        stream.write_all(&(answer.len() as u32).to_ne_bytes())?;
        stream.write_all(&answer)?;
    }
}

fn reply(kind: &str, request: &Value, password: Option<&str>, attempt: &mut Attempt) -> Value {
    let error =
        |kind: &str, text: &str| json!({"type":"error","error_type":kind,"description":text});
    let ask = |kind: &str, text: &str| json!({"type":"auth_message","auth_message_type":kind,"auth_message":text});
    let denied = || error("auth_error", "pam_authenticate: AUTH_ERR");
    match kind {
        "cancel_session" => {
            *attempt = Attempt::default();
            json!({"type":"success"})
        }
        "create_session" if attempt.account.is_some() => {
            error("error", "a session is already being configured")
        }
        "create_session" => {
            attempt.account = request["username"].as_str().map(str::to_owned);
            match attempt.account.as_deref() {
                Some("nopassword") => {
                    attempt.granted = true;
                    json!({"type":"success"})
                }
                _ => ask("secret", "Password: "),
            }
        }
        "post_auth_message_response" if attempt.account.is_none() => {
            error("error", "no session is being configured")
        }
        "post_auth_message_response" if attempt.wants_code => {
            attempt.granted = password == Some("123456");
            if attempt.granted {
                json!({"type":"success"})
            } else {
                denied()
            }
        }
        "post_auth_message_response" => match password {
            Some("amber" | "nosession") => {
                attempt.granted = true;
                attempt.refuses_to_start = password == Some("nosession");
                json!({"type":"success"})
            }
            Some("code") => {
                attempt.wants_code = true;
                ask("visible", "Verification code: ")
            }
            Some("reason") => ask("error", "The account is locked for 10 minutes."),
            Some("broken") => error("error", "the worker is gone"),
            _ => denied(),
        },
        "start_session" if attempt.refuses_to_start => error("error", "no such file"),
        "start_session" if attempt.granted => json!({"type":"success"}),
        "start_session" => error("error", "session is not ready"),
        _ => error("error", "unknown request"),
    }
}
