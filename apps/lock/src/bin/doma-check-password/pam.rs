//! The few functions of PAM that a lock screen needs. All of this crate's calls into C are here and in `account()`.
//!
//! Declared by hand instead of through a crate. They haven't changed in twenty years, and the crates that wrap them need PAM's
//! headers at build time.

use doma_lock::secret::Secret;
use doma_lock::talk::Say;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr;

const SUCCESS: c_int = 0;
const BUFFER_ERROR: c_int = 5;
const AUTH_ERROR: c_int = 7;
const USER_UNKNOWN: c_int = 10;
const MAX_TRIES: c_int = 11;
const CONVERSATION_ERROR: c_int = 19;
const PERMISSION_DENIED: c_int = 6;
const REFRESH_CREDENTIALS: c_int = 0x10;

const PROMPT_HIDDEN: c_int = 1;
const PROMPT_VISIBLE: c_int = 2;
const ERROR_MESSAGE: c_int = 3;
const INFORMATION: c_int = 4;

/// PAM never sends more at once.
const MOST_MESSAGES: c_int = 32;

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    unused: c_int,
}

#[repr(C)]
struct Conversation {
    call: extern "C" fn(c_int, *const *const Message, *mut *mut Response, *mut c_void) -> c_int,
    data: *mut c_void,
}

enum Handle {}

// The name of the file and not of the library, so that building it takes no development package.
#[link(name = "libpam.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    #[cfg(not(test))]
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conversation: *const Conversation,
        handle: *mut *mut Handle,
    ) -> c_int;
    #[cfg(test)]
    fn pam_start_confdir(
        service: *const c_char,
        user: *const c_char,
        conversation: *const Conversation,
        folder: *const c_char,
        handle: *mut *mut Handle,
    ) -> c_int;
    fn pam_authenticate(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_setcred(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_end(handle: *mut Handle, status: c_int) -> c_int;
    fn pam_strerror(handle: *mut Handle, code: c_int) -> *const c_char;
}

/// Who answers PAM's questions.
pub trait Person {
    /// `None`: nobody is there any more.
    fn ask(&mut self, text: String, hidden: bool) -> Option<Secret>;
    fn tell(&mut self, text: String, wrong: bool);
}

/// Which rules count.
pub struct Stack {
    service: String,
    /// Another folder than `/etc/pam.d`. Only tests can say so.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "tests bring rules of their own")
    )]
    folder: Option<PathBuf>,
}

impl Stack {
    pub fn new(service: &str) -> Stack {
        Stack {
            service: service.into(),
            folder: None,
        }
    }
}

/// Asks PAM whether the one who answers is `account`. The result is [`Say::Granted`], [`Say::Denied`] or [`Say::Failed`].
pub fn check(stack: &Stack, account: &str, person: &mut dyn Person) -> Say {
    let (Ok(service), Ok(user)) = (CString::new(stack.service.as_str()), CString::new(account))
    else {
        return Say::Denied;
    };
    let mut person: &mut dyn Person = person;
    let conversation = Conversation {
        call: converse,
        data: ptr::from_mut(&mut person).cast(),
    };
    let mut handle = ptr::null_mut();
    // SAFETY: the texts and the conversation outlive the handle, which ends before this function does.
    let started = unsafe { start(stack, &service, &user, &conversation, &mut handle) };
    if started != SUCCESS || handle.is_null() {
        return Say::Failed {
            text: "This computer isn't set up to check passwords.".into(),
        };
    }
    // SAFETY: the handle is valid until `pam_end`, and only this thread uses it.
    unsafe {
        let code = pam_authenticate(handle, 0);
        if code == SUCCESS {
            // Some modules count wrong passwords and start again here. What it says about the account doesn't matter any
            // more: the session behind the lock screen is already this person's.
            pam_acct_mgmt(handle, 0);
            // Tickets for network folders may have run out in the meantime.
            pam_setcred(handle, REFRESH_CREDENTIALS);
        }
        let verdict = match code {
            SUCCESS => Say::Granted,
            AUTH_ERROR | USER_UNKNOWN | MAX_TRIES | PERMISSION_DENIED => Say::Denied,
            _ => {
                let why = pam_strerror(handle, code);
                let why = if why.is_null() {
                    format!("error {code}")
                } else {
                    CStr::from_ptr(why).to_string_lossy().into_owned()
                };
                Say::Failed {
                    text: format!("Your password can't be checked: {why}."),
                }
            }
        };
        pam_end(handle, code);
        verdict
    }
}

