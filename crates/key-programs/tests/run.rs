//! `doma keys run`, with `examples/try` in its place, which `DOMA_TRY` names.

mod common;

use common::text;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Output, Stdio};

fn run(script: &str) -> Command {
    let mut run = Command::new(std::env::var("DOMA_TRY").unwrap());
    run.args([
        "run",
        "KEY=sk_live_abcdef",
        "PORT=80",
        "--",
        "sh",
        "-c",
        script,
    ]);
    run
}

#[test]
#[ignore = "needs examples/try, named in DOMA_TRY"]
fn a_program_that_reads_the_output_sees_no_value() {
    let output: Output = run("echo $PORT $KEY; echo no $KEY >&2; exit 7")
        .output()
        .unwrap();
    assert_eq!(
        text(&output),
        "80 <hidden by Doma Keys>\nno <hidden by Doma Keys>\n"
    );
    assert_eq!(output.status.code(), Some(7));
    // An honest limit: nobody can know all the ways to write it.
    let output = run("printf %s $KEY | od -An -tx1").output().unwrap();
    assert!(text(&output).starts_with(" 73 6b 5f 6c"));
}

#[test]
#[ignore = "needs examples/try, named in DOMA_TRY"]
fn whoever_ends_it_ends_the_command() {
    let mut child = run("trap 'kill $!; echo last words of $KEY; exit 3' TERM; echo ready; sleep 60 >/dev/null & wait").stdout(Stdio::piped()).spawn().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    rustix::process::kill_process(
        rustix::process::Pid::from_child(&child),
        rustix::process::Signal::TERM,
    )
    .unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(3));
    output.read_to_string(&mut line).unwrap();
    assert_eq!(line, "ready\nlast words of <hidden by Doma Keys>\n");
}
