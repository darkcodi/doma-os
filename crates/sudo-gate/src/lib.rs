//! An approval plugin for `sudo`: after `sudo` has decided that the owner may run a command, this decides whether **a program** may do
//! it in their name. `/etc/sudo.conf` names it, see `nix/modules/guard.nix`.
//!
//! `sudo` calls it for every command and with exactly what is about to start: with `-n`, `-i`, `-s`, `sudoedit` and a changed name as
//! well. It doesn't matter when somebody was asked the last time, or what is in the environment. A step of PAM would see none of that.
//!
//! **What the owner types always works,** also if the guard is missing, broken or slow. This finds out by itself whether they did, and then
//! only the guard can object: it knows whether `~/.bashrc` is still as they have left it. A program gets a no without the guard.
//!
//! It runs inside of `sudo`, as root. So it is small, waits for nothing without a limit, and never panics.
//!
//! The types are those of `sudo_plugin.h`, version 1.22, and `man sudo_plugin` describes them.

use doma_guard::root::{Request, SOCKET, Trouble, ask, free, unusual};
use doma_guard::{Answer, Verdict};
use doma_who::Reader;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// A list of `name=value` that ends with an empty pointer.
type Lines = *const *const c_char;

#[repr(C)]
pub struct Plugin {
    kind: c_uint,
    version: c_uint,
    open: extern "C" fn(
        c_uint,
        *const c_void,
        *const c_void,
        Lines,
        Lines,
        c_int,
        Lines,
        Lines,
        Lines,
        *mut *const c_char,
    ) -> c_int,
    close: extern "C" fn(),
    check: extern "C" fn(Lines, Lines, Lines, *mut *const c_char) -> c_int,
    show_version: extern "C" fn(c_int) -> c_int,
}

const APPROVAL: c_uint = 4;
const VERSION: c_uint = (1 << 16) | 22;

const YES: c_int = 1;
const NO: c_int = 0;

/// What `sudo` looks for in this library, by the name in `/etc/sudo.conf`.
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static doma_gate: Plugin = Plugin {
    kind: APPROVAL,
    version: VERSION,
    open,
    close,
    check,
    show_version,
};

/// What `open` was told, for `check`.
#[derive(Debug, Default, Clone)]
pub struct Caller {
    /// Who has started `sudo`.
    pub user: Option<u32>,
    pub folder: String,
    /// Where the guard listens.
    pub socket: PathBuf,
}

static CALLER: Mutex<Option<Caller>> = Mutex::new(None);

/// How long a click waits for the log.
const FOR_THE_LOG: Duration = Duration::from_secs(1);
/// How long the owner's own command waits for a guard that says nothing at all. No program of theirs can hold that one up for so long.
const FOR_THE_GUARD: Duration = Duration::from_secs(2);

/// # Safety
/// `lines` is empty, or a list as [`Lines`] says, which stays as it is meanwhile.
unsafe fn read(lines: Lines) -> Vec<String> {
    let mut read = Vec::new();
    if lines.is_null() {
        return read;
    }
    // SAFETY: it ends with an empty pointer, and each one before that is a text.
    unsafe {
        for at in 0.. {
            let line = *lines.add(at);
            if line.is_null() {
                break;
            }
            read.push(CStr::from_ptr(line).to_string_lossy().into_owned());
        }
    }
    read
}

fn value<'a>(lines: &'a [String], name: &str) -> Option<&'a str> {
    let mut lines = lines.iter();
    lines.find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
}

extern "C" fn open(
    _version: c_uint,
    _conversation: *const c_void,
    _print: *const c_void,
    _settings: Lines,
    user: Lines,
    _submitted: c_int,
    _words: Lines,
    _environment: Lines,
    options: Lines,
    _error: *mut *const c_char,
) -> c_int {
    // SAFETY: `sudo` gives lists, as its manual says.
    let (user, options) = unsafe { (read(user), read(options)) };
    let caller = Caller {
        user: value(&user, "uid").and_then(|user| user.parse().ok()),
        folder: value(&user, "cwd").unwrap_or_default().to_owned(),
        socket: value(&options, "socket").unwrap_or(SOCKET).into(),
    };
    if let Ok(mut place) = CALLER.lock() {
        *place = Some(caller);
    }
    YES
}

extern "C" fn close() {}

extern "C" fn show_version(_: c_int) -> c_int {
    say("The gate of Doma, which asks before a program becomes root.");
    YES
}

