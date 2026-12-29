//! Every new computer needs a one-time code, including over Tailscale.
//! Existing Tailscale-only pins still check their original transport.
//! Snow handles the complete Noise handshake, including the optional pairing
//! secret. Neither side sends a project, a name or a command before both keys
//! are known. Only public keys are kept in the other computer's settings.

use crate::state::{Server, State, atomic, computer, millis, private, remove};
use crate::wire::{Wire, frame, put_frame};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use snow::Builder;
use std::ffi::CStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;
use tempfile::NamedTempFile;

const TIMEOUT: Duration = Duration::from_secs(3);
const HELLO: &[u8] = b"Doma Rust builds v1";
const TAIL: u8 = 1;
const CODE: u8 = 2;
const KNOWN: u8 = 3;

impl State {
    /// There is at most one outstanding invitation. Making a new code
    /// invalidates the previous one, as does completing a single pairing.
    pub fn pairing_code(&self) -> Result<String> {
        private(&self.root)?;
        let mut bytes = [0; 16];
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        let code = hex::encode(bytes);
        let _lock = self.exclusive()?;
        atomic(
            &self.root.join("invitation"),
            &serde_json::to_vec(&(millis(), &code))?,
        )?;
        Ok(code)
    }

    fn invitation(&self) -> Result<String> {
        let (time, code): (u64, String) =
            serde_json::from_reader(File::open(self.root.join("invitation"))?)?;
        let now = millis();
        ensure!(
            now >= time && now - time < 600_000,
            "The pairing code expired."
        );
        Ok(code)
    }

    fn exclusive(&self) -> Result<File> {
        let lock = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(self.root.join("pair.lock"))?;
        lock.lock()?;
        Ok(lock)
    }

    fn secret(&self) -> Result<[u8; 32]> {
        private(&self.root)?;
        let file = self.root.join("identity");
        if !file.try_exists()? {
            let _lock = self.exclusive()?;
            if !file.try_exists()? {
                let keys = Builder::new("Noise_XX_25519_ChaChaPoly_BLAKE2s".parse()?)
                    .generate_keypair()?;
                let mut new = NamedTempFile::new_in(&self.root)?;
                new.write_all(&keys.private)?;
                new.persist_noclobber(&file)?;
            }
        }
        fs::read(&file)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("Invalid build identity"))
    }
}

fn timeout(socket: &TcpStream) -> Result<()> {
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    Ok(())
}

fn handshake(
    state: &State,
    mut socket: TcpStream,
    initiate: bool,
    mode: u8,
    code: Option<&str>,
) -> Result<(Wire, String)> {
    let secret = state.secret()?;
    let mut prologue = HELLO.to_vec();
    prologue.push(mode);
    let pattern = if code.is_some() {
        "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s"
    } else {
        "Noise_XX_25519_ChaChaPoly_BLAKE2s"
    };
    let mut builder = Builder::new(pattern.parse()?)
        .local_private_key(&secret)?
        .prologue(&prologue)?;
    if let Some(code) = code {
        let bytes = code
            .as_bytes()
            .try_into()
            .context("The pairing code must contain 32 characters.")?;
        builder = builder.psk(3, bytes)?;
    }
    let mut exchange = if initiate {
        builder.build_initiator()?
    } else {
        builder.build_responder()?
    };
    let mut buffer = [0; 512];
    while !exchange.is_handshake_finished() {
        if exchange.is_my_turn() {
            let count = exchange.write_message(&[], &mut buffer)?;
            put_frame(&mut socket, &buffer[..count])?;
        } else {
            let count = frame(&mut socket, &mut buffer)?;
            exchange.read_message(&buffer[..count], &mut [])?;
        }
    }
    let key = hex::encode(
        exchange
            .get_remote_static()
            .context("Missing build identity")?,
    );
    Ok((Wire::new(socket, exchange.into_transport_mode()?), key))
}

fn dial(
    state: &State,
    address: SocketAddr,
    mode: u8,
    code: Option<&str>,
    via_tail: bool,
) -> Result<(Wire, String)> {
    let mut socket = TcpStream::connect_timeout(&address, TIMEOUT).with_context(|| {
        let check = if via_tail {
            "Check that the PC is on and Tailscale allows incoming connections."
        } else {
            "Check that the PC is on and accepts connections on this port."
        };
        format!("Cannot reach the build server at {address}. {check}")
    })?;
    timeout(&socket)?;
    if via_tail {
        tailscale(&socket).context(
            "Use a Tailscale address from your own account, or enter the server's pairing code.",
        )?;
    }
    socket.write_all(&[mode])?;
    handshake(state, socket, true, mode, code).context(if via_tail {
        "Cannot verify the build server. Check that both computers use the same Tailscale account."
    } else {
        "Cannot verify the build server. Check its address and pairing code."
    })
}

