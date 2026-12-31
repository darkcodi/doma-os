//! What nobody can read in `/proc`.

use doma_one_password::hidden::{Hidden, field};
use std::io::Write;
use std::process::Stdio;

const SECRET: &str = "password=it's = a \\ secret\nin two lines";

/// It waits for a line, and then says its arguments and its environment.
fn waits() -> Hidden {
    let mut shell = Hidden::new("/bin/sh");
    let script = r#"read -r line; printf '%s|' "$@"; echo; env"#;
    shell.args(["-c", script, "sh", "first"]);
    shell.hidden(SECRET).unwrap();
    shell.arg("third").hidden("fourth").unwrap();
    shell.command().stdin(Stdio::piped()).stdout(Stdio::piped());
    shell
}

#[test]
fn the_program_gets_it_and_nobody_sees_it() {
    let mut child = waits().spawn().unwrap();
    let seen = std::fs::read(format!("/proc/{}/cmdline", child.id())).unwrap();
    let seen = String::from_utf8_lossy(&seen).into_owned();
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    let said = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    assert!(
        seen.contains("first") && !seen.contains("secret") && !seen.contains("fourth"),
        "{seen}"
    );
    let (arguments, environment) = said.split_once("|\n").unwrap();
    assert_eq!(arguments, format!("first|{SECRET}|third|fourth"));
    // Whatever it starts doesn't get it either.
    assert!(
        !environment.contains("secret") && !environment.contains("DOMA_HIDDEN_"),
        "{environment}"
    );
}

#[test]
fn a_program_that_is_not_there_is_an_error() {
    let mut nothing = Hidden::new("/nowhere/op");
    nothing.hidden("x").unwrap();
    assert_eq!(
        nothing.spawn().unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

#[test]
fn what_the_kernel_would_not_take_never_starts() {
    let mut op = Hidden::new("/bin/sh");
    op.args(["-c", ":"]);
    assert!(op.hidden("a\0b").is_err());
    assert!(op.hidden("a".repeat(200 * 1024)).is_err());
    op.hidden("a".repeat(100 * 1024)).unwrap();
    assert!(op.spawn().unwrap().wait().unwrap().success());
}

#[test]
fn a_name_of_a_field_means_nothing_else() {
    assert_eq!(field("password", "a=b.c\\"), "password=a=b.c\\");
    assert_eq!(field("my.id=1\\", ""), "my\\.id\\=1\\\\=");
}