extern "C" fn check(info: Lines, words: Lines, environment: Lines, _: *mut *const c_char) -> c_int {
    // SAFETY: as above.
    let (info, words, environment) = unsafe { (read(info), read(words), read(environment)) };
    let caller = CALLER.lock().ok().and_then(|caller| caller.clone());
    let caller = caller.unwrap_or_default();
    if caller.user == Some(0) {
        // It is root already.
        return YES;
    }
    let request = request(&caller, &info, words, environment);
    if decide(&caller.socket, request, say) {
        YES
    } else {
        NO
    }
}

/// What is about to start, from what `sudo` says about it.
pub fn request(
    caller: &Caller,
    info: &[String],
    words: Vec<String>,
    environment: Vec<String>,
) -> Request {
    let is_edit = value(info, "sudoedit") == Some("true");
    let user = match value(info, "runas_uid") {
        Some("0") | None => "",
        Some(number) => value(info, "runas_user").unwrap_or(number),
    };
    Request {
        file: value(info, "command").unwrap_or_default().to_owned(),
        words: if is_edit {
            // The editor and its options come first. It runs as whoever has called, and only the files are changed by root.
            let files = words.iter().position(|word| word == "--");
            words[files.map_or(0, |at| at + 1)..].to_vec()
        } else {
            words
        },
        folder: value(info, "cwd").unwrap_or(&caller.folder).to_owned(),
        user: user.to_owned(),
        is_edit,
        environment: unusual(environment),
        free: None,
    }
}

/// Whether it may start. `say` tells whoever has started `sudo` what happens.
pub fn decide(socket: &Path, mut request: Request, say: impl Fn(&str)) -> bool {
    let me = i32::try_from(std::process::id()).ok();
    let chain = me.and_then(|me| Reader::default().of_pid(me));
    let free = chain.as_ref().and_then(free);
    let is_typed = free == Some(Answer::Typed);
    if free.is_some() && !is_typed {
        // For the log. If nobody keeps one, the journal has the line of `sudo` itself.
        request.free = free;
        let _ = ask(socket, &request, FOR_THE_LOG, |_| {});
        return true;
    }
    // Why the owner has to click although this looks typed.
    let mut objects = None;
    let waiting = |changed: &str| {
        objects = Some(changed.to_owned());
        say(&match changed {
            "" => "Doma asks the owner of this computer first, in a window on the screen. This waits for their click.".into(),
            changed => format!("{changed} So Doma asks you first, in a window on the screen."),
        });
    };
    let at_once = if is_typed {
        FOR_THE_GUARD
    } else {
        doma_guard::root::AT_ONCE
    };
    let answer = ask(socket, &request, at_once, waiting);
    match answer {
        Ok(verdict) if verdict.answer.is_yes() => true,
        Ok(verdict) => {
            match objects.as_deref() {
                None | Some("") => say(refusal(&verdict)),
                Some(changed) => say(&way_out(changed)),
            }
            false
        }
        Err(Trouble::Stopped) => false,
        // It hasn't objected, because it isn't there.
        Err(Trouble::Silent(_)) if is_typed && objects.is_none() => true,
        Err(Trouble::Silent(why)) => {
            say(&format!(
                "Not allowed. Doma can't ask the owner right now, because its guard doesn't answer: {why}. What the owner types in Terminal \
                 still works."
            ));
            false
        }
    }
}

/// An agent reads this. So it says what to do now, and that another try helps nobody.
fn refusal(verdict: &Verdict) -> &'static str {
    match verdict.answer {
        Answer::No => {
            "The owner said no. Don't try it again, and don't look for another way to become root. Go on without it, or tell them what \
             you need and why."
        }
        Answer::Nobody => {
            "Not allowed, because nobody clicked. Don't try it again right now. Go on without it, or tell the owner which command to \
             type in Terminal."
        }
        Answer::NotAllowed => {
            "Not allowed. The owner has said no a few times, so Doma doesn't ask them for a while. Don't try it again. Go on without \
             it, or tell them what you need and why."
        }
        _ => "Not allowed. Don't try it again. Tell the owner what you need and why.",
    }
}

/// The owner reads this, perhaps where no window can open, such as over SSH. So it says how to go on without one.
fn way_out(changed: &str) -> String {
    format!(
        "Not allowed. {changed} If that was you, say so in the window. Without a screen, rename what has changed and open a new terminal, or \
         sign in again."
    )
}

/// On the standard error output, which can be closed.
fn say(words: &str) {
    let _ = writeln!(std::io::stderr(), "sudo: {words}");
}

#[cfg(test)]
mod tests;
