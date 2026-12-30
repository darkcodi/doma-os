//! Claude Code starts this at each start and takes the settings that it prints (`services/project/src/claude.rs`). If it failed, Claude
//! Code wouldn't start at all, so the work happens in another program, and whatever becomes of that, this one has an answer.

use std::process::{Command, ExitCode, Stdio};

fn main() -> ExitCode {
    println!("{}", answer().unwrap_or_else(|| "{}".into()));
    ExitCode::SUCCESS
}

fn answer() -> Option<String> {
    let parent = rustix::process::getppid()?.as_raw_nonzero();
    let program = doma_beside::program().ok()?.with_file_name("doma-project");
    let out = Command::new(program)
        .arg("claude")
        .arg(parent.to_string())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let said = String::from_utf8(out.stdout).ok()?;
    let is_whole =
        serde_json::from_str::<serde_json::Value>(&said).is_ok_and(|said| said.is_object());
    (out.status.success() && is_whole).then_some(said)
}
