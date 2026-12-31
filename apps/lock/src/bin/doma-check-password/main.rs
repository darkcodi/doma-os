//! Asks PAM whether the person at the keyboard is the one who runs this program, and says yes or no.
//!
//! The lock screen starts it once for each attempt, see `doma_lock::checker`. It speaks the lines of `doma_lock::talk`: what
//! PAM wants to know goes to standard output, the answers come from standard input, and a yes is the line `granted` followed by
//! an end with 0.
//!
//! It takes no arguments and always asks about whoever runs it. So there is nothing to gain by starting it from elsewhere,
//! except to try passwords, which `su` offers as well.
//!
//! After a yes, it hands the password to Doma Keys, which was closed while the screen was locked. **Nobody waits for that longer than 3
//! seconds, and nobody asks how it went.** The service only listens if the real lock screen has started this program.

mod pam;
// These two files and not the whole library, which would bring a toolkit into the one process that has to stay small.
#[path = "../../secret.rs"]
#[allow(dead_code, reason = "the library uses the rest")]
mod secret;
#[path = "../../talk.rs"]
#[allow(dead_code, reason = "the library uses the rest")]
mod talk;

use secret::Secret;
use std::io::{BufRead, Read, Write};
use std::process::ExitCode;
use std::time::Duration;
use talk::{Answer, LONGEST_LINE, Say};

/// The PAM service. NixOS sets it up as `security.pam.services.doma-lock`.
const SERVICE: &str = "doma-lock";
/// Every system has this one. It asks for the same password.
const INSTEAD: &str = "login";
/// How long Doma Keys may take to listen.
const PATIENCE: Duration = Duration::from_secs(3);

fn main() -> ExitCode {
    // `no_new_privs` has to stay off. Only root can read the stored passwords, so PAM starts a small setuid program for that,
    // `unix_chkpwd`, which answers for the account that runs it and for no other.
    secret::keep_out();
    let mut pipe = Pipe::default();
    let verdict = match account() {
        Some(account) => pam::check(&pam::Stack::new(service()), &account, &mut pipe),
        None => Say::Failed {
            text: "Doma can't find out whose session this is.".into(),
        },
    };
    let granted = verdict == Say::Granted;
    // Without the line, 0 would count for nothing. A pipe that is gone means that nobody asks any more.
    if say(&verdict) && granted {
        if let Some(password) = pipe.password.take() {
            open_doma_keys(password);
        }
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The lock screen has its yes already, and only waits for the end of this program.
fn open_doma_keys(password: Secret) {
    std::thread::spawn(|| {
        std::thread::sleep(PATIENCE);
        std::process::exit(0);
    });
    // The service answers at once, and opens the entries afterwards.
    let opened = doma_keys::Client::connect()
        .and_then(|mut keys| keys.unlock(doma_keys::Secret::new(password.expose())));
    match opened {
        // Control Panel starts this, too, to try a new password. That opens nothing.
        Ok(_) | Err(doma_keys::Refusal::NotForYou) => {}
        Err(e) => eprintln!("Doma Keys stays locked: {e}"),
    }
}

/// The conversation goes through the pipe to the lock screen.
#[derive(Default)]
struct Pipe {
    /// The first hidden answer. A code from a phone would come after it.
    password: Option<Secret>,
}

impl pam::Person for Pipe {
    fn ask(&mut self, text: String, hidden: bool) -> Option<Secret> {
        if !say(&Say::Ask { text, hidden }) {
            return None;
        }
        // Not through a buffer that would keep more than this line, or a copy of it.
        let mut line = Vec::with_capacity(LONGEST_LINE);
        let read = std::io::stdin()
            .lock()
            .take(LONGEST_LINE as u64)
            .read_until(b'\n', &mut line);
        let answer = match read {
            Ok(1..) => serde_json::from_slice::<Answer>(&line).ok(),
            _ => None,
        };
        zeroize::Zeroize::zeroize(&mut line);
        let answer = answer.map(|mut answer| Secret::new(std::mem::take(&mut answer.answer)))?;
        if hidden && self.password.is_none() {
            self.password = Some(Secret::new(answer.expose()));
        }
        Some(answer)
    }

    fn tell(&mut self, text: String, wrong: bool) {
        say(&Say::Tell { text, wrong });
    }
}

fn say(say: &Say) -> bool {
    let Ok(mut line) = serde_json::to_vec(say) else {
        return false;
    };
    line.push(b'\n');
    let mut out = std::io::stdout().lock();
    out.write_all(&line).and_then(|()| out.flush()).is_ok()
}

fn service() -> &'static str {
    let is_there = |folder: &str| std::path::Path::new(folder).join(SERVICE).exists();
    // Without a file of its own, PAM would fall back to `other`, which turns everybody away for good.
    if is_there("/etc/pam.d") || is_there("/usr/lib/pam.d") {
        SERVICE
    } else {
        INSTEAD
    }
}

/// The name of the account that runs this program, from the system and not from the environment.
fn account() -> Option<String> {
    let id = rustix::process::getuid().as_raw();
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    let mut found = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result = std::ptr::null_mut();
    // SAFETY: all pointers are valid for the call, and the length is that of the buffer.
    let code = unsafe {
        libc::getpwuid_r(
            id,
            found.as_mut_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut result,
        )
    };
    if code != 0 || result.is_null() {
        return None;
    }
    // SAFETY: with 0 and a result, `found` is filled in and its name points to a text that ends in the buffer.
    let name = unsafe { std::ffi::CStr::from_ptr((*result).pw_name) };
    name.to_str().ok().map(str::to_owned)
}
