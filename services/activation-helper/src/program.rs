//! Runs other programs, each in a systemd unit of its own.
//!
//! A unit of its own is what makes the promises of docs/PERFORMANCE.md ("The expensive neighbor") hold: the lowest
//! priority, a memory limit that covers everything the program starts, and nothing left behind when it ends. And the
//! program that switches the system outlives the helper, which the switch itself may stop.

use crate::error::{Error, Result};
use crate::places::{Places, Units};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

/// Lines kept for the message when something fails.
const LAST_LINES: usize = 40;
/// A longer line is cut. Compilers print some that would fill the memory.
const LONGEST_LINE: usize = 16 * 1024;
/// The usual upper bound on an answer from another program.
const LONGEST_ANSWER: u64 = 1024 * 1024;

/// One run of a program.
#[derive(Debug, Clone)]
pub struct Job {
    /// What the unit is for, such as `evaluate`. Becomes part of its name.
    pub what: &'static str,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    pub environment: Vec<(String, OsString)>,
    /// Settings of the unit, as in a unit file.
    pub limits: Vec<String>,
}

/// How a program ended.
#[derive(Debug)]
pub struct Finished {
    pub success: bool,
    /// Everything it wrote to its standard output.
    pub answer: Vec<u8>,
    /// The last lines of its messages.
    pub messages: Vec<String>,
    /// The kernel ended it because it went over its memory limit.
    pub out_of_memory: bool,
}

impl Job {
    /// Runs the program to its end and passes on each line of its messages.
    ///
    /// Dropping the future ends the program.
    pub async fn run(self, places: &Places, line: impl FnMut(&str)) -> Result<Finished> {
        self.run_with_answer_limit(places, line, LONGEST_ANSWER)
            .await
    }

    pub async fn run_with_answer_limit(
        self,
        places: &Places,
        mut line: impl FnMut(&str),
        limit: u64,
    ) -> Result<Finished> {
        let unit = self.unit();
        let mut command = self.command(places, &unit, true);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if places.units == Units::None {
            command.process_group(0);
        }
        let mut child = command.spawn().map_err(|error| {
            let program = command.as_std().get_program();
            Error::io(Path::new(program), error)
        })?;
        let mut stop = StopUnit::new(places, &unit);
        stop.group = child
            .id()
            .filter(|_| places.units == Units::None)
            .and_then(|id| rustix::process::Pid::from_raw(id as i32));
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(Error::failed("A program was started without its output."));
        };

        let mut answer = Vec::new();
        let mut messages = VecDeque::new();
        let mut out_of_memory = false;
        let reading_answer = async {
            let mut stdout = stdout.take(limit);
            stdout.read_to_end(&mut answer).await?;
            // Whatever comes after that is read and dropped, or the program would wait for it forever.
            tokio::io::copy(&mut stdout.into_inner(), &mut tokio::io::sink()).await
        };
        let reading_messages = async {
            let mut stderr = BufReader::new(stderr);
            while let Some(text) = next_line(&mut stderr).await? {
                if let Some(result) = from_systemd_run(&text) {
                    out_of_memory |= result == "oom-kill";
                    continue;
                }
                line(&text);
                if messages.len() == LAST_LINES {
                    messages.pop_front();
                }
                messages.push_back(text);
            }
            std::io::Result::Ok(())
        };
        let read = tokio::try_join!(reading_answer, reading_messages);
        let status = child.wait().await;
        stop.finished();
        let place = &self.program;
        read.map_err(|error| Error::io(place, error))?;
        let status = status.map_err(|error| Error::io(place, error))?;
        Ok(Finished {
            success: status.success(),
            answer,
            messages: messages.into(),
            out_of_memory,
        })
    }

    /// Runs the program to its end, even if the helper goes away meanwhile. What it says goes to the system's log.
    pub async fn run_detached(self, places: &Places) -> Result<ExitStatus> {
        let unit = self.unit();
        let mut command = self.command(places, &unit, false);
        let status = command.stdin(Stdio::null()).stdout(Stdio::null()).status();
        status
            .await
            .map_err(|error| Error::io(Path::new(command.as_std().get_program()), error))
    }

    /// A name that no other unit has or had.
    fn unit(&self) -> String {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        format!("doma-{}-{}-{number}.service", self.what, std::process::id())
    }

    fn command(&self, places: &Places, unit: &str, piped: bool) -> Command {
        let mut command = if places.units == Units::None {
            Command::new(&self.program)
        } else {
            let mut command = Command::new(places.systemd.join("systemd-run"));
            command.args([
                "--collect",
                "--no-ask-password",
                "--service-type=exec",
                "--wait",
            ]);
            if places.units == Units::User {
                command.arg("--user");
            }
            // Only someone who reads along needs to know how the unit ended.
            command.arg(if piped { "--pipe" } else { "--quiet" });
            command.arg(format!("--unit={unit}"));
            for limit in &self.limits {
                command.arg(format!("--property={limit}"));
            }
            for (name, value) in &self.environment {
                let mut set = OsString::from(format!("--setenv={name}="));
                set.push(value);
                command.arg(set);
            }
            command.arg("--").arg(&self.program);
            command
        };
        command.args(&self.arguments).current_dir("/");
        clear_environment(&mut command, places.units);
        if places.units == Units::None {
            command.envs(self.environment.iter().map(|(name, value)| (name, value)));
        }
        command
    }
}

