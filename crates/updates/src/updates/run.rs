//! Runs `git` and `nix`: with a clean environment, and line by line, so that it can be stopped.

use super::{Error, Watch};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

/// What a program needs of its surroundings: other programs, the network and its certificates. Nothing else gets through.
const PASSED_ON: [&str; 16] = [
    "PATH",
    "HOME",
    "TMPDIR",
    "XDG_CACHE_HOME",
    "SSH_AUTH_SOCK",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NIX_SSL_CERT_FILE",
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
    "NIX_REMOTE",
];

/// No answer that anyone waits for is longer.
const LONGEST: u64 = 64 * 1024 * 1024;

pub(super) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear().current_dir("/");
    for name in PASSED_ON {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

/// `nix`, with everything switched off that could make its answer depend on this computer.
pub(super) fn nix(program: &Path, words: &[&str]) -> Command {
    let mut command = command(program);
    // Nix's own service does the work, as it does for every user.
    if std::env::var_os("NIX_REMOTE").is_none() {
        command.env("NIX_REMOTE", "daemon");
    }
    command.args(words).args([
        "--extra-experimental-features",
        "nix-command flakes",
        "--option",
        "flake-registry",
        "",
        "--no-accept-flake-config",
    ]);
    command
}

/// `git`, without anything of the owner's settings, and without a question that nobody would see.
pub(super) fn git(program: &Path, folder: &Path) -> Command {
    let mut command = command(program);
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes")
        .env("LC_ALL", "C")
        .env("GIT_DIR", folder);
    for setting in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "credential.helper=",
        "protocol.ext.allow=never",
        "gc.auto=0",
        "maintenance.auto=false",
        "log.showSignature=false",
        "color.ui=false",
        "http.lowSpeedLimit=100",
        "http.lowSpeedTime=60",
    ] {
        command.args([OsStr::new("-c"), OsStr::new(setting)]);
    }
    command
}

/// Runs a program to its end and returns what it answered. `doing` completes the sentence "Doma couldn't …".
///
/// Once nobody wants the answer any more, the program ends, and with it everything that it has started.
pub(super) fn run(command: Command, doing: &str, watch: &dyn Watch) -> Result<Vec<u8>, Error> {
    run_and_read(command, doing, watch, &mut |_| {})
}

/// The same, and passes on each line that the program says beside its answer.
pub(super) fn run_and_read(
    mut command: Command,
    doing: &str,
    watch: &dyn Watch,
    each: &mut dyn FnMut(&str),
) -> Result<Vec<u8>, Error> {
    if watch.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let failed = |why: &str| Error::Failed(format!("Doma couldn't {doing}: {why}"));
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Git leaves the network to a program of its own, which has to end with it.
        .process_group(0)
        .spawn()
        .map_err(|error| {
            let program = Path::new(command.get_program());
            failed(&format!("{}: {error}", program.display()))
        })?;
    // `None` once it has ended, because then the number can belong to somebody else.
    let pid = rustix::process::Pid::from_child(&child);
    let group = Arc::new(Mutex::new(Some(pid)));
    let its_group = Arc::clone(&group);
    watch.when_cancelled(Box::new(move || {
        let group = its_group.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(group) = *group {
            let end = rustix::process::Signal::KILL;
            let _ = rustix::process::kill_process_group(group, end);
        }
    }));
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(failed("a program was started without its output."));
    };
    let answer = std::thread::spawn(move || {
        let mut answer = Vec::new();
        let read = stdout.take(LONGEST).read_to_end(&mut answer);
        read.map(|_| answer)
    });
    let mut said: Vec<String> = Vec::new();
    let mut stderr = BufReader::new(stderr);
    let mut line = Vec::new();
    while matches!(
        stderr.by_ref().take(16 * 1024).read_until(b'\n', &mut line),
        Ok(1..)
    ) {
        let text = String::from_utf8_lossy(&line).trim().to_owned();
        if !text.is_empty() {
            each(&text);
            if said.len() == 40 {
                said.remove(0);
            }
            said.push(text);
        }
        line.clear();
    }
    // Its number stays its own until somebody has asked how it ended.
    let over = rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOWAIT;
    let _ = rustix::process::waitid(rustix::process::WaitId::Pid(pid), over);
    *group.lock().unwrap_or_else(PoisonError::into_inner) = None;
    let status = child.wait().map_err(|error| failed(&error.to_string()))?;
    let answer = answer.join();
    if watch.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if !status.success() {
        return Err(failed(&reason(&said)));
    }
    match answer {
        Ok(Ok(answer)) => Ok(answer),
        _ => Err(failed("its answer got lost. Try again.")),
    }
}

