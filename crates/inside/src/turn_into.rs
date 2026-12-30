//! What a bad program could try with the guard: it opens a connection to the bus of the system, leaves it to a child, and turns into a part of
//! Doma. From then on, the bus and the kernel say that Doma has sent whatever comes from the child.

use std::ffi::OsString;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const KEEPS: &str = "--keeps";

/// `turn-into FILE PROGRAM...`: the child writes into the file what it has reached. Only comes back if that fails.
pub fn command(words: &[OsString]) -> io::Result<()> {
    match words {
        [keeps, file] if keeps == KEEPS => keep(Path::new(file)),
        [file, program, rest @ ..] => {
            let connection = UnixStream::connect("/run/dbus/system_bus_socket")?;
            Command::new(std::env::current_exe()?)
                .arg0("turn-into")
                .arg(KEEPS)
                .arg(file)
                .stdin(Stdio::from(OwnedFd::from(connection)))
                .spawn()?;
            Err(Command::new(program).args(rest).exec())
        }
        _ => Err(io::Error::other("turn-into FILE PROGRAM...")),
    }
}

fn keep(file: &Path) -> io::Result<()> {
    // SAFETY: whoever has started this gave it the connection as its standard input, and nothing here reads that.
    let connection = unsafe { UnixStream::from_raw_fd(0) };
    // Until its parent has turned into something else. Nothing tells a program about that.
    std::thread::sleep(Duration::from_secs(5));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let said = runtime.block_on(async {
        let bus = zbus::connection::Builder::unix_stream(connection)
            .build()
            .await?;
        let switch = bus.call_method(
            Some("os.doma.Activation"),
            "/os/doma/Activation",
            Some("os.doma.Activation1"),
            "GoTo",
            &(1u64, "now"),
        );
        let switch = switch.await.map(|_| ());
        let restart = bus.call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "RestartUnit",
            &("sample.service", "replace"),
        );
        let restart = restart.await.map(|_| ());
        zbus::Result::Ok(format!("switch: {switch:?}\nrestart: {restart:?}\n"))
    });
    std::fs::write(file, said.unwrap_or_else(|error| format!("{error}\n")))
}