/// Sets properties of a slice until the next start of the computer. Without a service manager, there is nothing to do.
pub async fn set_slice(places: &Places, slice: &str, properties: &[&str]) -> Result<()> {
    let Some(mut command) = slice_command(places, slice, properties) else {
        return Ok(());
    };
    let output = command
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|error| Error::io(Path::new(command.as_std().get_program()), error))?;
    match output.status.success() {
        true => Ok(()),
        false => Err(Error::failed(format!(
            "{slice} couldn't be set up: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
    }
}

fn slice_command(places: &Places, slice: &str, properties: &[&str]) -> Option<Command> {
    if places.units == Units::None {
        return None;
    }
    let mut command = Command::new(places.systemd.join("systemctl"));
    if places.units == Units::User {
        command.arg("--user");
    }
    command
        .args(["set-property", "--runtime", slice])
        .args(properties);
    clear_environment(&mut command, places.units);
    Some(command)
}

/// Nothing of this program's surroundings gets through, except for the way to the user's own service manager.
fn clear_environment(command: &mut Command, units: Units) {
    command.env_clear();
    if units == Units::User {
        for name in ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
    }
}

/// Ends the unit when a run is given up. Ending `systemd-run` alone would leave the program behind.
struct StopUnit {
    /// Without units, the program and all it has started.
    group: Option<rustix::process::Pid>,
    systemctl: Option<PathBuf>,
    units: Units,
    unit: String,
}

impl StopUnit {
    fn new(places: &Places, unit: &str) -> StopUnit {
        StopUnit {
            group: None,
            systemctl: (places.units != Units::None).then(|| places.systemd.join("systemctl")),
            units: places.units,
            unit: unit.to_owned(),
        }
    }

    fn finished(&mut self) {
        self.group = None;
        self.systemctl = None;
    }
}

impl Drop for StopUnit {
    fn drop(&mut self) {
        if let Some(group) = self.group.take() {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let Some(systemctl) = self.systemctl.take() else {
            return;
        };
        let mut stop = Command::new(systemctl);
        if self.units == Units::User {
            stop.arg("--user");
        }
        clear_environment(&mut stop, self.units);
        let stop = stop
            .args(["stop", "--no-block", &self.unit])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        // tokio waits for the program in the background.
        if let Err(error) = stop {
            tracing::warn!("{} couldn't be stopped: {error}", self.unit);
        }
    }
}

/// `systemd-run` writes a few lines of its own around the program's: what it started, how that ended, and what it
/// used. Returns the result if the line has one, and an empty text for the others.
fn from_systemd_run(line: &str) -> Option<&str> {
    let line = line.trim_start();
    if let Some(result) = line.strip_prefix("Finished with result: ") {
        return Some(result.trim_end());
    }
    let own = line.starts_with("Running as unit: doma-")
        || line.starts_with("Main processes terminated with: code=")
        || [
            "Service runtime: ",
            "CPU time consumed: ",
            "Memory peak: ",
            "IO bytes read: ",
            "IO bytes written: ",
            "IP traffic received: ",
            "IP traffic sent: ",
        ]
        .iter()
        .any(|start| line.starts_with(start));
    own.then_some("")
}

/// The next line without its end, or `None` after the last one. Longer lines are cut.
async fn next_line(reader: &mut (impl AsyncBufRead + Unpin)) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    let mut any = false;
    loop {
        let part = reader.fill_buf().await?;
        if part.is_empty() {
            break;
        }
        any = true;
        let end = part.iter().position(|&byte| byte == b'\n');
        let taken = end.unwrap_or(part.len());
        let room = LONGEST_LINE - line.len();
        line.extend_from_slice(&part[..taken.min(room)]);
        reader.consume(end.map_or(taken, |end| end + 1));
        if end.is_some() {
            break;
        }
    }
    Ok(any.then(|| String::from_utf8_lossy(&line).into_owned()))
}

/// Text without the control sequences that color it in a terminal.
pub fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(char) = chars.next() {
        match char {
            '\u{1b}' => {
                // `ESC [ … letter`. Everything up to the letter goes away.
                if chars.next() == Some('[') {
                    for char in chars.by_ref() {
                        if char.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
            '\n' | '\t' => plain.push(char),
            char if char.is_control() => {}
            char => plain.push(char),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::tests::inside;

    fn job(script: &str) -> Job {
        Job {
            what: "test",
            program: "/bin/sh".into(),
            arguments: vec!["-c".into(), script.into()],
            environment: vec![("PATH".into(), "/usr/bin:/bin".into())],
            limits: vec!["MemoryMax=1G".into()],
        }
    }

    fn command_line(job: &Job, places: &Places, piped: bool) -> Vec<String> {
        let command = job.command(places, "doma-test-1.service", piped);
        let command = command.as_std();
        std::iter::once(command.get_program())
            .chain(command.get_args())
            .map(|part| part.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_unit_of_its_own_with_limits() {
        let places = Places {
            units: Units::System,
            ..inside(Path::new("/x"))
        };
        assert_eq!(
            command_line(&job("true"), &places, true),
            [
                "/x/bin/systemd-run",
                "--collect",
                "--no-ask-password",
                "--service-type=exec",
                "--wait",
                "--pipe",
                "--unit=doma-test-1.service",
                "--property=MemoryMax=1G",
                "--setenv=PATH=/usr/bin:/bin",
                "--",
                "/bin/sh",
                "-c",
                "true"
            ]
        );
        let detached = command_line(&job("true"), &places, false);
        assert!(!detached.contains(&"--pipe".to_owned()));
    }

    #[test]
    fn a_slice_is_set_up_where_the_units_are() {
        let line = |units| {
            let places = Places {
                units,
                ..inside(Path::new("/x"))
            };
            let command = slice_command(&places, "builds.slice", &["CPUWeight=idle"])?;
            let words = command.as_std().get_args();
            Some(
                words
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            )
        };
        let own = [
            "set-property",
            "--runtime",
            "builds.slice",
            "CPUWeight=idle",
        ];
        assert_eq!(line(Units::System).unwrap(), own);
        assert_eq!(line(Units::User).unwrap()[0], "--user");
        assert_eq!(line(Units::User).unwrap()[1..], own);
        assert!(line(Units::None).is_none());
    }

    #[tokio::test]
    async fn answer_and_messages_stay_apart() {
        let places = inside(Path::new("/x"));
        let mut seen = Vec::new();
        let finished = job("echo answer; echo one >&2; printf 'two' >&2; exit 3")
            .run(&places, |line| seen.push(line.to_owned()))
            .await
            .unwrap();
        assert!(!finished.success);
        assert_eq!(finished.answer, b"answer\n");
        assert_eq!(finished.messages, ["one", "two"]);
        assert_eq!(seen, ["one", "two"]);
    }

    #[tokio::test]
    async fn endless_output_neither_blocks_nor_fills_the_memory() {
        let places = inside(Path::new("/x"));
        let script = "i=0; while [ $i -lt 3000 ]; do echo $i >&2; i=$((i+1)); done; \
                      printf '%3000000s' x; printf '%100000s' x >&2";
        let finished = job(script).run(&places, |_| {}).await.unwrap();
        assert!(finished.success);
        assert_eq!(finished.answer.len() as u64, LONGEST_ANSWER);
        assert_eq!(finished.messages.len(), LAST_LINES);
        assert_eq!(finished.messages.last().unwrap().len(), LONGEST_LINE);
    }

    #[tokio::test]
    async fn only_the_named_environment_gets_through() {
        let places = inside(Path::new("/x"));
        let finished = job("env").run(&places, |_| {}).await.unwrap();
        let names: Vec<_> = String::from_utf8(finished.answer)
            .unwrap()
            .lines()
            .filter_map(|line| line.split_once('=').map(|(name, _)| name.to_owned()))
            .filter(|name| !matches!(name.as_str(), "PWD" | "SHLVL" | "_"))
            .collect();
        assert_eq!(names, ["PATH"]);
    }

    #[test]
    fn what_systemd_run_says_is_no_message() {
        let text = "Running as unit: doma-evaluate-7-1.service; invocation ID: 2f\n\
                    error: something\n          Finished with result: oom-kill\n\
                    Main processes terminated with: code=killed, status=9/KILL\n\
                    \x20              Service runtime: 1.203s\n             CPU time consumed: 1.1s\n\
                    \x20                  Memory peak: 2G (swap: 0B)";
        let own: Vec<_> = text.lines().filter_map(from_systemd_run).collect();
        assert_eq!(own, ["", "oom-kill", "", "", "", ""]);
        assert_eq!(
            text.lines()
                .filter(|l| from_systemd_run(l).is_none())
                .count(),
            1
        );
    }

    #[test]
    fn colors_go_away() {
        assert_eq!(
            plain("\u{1b}[31;1merror:\u{1b}[0m a\tb\u{7}\nc"),
            "error: a\tb\nc"
        );
    }
}
