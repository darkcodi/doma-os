//! A network between the machines of a test. It is a program that passes on everything to everybody, and it has a number,
//! which the machines know it by (`virtualisation.vlans`).

use crate::lines::Lines;
use std::io::{Write, pipe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) struct Network {
    pub number: u32,
    pub socket: PathBuf,
    /// It goes on for as long as somebody could type something.
    switch: Child,
}

impl Network {
    pub fn start(number: u32, folder: &Path) -> Network {
        let socket = folder.join(format!("network-{number}"));
        let (says, all) = pipe().expect("no pipe");
        let mut switch = Command::new("vde_switch")
            .arg("--sock")
            .arg(&socket)
            .args(["--dirmode", "0700", "--hub"])
            .stdin(Stdio::piped())
            .stderr(all.try_clone().expect("no pipe"))
            .stdout(all)
            .spawn()
            .unwrap_or_else(|error| panic!("vde_switch: {error}"));
        // Once it answers, the socket is there.
        let asked = switch
            .stdin
            .as_mut()
            .map(|stdin| stdin.write_all(b"showinfo\n"));
        assert!(
            matches!(asked, Some(Ok(()))),
            "network {number} doesn't listen"
        );
        let lines = Lines::listen(says, |_| ());
        let deadline = Instant::now() + Duration::from_secs(30);
        while !lines
            .next(Some(deadline))
            .unwrap_or_else(|why| {
                panic!(
                    "network {number} doesn't answer ({why:?}): {:?}",
                    lines.last(20)
                )
            })
            .contains("1000 Success")
        {}
        Network {
            number,
            socket,
            switch,
        }
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        _ = self.switch.kill();
        _ = self.switch.wait();
    }
}
