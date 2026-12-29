//! Runs a program with the internet of a room, to try it by hand. Each question comes in this terminal, and Enter is a yes.
//!
//! ```sh
//! cargo run -p doma-room-net --example room -- curl https://example.org
//! cargo run -p doma-room-net --example room -- --yes firefox --no-remote --profile /tmp/new-profile
//! ```
//!
//! Only the network is that of a room. The program sees all files, and other programs.

use doma_permissions::{Asking, Gate, Request, Verdict};
use doma_room_net::{Medium, Options, inside, run};
use rustix::fd::{AsFd, OwnedFd};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::net::{
    AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, SocketFlags, SocketType, recvmsg, sendmsg, socketpair,
};
use std::collections::HashMap;
use std::io::{IoSlice, IoSliceMut, stdin};
use std::mem::MaybeUninit;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

struct Terminal {
    yes: bool,
    answers: Arc<Mutex<HashMap<String, Verdict>>>,
}

fn about(request: &Request) -> String {
    match request {
        Request::Internet { name, ip, .. } => format!("the internet: {}", what(name, ip)),
        Request::Home { name, ip, .. } => format!("a device at home: {}", what(name, ip)),
        other => format!("{other:?}"),
    }
}

fn what(name: &Option<String>, ip: &Option<std::net::IpAddr>) -> String {
    let number = || ip.map(|ip| ip.to_string()).unwrap_or_default();
    name.clone().unwrap_or_else(number)
}

impl Gate for Terminal {
    fn look(&self, request: &Request) -> Verdict {
        if self.yes {
            return Verdict::Yes;
        }
        let answers = self.answers.lock().unwrap();
        answers
            .get(&about(request))
            .copied()
            .unwrap_or(Verdict::Ask)
    }

    fn ask(&self, request: Request) -> Asking {
        let answers = self.answers.clone();
        let asked = tokio::task::spawn_blocking(move || {
            // One question at a time.
            let mut answers = answers.lock().unwrap();
            eprint!("It wants {}. Yes? (Enter or n) ", about(&request));
            let mut line = String::new();
            let read = stdin().read_line(&mut line);
            let is_yes = matches!(read, Ok(1..)) && line.trim().is_empty();
            let verdict = if is_yes { Verdict::Yes } else { Verdict::No };
            answers.insert(about(&request), verdict);
            verdict
        });
        Box::pin(async { asked.await.unwrap_or(Verdict::No) })
    }
}

const INSIDE: &str = "DOMA_ROOM_EXAMPLE";

fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    if std::env::var_os(INSIDE).is_some() {
        return go(&arguments);
    }
    let yes = arguments.first().is_some_and(|a| a == "--yes");
    if yes {
        arguments.remove(0);
    }
    let kind = SocketType::DGRAM;
    let (ours, theirs) = socketpair(AddressFamily::UNIX, kind, SocketFlags::CLOEXEC, None).unwrap();
    fcntl_setfd(&ours, FdFlags::CLOEXEC).unwrap();
    let mut program = Command::new("unshare")
        .args(["--map-current-user", "--keep-caps", "--net", "--mount"])
        .arg(std::env::current_exe().unwrap())
        .args(&arguments)
        .env(INSIDE, "1")
        // The way for the descriptor. The program itself gets an empty input.
        .stdin(Stdio::from(theirs))
        .spawn()
        .expect("unshare");
    let gate = Terminal {
        yes,
        answers: Arc::default(),
    };
    let _net = run(
        receive(&ours),
        Medium::Ip,
        Arc::new(gate),
        Options::default(),
    )
    .unwrap();
    let status = program.wait().unwrap();
    std::process::exit(status.code().unwrap_or(1));
}

/// In the room.
fn go(arguments: &[String]) {
    let device = inside::set_up("room0").expect("the network of the room");
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut message = SendAncillaryBuffer::new(&mut space);
    let all = [device.as_fd()];
    message.push(SendAncillaryMessage::ScmRights(&all));
    sendmsg(
        stdin(),
        &[IoSlice::new(b".")],
        &mut message,
        SendFlags::empty(),
    )
    .unwrap();
    // Whoever asks `nscd` goes around the room.
    let script = r#"
        file=$(mktemp) && printf '%s' "$1" > "$file" && mount --bind "$file" /etc/resolv.conf && rm "$file" || exit 1
        if [ -e /run/nscd ]; then mount -t tmpfs none /run/nscd || exit 1; fi
        shift
        exec "$@""#;
    let error = Command::new("sh")
        .args(["-c", script, "sh", inside::RESOLV_CONF])
        .args(arguments)
        .env_remove(INSIDE)
        .stdin(Stdio::null())
        .exec();
    panic!("{error}");
}

fn receive(from: &OwnedFd) -> OwnedFd {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut message = RecvAncillaryBuffer::new(&mut space);
    let mut byte = [0];
    let flags = RecvFlags::CMSG_CLOEXEC;
    recvmsg(from, &mut [IoSliceMut::new(&mut byte)], &mut message, flags).unwrap();
    for message in message.drain() {
        if let RecvAncillaryMessage::ScmRights(mut all) = message {
            return all.next().unwrap();
        }
    }
    panic!("the room has no network");
}