pub(crate) fn pair(state: &State, address: SocketAddr, code: Option<&str>) -> Result<Server> {
    let code = code.context("Enter the one-time code from the build server.")?;
    ensure!(
        code.len() == 32 && code.bytes().all(|b| b.is_ascii_hexdigit()),
        "Enter the 32 characters of the one-time code."
    );
    let (mut wire, key) = dial(state, address, CODE, Some(code), false)?;
    let name: String = wire
        .receive()
        .context("The server did not accept this computer. Check the pairing code.")?;
    ensure!(
        name.len() <= 255 && !name.chars().any(char::is_control),
        "Invalid server name"
    );
    Ok(Server {
        address,
        key,
        name,
        tailscale: false,
    })
}

pub(crate) fn connect(state: &State, server: &Server) -> Result<Wire> {
    let (mut wire, key) = dial(state, server.address, KNOWN, None, server.tailscale)?;
    ensure!(
        key == server.key,
        "The computer at {} has changed. Add the build server again.",
        server.address
    );
    let _: String = wire
        .receive()
        .context("The build server no longer recognizes this computer. Add it again.")?;
    Ok(wire)
}

pub(crate) fn answer(state: &State, mut socket: TcpStream) -> Result<Option<(Wire, String)>> {
    timeout(&socket)?;
    let mut mode = [0];
    socket.read_exact(&mut mode)?;
    let mode = mode[0];
    let code = match mode {
        CODE => Some(state.invitation()?),
        TAIL => bail!("Get a one-time code from the build server before pairing."),
        KNOWN => None,
        _ => bail!("Unknown build protocol"),
    };
    let (mut wire, key) = handshake(state, socket, false, mode, code.as_deref())?;
    let peers = state.root.join("computers");
    let pin = peers.join(&key);
    if mode == KNOWN {
        match fs::read(&pin)?.as_slice() {
            [TAIL] => tailscale(&wire.socket)?,
            [CODE] => (),
            _ => bail!("Unknown build client"),
        }
    } else {
        let _lock = state.exclusive()?;
        if let Some(code) = code {
            ensure!(state.invitation()? == code, "The pairing code has changed.");
            remove(&state.root.join("invitation"))?;
        }
        private(&peers)?;
        atomic(&pin, &[mode])?;
    }
    wire.send(&computer())?;
    Ok((mode == KNOWN).then_some((wire, key)))
}

fn tailscale(socket: &TcpStream) -> Result<()> {
    check_connection(
        socket,
        UnixStream::connect("/run/tailscale/tailscaled.sock")?,
        c"tailscale0",
    )
}

fn check_connection(socket: &TcpStream, mut daemon: UnixStream, name: &CStr) -> Result<()> {
    let local = socket.local_addr()?.ip().to_canonical();
    let remote = socket.peer_addr()?.ip().to_canonical();
    daemon.set_read_timeout(Some(TIMEOUT))?;
    daemon.set_write_timeout(Some(TIMEOUT))?;
    daemon.write_all(b"GET /localapi/v0/status HTTP/1.0\r\nHost: local-tailscaled.sock\r\n\r\n")?;
    let mut response = Vec::new();
    daemon.take(8 * 1024 * 1024).read_to_end(&mut response)?;
    ensure!(
        response.starts_with(b"HTTP/1.0 200 ") || response.starts_with(b"HTTP/1.1 200 "),
        "Cannot check the Tailscale account"
    );
    let boundary = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("Incomplete Tailscale reply")?;
    let status: Value = serde_json::from_slice(&response[boundary + 4..])?;
    ensure!(
        own_device(&status, local, remote),
        "This device is not on your Tailscale account."
    );
    // Only packets from the tunnel can complete the handshake. An ordinary LAN
    // address in the same number range does not prove ownership.
    // SAFETY: socket is live and the NUL-terminated name has the supplied length.
    let result = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            name.as_ptr().cast(),
            name.to_bytes_with_nul().len() as libc::socklen_t,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error()).context("Cannot bind to Tailscale");
    }
    Ok(())
}

