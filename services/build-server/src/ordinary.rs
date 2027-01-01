//! Finds the Cargo that the launcher hands over to when the build server has no part in a command.

use std::ffi::OsStr;
use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub(crate) struct Cargo {
    pub(crate) program: PathBuf,
    /// Only in the room of an app. Cargo starts `rustc` by its name there, and it has to be of the same toolchain.
    pub(crate) toolchain: Option<String>,
    /// Found with rustup, past the stand-in of a room. This one doesn't know `+toolchain`.
    pub(crate) in_room: bool,
}

/// `me` is the launcher, and `wanted` the toolchain after a `+`.
pub(crate) fn find(
    me: &Metadata,
    explicit: Option<PathBuf>,
    path: &OsStr,
    wanted: Option<&OsStr>,
) -> io::Result<Option<Cargo>> {
    let in_path = |name: &'static str| std::env::split_paths(path).map(move |dir| dir.join(name));
    let mut in_room = false;
    for program in explicit.into_iter().chain(in_path("cargo")) {
        if !can_start(&program, me) {
            continue;
        }
        // It would become this launcher again, without an end.
        if is_stand_in(&program) {
            in_room = true;
            continue;
        }
        return Ok(Some(Cargo {
            program,
            toolchain: None,
            in_room: false,
        }));
    }
    let rustup = in_path("rustup").find(|program| can_start(program, me));
    let Some(rustup) = rustup.filter(|_| in_room) else {
        return Ok(None);
    };
    let mut command = Command::new(rustup);
    command.arg("which");
    if let Some(wanted) = wanted {
        command.arg("--toolchain").arg(wanted);
    }
    let output = command
        .arg("cargo")
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()?;
    let program = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    if !output.status.success() || !can_start(&program, me) || is_stand_in(&program) {
        return Err(io::Error::other("rustup didn't name a Cargo."));
    }
    Ok(Some(Cargo {
        toolchain: toolchain(&program),
        program,
        in_room: true,
    }))
}

fn can_start(program: &Path, me: &Metadata) -> bool {
    program.metadata().is_ok_and(|meta| {
        meta.is_file()
            && meta.mode() & 0o111 != 0
            && (meta.dev(), meta.ino()) != (me.dev(), me.ino())
    })
}

/// In the room of an app, a link to `doma-outside` has the name of each program outside (`services/room/src/outside.rs`).
fn is_stand_in(program: &Path) -> bool {
    program
        .canonicalize()
        .is_ok_and(|real| real.file_name() == Some(OsStr::new("doma-outside")))
}

/// `1.100.1-x86_64-unknown-linux-gnu` of `~/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin/cargo`.
fn toolchain(cargo: &Path) -> Option<String> {
    let folder = cargo.parent()?.parent()?;
    let all = folder.parent()?;
    (all.file_name()? == "toolchains").then(|| folder.file_name()?.to_str().map(str::to_owned))?
}
