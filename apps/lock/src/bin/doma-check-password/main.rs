//! Asks PAM whether the person at the keyboard is the one who runs this program, and says yes or no.
//!
//! The lock screen starts it once for each attempt, see `doma_lock::checker`. It speaks the lines of `doma_lock::talk`: what
//! PAM wants to know goes to standard output, the answers come from standard input, and a yes is the line `granted` followed by
//! an end with 0.
//!
//! It takes no arguments and always asks about whoever runs it. So there is nothing to gain by starting it from elsewhere,
//! except to try passwords, which `su` offers as well.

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
use talk::{Answer, LONGEST_LINE, Say};

/// The PAM service. NixOS sets it up as `security.pam.services.doma-lock`.
const SERVICE: &str = "doma-lock";
/// Every system has this one. It asks for the same password.
const INSTEAD: &str = "login";

fn main() -> ExitCode {
    keep_out();
    let verdict = match account() {
        Some(account) => pam::check(&pam::Stack::new(service()), &account, &mut Pipe),
        None => Say::Failed {
            text: "Doma can't find out whose session this is.".into(),
        },
    };
    let granted = verdict == Say::Granted;
    // Without the line, 0 would count for nothing. A pipe that is gone means that nobody asks any more.
    if say(&verdict) && granted {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The conversation goes through the pipe to the lock screen.
struct Pipe;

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
        answer.map(|mut answer| Secret::new(std::mem::take(&mut answer.answer)))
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

/// Another program of the same user can't look into this one's memory, and a crash leaves no copy of it on the disk.
fn keep_out() {
    use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};
    let none = Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    let _ = setrlimit(Resource::Core, none);
    let _ = set_dumpable_behavior(DumpableBehavior::NotDumpable);
    // `no_new_privs` has to stay off. Only root can read the stored passwords, so PAM starts a small setuid program for that,
    // `unix_chkpwd`, which answers for the account that runs it and for no other.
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