/// # Safety
///
/// As `pam_start`: everything passed in has to outlive the handle.
#[cfg(not(test))]
unsafe fn start(
    _: &Stack,
    service: &CStr,
    user: &CStr,
    conversation: &Conversation,
    handle: &mut *mut Handle,
) -> c_int {
    // SAFETY: passed on to the caller.
    unsafe { pam_start(service.as_ptr(), user.as_ptr(), conversation, handle) }
}

/// # Safety
///
/// As `pam_start`: everything passed in has to outlive the handle.
#[cfg(test)]
unsafe fn start(
    stack: &Stack,
    service: &CStr,
    user: &CStr,
    conversation: &Conversation,
    handle: &mut *mut Handle,
) -> c_int {
    use std::os::unix::ffi::OsStrExt;
    let Some(folder) = &stack.folder else {
        // The rules of the computer that runs the tests are out of bounds.
        return PERMISSION_DENIED;
    };
    let folder = CString::new(folder.as_os_str().as_bytes()).unwrap();
    // SAFETY: passed on to the caller. PAM copies the name of the folder.
    unsafe {
        pam_start_confdir(
            service.as_ptr(),
            user.as_ptr(),
            conversation,
            folder.as_ptr(),
            handle,
        )
    }
}

/// PAM calls this with questions and messages. It gets an array with an answer for each, which it frees itself.
extern "C" fn converse(
    count: c_int,
    messages: *const *const Message,
    responses: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    if !(1..=MOST_MESSAGES).contains(&count)
        || messages.is_null()
        || responses.is_null()
        || data.is_null()
    {
        return CONVERSATION_ERROR;
    }
    let count = count.unsigned_abs() as usize;
    // SAFETY: `data` is the pointer from `check`, which is waiting in a call to PAM on this same thread.
    let person = unsafe { &mut *data.cast::<&mut dyn Person>() };
    // PAM frees the answers with `free`, so they have to come from the same place.
    // SAFETY: a plain allocation, checked below. Zeros are a valid `Response`.
    let answers = unsafe { libc::calloc(count, size_of::<Response>()) }.cast::<Response>();
    if answers.is_null() {
        return BUFFER_ERROR;
    }
    for index in 0..count {
        // SAFETY: PAM passes `count` pointers to messages, as Linux-PAM lays them out.
        let (style, text) = unsafe {
            let message = *messages.add(index);
            if message.is_null() {
                give_up(answers, count);
                return CONVERSATION_ERROR;
            }
            let text = if (*message).text.is_null() {
                String::new()
            } else {
                CStr::from_ptr((*message).text)
                    .to_string_lossy()
                    .into_owned()
            };
            ((*message).style, text)
        };
        let answer = match style {
            PROMPT_HIDDEN | PROMPT_VISIBLE => person.ask(text, style == PROMPT_HIDDEN),
            ERROR_MESSAGE | INFORMATION => {
                person.tell(text, style == ERROR_MESSAGE);
                continue;
            }
            _ => None,
        };
        let copy = answer.map_or(ptr::null_mut(), |answer| copy(answer.expose()));
        if copy.is_null() {
            // SAFETY: the array from above, with `count` entries.
            unsafe { give_up(answers, count) };
            return CONVERSATION_ERROR;
        }
        // SAFETY: `index` is below `count`.
        unsafe { (*answers.add(index)).text = copy };
    }
    // SAFETY: PAM passes a place for one pointer.
    unsafe { *responses = answers };
    SUCCESS
}

/// A copy for PAM, which wipes and frees it. Null if the text holds a zero byte or there is no memory.
fn copy(text: &str) -> *mut c_char {
    if text.as_bytes().contains(&0) {
        return ptr::null_mut();
    }
    // SAFETY: the allocation has room for the text and the zero byte that `calloc` leaves at its end.
    unsafe {
        let copy = libc::calloc(text.len() + 1, 1).cast::<u8>();
        if !copy.is_null() {
            ptr::copy_nonoverlapping(text.as_ptr(), copy, text.len());
        }
        copy.cast()
    }
}

