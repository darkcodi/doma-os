//! What `sudo` calls, without `sudo`. `guard` in `crates/small-vm` has the real one.

use super::*;
use std::cell::RefCell;
use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

fn asked(info: &[&str], words: &[&str], environment: &[&str]) -> Request {
    let caller = Caller {
        user: Some(1000),
        folder: "/home/sam/shop".into(),
        socket: SOCKET.into(),
    };
    request(
        &caller,
        &strings(info),
        strings(words),
        strings(environment),
    )
}

#[test]
fn it_knows_what_starts() {
    let plain = asked(
        &[
            "command=/run/current-system/sw/bin/systemctl",
            "runas_uid=0",
        ],
        &["systemctl", "restart", "tailscaled"],
        &["HOME=/root", "LD_PRELOAD=/tmp/x.so"],
    );
    assert_eq!(plain.file, "/run/current-system/sw/bin/systemctl");
    assert_eq!(plain.words, ["systemctl", "restart", "tailscaled"]);
    assert_eq!((&*plain.folder, &*plain.user), ("/home/sam/shop", ""));
    assert_eq!(plain.environment, ["LD_PRELOAD=/tmp/x.so"]);

    let other = asked(
        &[
            "command=/bin/psql",
            "cwd=/srv",
            "runas_user=postgres",
            "runas_uid=71",
        ],
        &["psql"],
        &[],
    );
    assert_eq!((&*other.folder, &*other.user), ("/srv", "postgres"));

    let edit = asked(
        &["command=/bin/nano", "sudoedit=true", "runas_uid=0"],
        &["nano", "-w", "--", "/etc/hosts", "/etc/fstab"],
        &[],
    );
    assert!(edit.is_edit);
    assert_eq!(edit.words, ["/etc/hosts", "/etc/fstab"]);
}

/// A guard that gives this answer. Nobody types in a test, so somebody has to be asked.
fn answer(line: &'static str) -> (bool, Vec<String>) {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("root.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let guard = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut request)
            .unwrap();
        writeln!(stream, r#"{{"step":"heard","asks":true}}"#).unwrap();
        writeln!(stream, "{line}").unwrap();
        serde_json::from_str::<Request>(&request).unwrap()
    });
    let said = RefCell::new(Vec::new());
    let may = decide(&socket, Request::default(), |words| {
        said.borrow_mut().push(words.to_owned())
    });
    assert_eq!(guard.join().unwrap().free, None);
    (may, said.into_inner())
}

#[test]
fn a_program_hears_what_happens() {
    let (may, said) = answer(r#"{"step":"over","answer":"once"}"#);
    assert!(may && said.len() == 1 && said[0].contains("waits for their click"));
    for line in [
        r#"{"step":"over","answer":"no"}"#,
        r#"{"step":"over","answer":"nobody"}"#,
        r#"{"step":"over","answer":"not-allowed"}"#,
        r#"{"step":"over","answer":"from-a-newer-guard"}"#,
    ] {
        let (may, said) = answer(line);
        assert!(!may, "{line}");
        assert!(said[1].contains("Don't try it again"), "{said:?}");
    }
    let (may, said) = answer("nonsense");
    assert!(!may && said[1].contains("doesn't answer"), "{said:?}");
}

#[test]
fn without_a_guard_a_program_gets_a_no() {
    let said = RefCell::new(String::new());
    let say = |words: &str| *said.borrow_mut() = words.into();
    assert!(!decide(Path::new("/nowhere"), Request::default(), say));
    assert!(
        said.borrow()
            .contains("What the owner types in Terminal still works"),
        "{said:?}"
    );
}

/// The way `sudo` calls it.
#[test]
fn root_isnt_asked() {
    let list = |words: &[&str]| -> (Vec<CString>, Vec<*const c_char>) {
        let words: Vec<CString> = words
            .iter()
            .map(|word| CString::new(*word).unwrap())
            .collect();
        let mut pointers: Vec<_> = words.iter().map(|word| word.as_ptr()).collect();
        pointers.push(std::ptr::null());
        (words, pointers)
    };
    let nothing: Lines = std::ptr::null();
    let (_words, options) = list(&["socket=/nowhere"]);
    let (_more, command) = list(&["command=/bin/true"]);
    for (user, may) in [("uid=0", YES), ("uid=1000", NO), ("", NO)] {
        let (_user, user) = list(&[user]);
        let opened = (doma_gate.open)(
            VERSION,
            nothing.cast(),
            nothing.cast(),
            nothing,
            user.as_ptr(),
            0,
            nothing,
            nothing,
            options.as_ptr(),
            std::ptr::null_mut(),
        );
        assert_eq!(opened, YES);
        let checked = (doma_gate.check)(
            command.as_ptr(),
            command.as_ptr(),
            nothing,
            std::ptr::null_mut(),
        );
        assert_eq!(checked, may);
        (doma_gate.close)();
    }
}