/// What Git adds to every trouble with SSH. The line before says more.
const ADVICE: &str = "fatal: Could not read from remote repository.";

/// The line that says why, among everything a program says.
fn reason(said: &[String]) -> String {
    let said: Vec<String> = said.iter().filter_map(|line| message(line)).collect();
    // The advice goes on after it.
    let end = said.iter().position(|line| line == ADVICE);
    let said = &said[..end.filter(|end| *end > 0).unwrap_or(said.len())];
    let is_reason = |line: &&String| {
        ["error:", "fatal:"]
            .iter()
            .any(|word| line.starts_with(word))
    };
    let line = said.iter().rfind(is_reason).or(said.last());
    let line = line.map_or("it ended without a word.", |line| line);
    let line = line
        .strip_prefix("error:")
        .or_else(|| line.strip_prefix("fatal:"))
        .unwrap_or(line);
    line.trim().chars().take(400).collect()
}

/// A line as people can read it. Nix writes its own as JSON, and everything but its errors says only how far it is.
fn message(line: &str) -> Option<String> {
    let Some(json) = line.strip_prefix("@nix ") else {
        return Some(plain(line)).filter(|line| !line.is_empty());
    };
    let json: serde_json::Value = serde_json::from_str(json).ok()?;
    let is_error = json["action"] == "msg" && json["level"] == 0;
    let text = json["raw_msg"].as_str().or(json["msg"].as_str());
    let text = plain(text.filter(|_| is_error)?);
    Some(format!(
        "error: {}",
        text.trim_start_matches("error:").trim()
    ))
}

/// One line without the sequences that color it in a terminal: `ESC [ … letter`.
fn plain(text: &str) -> String {
    let mut parts = text.split('\u{1b}');
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(|c: char| c.is_ascii_alphabetic());
        plain.push_str(end.map_or("", |end| &part[end + 1..]));
    }
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    plain.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::super::Quiet;
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = command(Path::new("/bin/sh"));
        command.args(["-c", script]);
        command
    }

    #[test]
    fn an_answer_or_the_reason() {
        let answer = run(shell("echo one; echo two >&2"), "ask", &Quiet).unwrap();
        assert_eq!(answer, b"one\n");
        let error = run(
            shell("echo 'fatal: no such thing' >&2; echo hint >&2; exit 1"),
            "ask",
            &Quiet,
        );
        assert_eq!(
            error.unwrap_err().to_string(),
            "Doma couldn't ask: no such thing"
        );
        let script = r#"echo '@nix {"action":"start","type":101}' >&2
            echo '@nix {"action":"msg","level":0,"msg":"\u001b[31;1merror:\u001b[0m unable to download\n more"}' >&2
            echo '@nix {"action":"stop"}' >&2; exit 1"#;
        let error = run(shell(script), "ask", &Quiet).unwrap_err().to_string();
        assert_eq!(error, "Doma couldn't ask: unable to download more");
        let error = run(command(Path::new("/nowhere/at/all")), "ask", &Quiet);
        assert!(
            error
                .unwrap_err()
                .to_string()
                .starts_with("Doma couldn't ask: /nowhere")
        );
    }

    #[test]
    fn nobody_waits_for_what_nobody_wants() {
        struct Over;
        impl Watch for Over {
            fn say(&self, _: &str, _: Option<u8>) {}
            fn is_cancelled(&self) -> bool {
                true
            }
        }
        let before = std::time::Instant::now();
        let result = run(shell("echo started >&2; exec sleep 60"), "wait", &Over);
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(before.elapsed().as_secs() < 30);
    }

    #[test]
    fn much_output_neither_blocks_nor_fills_the_memory() {
        let script = "head -c 300000 /dev/zero | tr '\\0' x >&2; head -c 300000 /dev/zero";
        assert_eq!(run(shell(script), "ask", &Quiet).unwrap().len(), 300_000);
    }
}