/// Wipes and frees the answers so far.
///
/// # Safety
///
/// `answers` is an array of `count` responses, whose texts are null or come from [`copy`].
unsafe fn give_up(answers: *mut Response, count: usize) {
    // SAFETY: as above.
    unsafe {
        for index in 0..count {
            let text = (*answers.add(index)).text;
            if !text.is_null() {
                libc::explicit_bzero(text.cast(), libc::strlen(text));
                libc::free(text.cast());
            }
        }
        libc::free(answers.cast());
    }
}

/// These run PAM for real, with rules in a temporary folder. No password of the computer is ever asked for or tried.
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[derive(Default)]
    struct Script {
        answers: Vec<Option<&'static str>>,
        asked: Vec<(String, bool)>,
        told: Vec<(String, bool)>,
    }

    impl Person for Script {
        fn ask(&mut self, text: String, hidden: bool) -> Option<Secret> {
            self.asked.push((text, hidden));
            if self.answers.is_empty() {
                return None;
            }
            self.answers.remove(0).map(Secret::new)
        }

        fn tell(&mut self, text: String, wrong: bool) {
            self.told.push((text, wrong));
        }
    }

    fn with(rules: &str, answers: &[Option<&'static str>]) -> (Say, Script) {
        let folder = tempfile::tempdir().unwrap();
        // `pam_exec` hands the password to a program, which is all that `unix_chkpwd` does.
        let program = folder.path().join("is-amber");
        std::fs::write(
            &program,
            "#!/bin/sh\npassword=$(tr -d '\\0')\n[ \"$password\" = amber ]\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let rules = rules.replace("IS-AMBER", program.to_str().unwrap());
        std::fs::write(folder.path().join("doma-lock"), rules).unwrap();
        let stack = Stack {
            service: "doma-lock".into(),
            folder: Some(folder.path().into()),
        };
        let mut script = Script {
            answers: answers.to_vec(),
            ..Script::default()
        };
        let verdict = check(&stack, "ana", &mut script);
        (verdict, script)
    }

    const ASKS: &str = "\
auth sufficient pam_exec.so quiet expose_authtok IS-AMBER
auth required pam_deny.so
";

    #[test]
    fn the_right_password_is_granted() {
        let (verdict, script) = with(ASKS, &[Some("amber")]);
        assert_eq!(verdict, Say::Granted);
        assert_eq!(script.asked, [("Password: ".to_owned(), true)]);
    }

    #[test]
    fn a_wrong_or_empty_password_is_denied() {
        for password in ["ember", "", "amber ", "ambér"] {
            let (verdict, _) = with(ASKS, &[Some(password)]);
            assert_eq!(verdict, Say::Denied, "{password:?}");
        }
    }

    #[test]
    fn nobody_at_the_keyboard_is_no_yes() {
        let (verdict, script) = with(ASKS, &[None]);
        assert_ne!(verdict, Say::Granted);
        assert_eq!(script.asked.len(), 1);
        let (verdict, _) = with(ASKS, &[Some("am\0ber")]);
        assert_ne!(verdict, Say::Granted);
    }

    #[test]
    fn rules_that_turn_everybody_away_do() {
        let (verdict, script) = with("auth required pam_deny.so\n", &[Some("amber")]);
        assert_eq!(verdict, Say::Denied);
        assert!(script.asked.is_empty());
    }

    #[test]
    fn an_account_that_needs_no_password_isnt_asked() {
        let (verdict, script) = with("auth required pam_permit.so\n", &[]);
        assert_eq!(verdict, Say::Granted);
        assert!(script.asked.is_empty());
    }

    #[test]
    fn missing_rules_are_no_yes() {
        let (verdict, _) = with("", &[Some("amber")]);
        assert_ne!(verdict, Say::Granted);
        let (verdict, _) = with("auth required pam_that_isnt_there.so\n", &[Some("amber")]);
        assert_ne!(verdict, Say::Granted);
    }

    #[test]
    fn what_a_module_says_is_passed_on() {
        let rules = format!("auth optional pam_echo.so Touch your key\n{ASKS}");
        let (verdict, script) = with(&rules, &[Some("amber")]);
        assert_eq!(verdict, Say::Granted);
        assert_eq!(script.told, [("Touch your key".to_owned(), false)]);
    }
}
