//! One program with several names, because each name is a link to it:
//!
//! - `ask-screen` sends the request from standard input to the desktop of whoever runs it, and prints the answer.
//! - `fill-folder FOLDER LABEL` makes a folder with one of everything that a home folder can have in it.
//! - `look-at [--short] FOLDER...` prints everything about the files in these folders as JSON, `null` for a folder that
//!   doesn't exist. With `--short`, a checksum in place of all that.
//! - `hold-console CONSOLE` leaves a console as Plymouth does: in graphics mode, and with nobody who lets go of it.
//! - `use-bluetooth on|off|state` turns Bluetooth on or off as Doma does it, and prints what it is then.
//! - `use-tailscale WHAT...` does something with Tailscale as Doma does it, and prints what is known then.
//! - `turn-into FILE PROGRAM...` does what a bad program could do to pass for a part of Doma (`src/turn_into.rs`).
//! - `doma-compositor` starts the compositor, which then answers `ask-screen` (`nix/tests/lib/seen.nix`).

mod bluetooth;
mod tailscale;
mod turn_into;

use doma_inside::{fill, look, short};
use rustix::fs::{Mode, OFlags};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::ioctl::{IntegerSetter, ioctl};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

fn main() -> ExitCode {
    let mut words = env::args_os();
    let called = words.next().unwrap_or_default();
    let words: Vec<OsString> = words.collect();
    let name = Path::new(&called).file_name().unwrap_or_default();
    let done = match name.to_str() {
        Some("ask-screen") => ask_screen(),
        Some("fill-folder") => fill_folder(&words),
        Some("look-at") => look_at(&words),
        Some("hold-console") => hold_console(&words),
        Some("use-bluetooth") => bluetooth::command(&words),
        Some("use-tailscale") => tailscale::command(&words),
        Some("turn-into") => turn_into::command(&words),
        Some("doma-compositor") => Err(start_compositor(&called, &words)),
        _ => Err(io::Error::other(
            "Nobody calls this program by its own name.",
        )),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: {error}", name.display());
            ExitCode::FAILURE
        }
    }
}

fn ask_screen() -> io::Result<()> {
    let mut request = Vec::new();
    io::stdin().read_to_end(&mut request)?;
    let user = rustix::process::getuid().as_raw();
    let mut desktop = UnixStream::connect(format!("/run/user/{user}/doma-seen.sock"))?;
    desktop.write_all(request.trim_ascii())?;
    desktop.write_all(b"\n")?;
    let mut answer = Vec::new();
    BufReader::new(desktop).read_until(b'\n', &mut answer)?;
    if answer.is_empty() {
        return Err(io::Error::other("The desktop has closed the connection."));
    }
    io::stdout().write_all(&answer)
}

fn fill_folder(words: &[OsString]) -> io::Result<()> {
    let [folder, label] = words else {
        return Err(io::Error::other("fill-folder FOLDER LABEL"));
    };
    fill(Path::new(folder), &label.to_string_lossy())
}

fn hold_console(words: &[OsString]) -> io::Result<()> {
    /// `KDSETMODE` in linux/kd.h, and `KD_GRAPHICS`.
    type SetMode = IntegerSetter<0x4b3a>;
    const GRAPHICS: usize = 1;
    let [console] = words else {
        return Err(io::Error::other("hold-console CONSOLE"));
    };
    let console = rustix::fs::open(console, OFlags::RDWR | OFlags::NOCTTY, Mode::empty())?;
    // SAFETY: The kernel takes a number here, and writes nothing.
    unsafe { ioctl(&console, SetMode::new_usize(GRAPHICS)) }?;
    Ok(())
}

fn look_at(words: &[OsString]) -> io::Result<()> {
    let only_short = words.first().is_some_and(|word| word == "--short");
    let folders = words.iter().skip(usize::from(only_short));
    let text = if only_short {
        let found = folders
            .map(|folder| {
                Ok((
                    folder.to_string_lossy(),
                    look(Path::new(folder))?.as_ref().map(short),
                ))
            })
            .collect::<io::Result<BTreeMap<_, _>>>()?;
        serde_json::to_string(&found)?
    } else {
        let found = folders
            .map(|folder| Ok((folder.to_string_lossy(), look(Path::new(folder))?)))
            .collect::<io::Result<BTreeMap<_, _>>>()?;
        serde_json::to_string(&found)?
    };
    io::stdout().write_all(text.as_bytes())
}

/// Opens a socket and hands it to the real one, which lies beside this program. Only comes back if that fails.
fn start_compositor(called: &OsString, words: &[OsString]) -> io::Error {
    let prepare = || -> io::Result<(UnixListener, PathBuf)> {
        let runtime = env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
        let path = Path::new(&runtime).join("doma-seen.sock");
        if path.exists() {
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(path)?;
        listener.set_nonblocking(true)?;
        fcntl_setfd(&listener, FdFlags::empty())?;
        Ok((
            listener,
            env::current_exe()?.with_file_name("doma-compositor-itself"),
        ))
    };
    match prepare() {
        Ok((listener, itself)) => Command::new(itself)
            .arg0(called)
            .args(words)
            .args(["--allow-screen", "--screen-fd"])
            .arg(listener.as_raw_fd().to_string())
            .exec(),
        Err(error) => error,
    }
}