fn own_device(status: &Value, local: IpAddr, remote: IpAddr) -> bool {
    let me = &status["Self"];
    let Some(owner) = me["UserID"].as_u64().filter(|n| *n > 0) else {
        return false;
    };
    let own = |device: &Value, address: IpAddr| {
        device["UserID"].as_u64() == Some(owner)
            && device["Expired"] != true
            && device["Tags"].as_array().is_none_or(|tags| tags.is_empty())
            && device["TailscaleIPs"].as_array().is_some_and(|ips| {
                ips.iter()
                    .any(|ip| ip.as_str().and_then(|s| s.parse::<IpAddr>().ok()) == Some(address))
            })
    };
    status["BackendState"] == "Running"
        && own(me, local)
        && status["Peer"]
            .as_object()
            .is_some_and(|peers| peers.values().any(|p| own(p, remote)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::TcpListener;
    use std::thread;
    use tempfile::tempdir;

    #[test]
    fn each_computer_checks_its_local_daemon_and_uses_the_verified_interface() -> Result<()> {
        // Keep the entire exchange, including the kernel device binding, on
        // loopback. Neither end opens the real Tailscale socket.
        let listener = TcpListener::bind("127.0.0.2:0")?;
        let mut laptop = TcpStream::connect(listener.local_addr()?)?;
        let mut pc = listener.accept()?.0;
        for socket in [&laptop, &pc] {
            timeout(socket)?;
            let status = json!({
                "BackendState":"Running",
                "Self":{"UserID":12345678901234567u64,"TailscaleIPs":[socket.local_addr()?.ip()]},
                "Peer":{"nodekey:other":{"UserID":12345678901234567u64,"TailscaleIPs":[socket.peer_addr()?.ip()]}}
            });
            let (local, mut daemon) = UnixStream::pair()?;
            thread::scope(|scope| -> Result<()> {
                let reply = scope.spawn(move || -> Result<()> {
                    daemon.set_read_timeout(Some(TIMEOUT))?;
                    let get =
                        b"GET /localapi/v0/status HTTP/1.0\r\nHost: local-tailscaled.sock\r\n\r\n";
                    let mut query = vec![0; get.len()];
                    daemon.read_exact(&mut query)?;
                    assert_eq!(query, get);
                    write!(
                        daemon,
                        "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{status}\n"
                    )?;
                    Ok(())
                });
                check_connection(socket, local, c"lo")?;
                reply.join().unwrap()
            })?;
        }
        laptop.write_all(b"query")?;
        let mut bytes = [0; 5];
        pc.read_exact(&mut bytes)?;
        assert_eq!(&bytes, b"query");
        pc.write_all(b"reply")?;
        laptop.read_exact(&mut bytes)?;
        assert_eq!(&bytes, b"reply");
        Ok(())
    }

    #[test]
    fn a_tailnet_address_is_never_an_identity() {
        let mut status = json!({"BackendState":"Running",
            "Self":{"UserID":7,"TailscaleIPs":["100.77.0.1"]},
            "Peer":{"pc":{"UserID":7,"TailscaleIPs":["100.77.0.2","fd7a:115c:a1e0::2"]}}});
        let here = "100.77.0.1".parse().unwrap();
        let there = "100.77.0.2".parse().unwrap();
        assert!(own_device(&status, here, there));
        assert!(own_device(
            &status,
            here,
            "fd7a:115c:a1e0::2".parse().unwrap()
        ));
        assert!(!own_device(&status, there, here));
        status["Peer"]["pc"]["UserID"] = json!(8);
        assert!(!own_device(&status, here, there));
        status["Peer"]["pc"]["UserID"] = json!(7);
        status["Peer"]["pc"]["Tags"] = json!(["tag:machine"]);
        assert!(!own_device(&status, here, there));
    }

    #[test]
    fn every_new_pairing_requires_a_code_before_clients_exchange_keys() -> Result<()> {
        let root = tempdir()?;
        let state = State::new(root.path().join("state"), root.path().join("cache"));
        for address in ["100.77.0.1", "127.0.0.1", "192.168.1.1"] {
            let error = state.connect(address, None).unwrap_err();
            assert!(error.to_string().contains("one-time code"));
        }
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut old_client = TcpStream::connect(listener.local_addr()?)?;
        old_client.write_all(&[TAIL])?;
        let result = answer(&state, listener.accept()?.0);
        assert!(result.err().unwrap().to_string().contains("one-time code"));
        assert!(!state.root.exists());
        Ok(())
    }

    #[test]
    fn only_a_paired_computer_can_send_work_and_a_code_works_once() -> Result<()> {
        let root = tempdir()?;
        let state =
            |name: &str| State::new(root.path().join(name), root.path().join(name).join("cache"));
        let pc = state("pc");
        let laptop = state("laptop");
        let stranger = state("other");
        let code = pc.pairing_code()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?.to_string();
        let peer = thread::spawn(move || -> Result<()> {
            for _ in 0..4 {
                if let Ok(Some((mut wire, _))) = answer(&pc, listener.accept()?.0) {
                    let message: String = wire.receive()?;
                    ensure!(message == "x".repeat(200_000));
                    wire.send(&true)?;
                    return Ok(());
                }
            }
            bail!("No paired client arrived")
        });
        let server = laptop.connect(&address, Some(&code))?;
        assert!(stranger.connect(&address, Some(&code)).is_err());
        assert!(connect(&stranger, &server).is_err());
        let mut wire = connect(&laptop, &server)?;
        wire.send(&"x".repeat(200_000))?;
        assert!(wire.receive::<bool>()?);
        peer.join().unwrap()?;
        assert_eq!(laptop.remote()?.unwrap().address, server.address);
        laptop.disconnect()?;
        assert!(laptop.remote()?.is_none());
        Ok(())
    }
}
