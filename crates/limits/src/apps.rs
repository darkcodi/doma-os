//! What each of Doma's own apps can do without. Explorer, Terminal, Task Manager and Control Panel aren't here: they need all of it.

use crate::{calls, folders};
use std::path::PathBuf;

/// What an app gives up when it starts: the internet and all devices at home, and all programs but a few.
#[derive(Debug, PartialEq, Eq)]
pub struct Limits {
    app: &'static str,
    /// The programs of Doma that it starts, and those that they start.
    starts: &'static [&'static str],
    /// It opens things in other apps. The session does that for it, so the limits don't touch it.
    pub opens_others: bool,
}

/// The windows for files and for printing, and what reads pictures in them.
const WINDOWS: &[&str] = &["doma-portal", "doma-print", "doma-picture-reader"];

const fn limits(app: &'static str, starts: &'static [&'static str], opens_others: bool) -> Limits {
    Limits {
        app,
        starts,
        opens_others,
    }
}

const APPS: &[Limits] = &[
    limits("calculator", &[], false),
    limits("loose-keys", &[], true),
    limits("minesweeper", &[], false),
    limits("notepad", WINDOWS, false),
    limits("paint", WINDOWS, false),
    limits("solitaire", &[], false),
    limits("viewer", WINDOWS, true),
];

/// The limits of an app, by the name that profiles have for it. None if it may do everything.
pub fn of(app: &str) -> Option<&'static Limits> {
    APPS.iter().find(|limits| limits.app == app)
}

/// The first line of an app: from now on it does without what [`of`] says. A kernel that can't refuse something is a line in the log,
/// and the app goes on.
pub fn give_up(app: &str) {
    let starts = of(app).map_or(&[][..], |limits| limits.starts);
    let beside = |name: &&str| Some(doma_beside::program().ok()?.with_file_name(name));
    close(&starts.iter().filter_map(beside).collect::<Vec<_>>());
}

fn close(starts: &[PathBuf]) {
    let warn = |what: &str, why: &dyn std::fmt::Display| {
        doma_log::start(doma_log::APPS);
        tracing::warn!("The kernel doesn't keep this app away from {what}: {why}");
    };
    if let Err(why) = folders::programs(starts) {
        warn("other programs", &why);
    }
    if let Err(why) = calls::no_internet(!starts.is_empty()) {
        warn("the internet", &why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        net::{TcpStream, UdpSocket},
        os::unix::net::UnixStream,
        path::Path,
        process::{Command, Stdio},
    };

    /// This test program again, as an app that was taken over. It writes what worked.
    fn taken_over(program: &Path, words: &[&str]) -> String {
        let output = Command::new(program)
            .args(["--exact", "apps::tests::inside", "--nocapture", "--"])
            .args(words)
            .stderr(Stdio::inherit())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let said = String::from_utf8(output.stdout).unwrap();
        let line = said.lines().find_map(|line| line.split("worked: ").nth(1));
        line.unwrap_or_else(|| panic!("it didn't run: {said}"))
            .to_owned()
    }

    /// Not a test of its own: what the others start as another process.
    #[test]
    fn inside() {
        let words: Vec<String> = std::env::args().skip_while(|word| word != "--").collect();
        let [_, what, folder, address] = &words[..] else {
            return;
        };
        let at = |name: &str| Path::new(folder).join(name);
        let own = at("doma-portal");
        match what.as_str() {
            "windows" => close(std::slice::from_ref(&own)),
            "nothing" => close(&[]),
            _ => {}
        }
        let mut worked = Vec::new();
        let mut attempt = |name: &'static str, works: bool| {
            if works {
                worked.push(name);
            }
        };
        attempt("internet", TcpStream::connect(address.as_str()).is_ok());
        attempt("udp", UdpSocket::bind("[::1]:0").is_ok());
        // SAFETY: only asks for a number.
        let netlink = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW, 0) };
        attempt("netlink", netlink >= 0);
        // SAFETY: the kernel only looks at the structure.
        let ring = unsafe { libc::syscall(libc::SYS_io_uring_setup, 1, [0u64; 32].as_mut_ptr()) };
        attempt("ring", ring >= 0);
        let sh = Command::new("sh").args(["-c", "exit 0"]).status();
        attempt("shell", sh.is_ok_and(|status| status.success()));
        // The same with a program that somebody has brought along.
        let brought = Command::new(at("brought")).arg("--list").output();
        attempt("brought", brought.is_ok());
        let parent = rustix::process::getppid().unwrap().as_raw_nonzero();
        let other = fs::read(format!("/proc/{parent}/environ"));
        attempt("memory", other.is_ok());
        // What stays.
        attempt("bus", UnixStream::connect(at("bus")).is_ok());
        let moved = fs::rename(at("one/note"), at("two/note"));
        attempt("files", moved.is_ok());
        if what == "windows" {
            // A window that it opens has the same limits.
            let own = taken_over(&own, &["window", folder, address]);
            attempt("window", own == "bus window");
        } else {
            attempt("window", Command::new(&own).arg("--list").output().is_ok());
        }
        println!("worked: {}", worked.join(" "));
    }

    struct Stage {
        dir: tempfile::TempDir,
        address: String,
        _open: (std::net::TcpListener, std::os::unix::net::UnixListener),
    }

    fn stage() -> Stage {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in ["doma-portal", "brought"] {
            fs::copy(std::env::current_exe().unwrap(), at(name)).unwrap();
        }
        fs::create_dir(at("one")).unwrap();
        fs::create_dir(at("two")).unwrap();
        fs::write(at("one/note"), "").unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bus = std::os::unix::net::UnixListener::bind(at("bus")).unwrap();
        Stage {
            address: port.local_addr().unwrap().to_string(),
            dir,
            _open: (port, bus),
        }
    }

    impl Stage {
        fn attack(&self, what: &str) -> String {
            let folder = self.dir.path().to_str().unwrap();
            let own = std::env::current_exe().unwrap();
            taken_over(&own, &[what, folder, &self.address])
        }
    }

    #[test]
    fn an_app_keeps_its_windows_and_its_files_and_nothing_else() {
        assert_eq!(stage().attack("windows"), "bus files window");
    }

    #[test]
    fn a_game_starts_nothing_at_all() {
        assert_eq!(stage().attack("nothing"), "bus files");
    }

    /// Otherwise the two above would prove nothing.
    #[test]
    fn without_limits_all_of_it_works() {
        let all = stage().attack("everything");
        for what in [
            "internet", "udp", "netlink", "shell", "brought", "memory", "bus", "files", "window",
        ] {
            assert!(all.split(' ').any(|word| word == what), "{what}: {all}");
        }
    }

    /// Control Panel says No because of the list here, so the app has to do it.
    #[test]
    fn every_app_in_the_list_gives_it_up() {
        for limits in APPS {
            let app = limits.app;
            let main =
                Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../apps/{app}/src/main.rs"));
            let main = fs::read_to_string(main).unwrap();
            let body = main.split("{\n").nth(1).unwrap_or_default().trim_start();
            let first = format!("doma_limits::give_up(\"{app}\");");
            assert!(body.starts_with(&first), "{app} has to begin with {first}");
        }
    }
}
