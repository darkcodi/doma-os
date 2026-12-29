use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use doma_build_engine::Config;
use doma_build_server::{BuildMode, PORT, Service, State};
use rustix::net::{AddressFamily, SocketFlags, SocketType, bind, listen, socket_with, sockopt};
use std::io::Write;
use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6, TcpListener};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr as UnixAddr, UnixDatagram};

#[derive(Parser)]
#[command(about = "Build Rust projects on this or another Doma computer")]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Serve Rust builds until this process stops.
    Serve {
        #[arg(long)]
        listen: Option<SocketAddr>,
        #[arg(long, default_value_t = 0)]
        parallel: usize,
        #[arg(long, default_value_t = 0)]
        processors: usize,
        /// Use an installed mold linker for compatible development builds.
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, num_args = 0..=1, default_missing_value = "true")]
        mold: bool,
    },
    /// Start the server and keep it enabled across sign-ins.
    Enable {
        /// Also accept jobs from paired computers on the network.
        #[arg(long)]
        incoming: bool,
    },
    /// Stop the server and leave it off.
    Disable,
    /// Pair by IP address and one-time code, including on Tailscale.
    Connect {
        address: String,
        #[arg(long)]
        code: String,
    },
    /// Make a single-use pairing code valid for ten minutes.
    Code,
    /// Build locally again.
    Disconnect,
    /// Say which computer handles builds.
    Status,
    /// Exit successfully only if the build server should handle this command.
    Active {
        /// If supplied after --, check that Cargo invocation too.
        #[arg(last = true)]
        args: Vec<std::ffi::OsString>,
    },
    /// Show build history and active requests as JSON.
    History,
    /// Show a single build's timing report as JSON.
    Report { id: String },
    /// Read the compiler and test log.
    Log { id: String },
    /// Stop a queued or running build.
    Cancel { id: String },
}

// The PC may have IPv6 sockets set to accept IPv6 only by default. The
// Tailscale address on the laptop is usually an IPv4 address.
fn both_families(address: SocketAddrV6) -> std::io::Result<TcpListener> {
    let socket = socket_with(
        AddressFamily::INET6,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )?;
    sockopt::set_ipv6_v6only(&socket, false)?;
    sockopt::set_socket_reuseaddr(&socket, true)?;
    bind(&socket, &address)?;
    listen(&socket, 128)?;
    Ok(socket.into())
}

// A successful exec of the environment wrapper does not mean that the PC
// can take builds yet. Let systemctl report a failed bind to Control Panel.
fn ready() -> std::io::Result<()> {
    if let Some(name) = std::env::var_os("NOTIFY_SOCKET") {
        let address = match name.as_encoded_bytes().strip_prefix(b"@") {
            Some(name) => UnixAddr::from_abstract_name(name)?,
            None => UnixAddr::from_pathname(name)?,
        };
        UnixDatagram::unbound()?.send_to_addr(b"READY=1", &address)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args = Cli::parse();
    let state = State::discover()?;
    match args.action {
        Action::Serve {
            listen,
            parallel,
            processors,
            mold,
        } => {
            let settings = state.settings()?;
            anyhow::ensure!(
                listen.is_some() || settings.serving(),
                "Build server is disabled."
            );
            let local = if listen.is_none() {
                Some(state.local_listener()?)
            } else {
                None
            };
            let service = Service::new(
                state,
                Config {
                    parallel: if parallel == 0 {
                        settings.limits.parallel
                    } else {
                        parallel
                    },
                    processors,
                    mold,
                    ..Config::default()
                },
            )?;
            let listener = match listen {
                Some(address) => Some(TcpListener::bind(address)?),
                None if settings.incoming => Some(
                    both_families(SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, PORT, 0, 0))
                        .or_else(|_| TcpListener::bind(("0.0.0.0", PORT)))?,
                ),
                None => None,
            };
            if let Some(listener) = &listener {
                println!("{}", listener.local_addr()?);
            }
            std::io::stdout().flush()?;
            ready().context("Cannot tell the service manager the build server is ready")?;
            service.serve_on(listener, local)?;
        }
        Action::Enable { incoming } => {
            let mut settings = state.settings()?;
            settings.enabled = true;
            settings.incoming |= incoming;
            state.set_settings(&settings)?;
        }
        Action::Disable => state.set_enabled(false)?,
        Action::Connect { address, code } => {
            let server = state.connect(&address, Some(&code))?;
            println!("{} ({})", server.name, server.address);
        }
        Action::Code => println!("{}", state.pairing_code()?),
        Action::Disconnect => state.disconnect()?,
        Action::Status => {
            println!(
                "Build server is {}.",
                if state.enabled() { "enabled" } else { "off" }
            );
            let settings = state.settings()?;
            match settings.mode {
                BuildMode::Remote if settings.enabled => {
                    let server = state
                        .remote()?
                        .context("Add a remote build server first.")?;
                    println!("Remote builds on {} ({}).", server.name, server.address);
                }
                BuildMode::Local if settings.enabled => {
                    println!("Builds use the local build server.")
                }
                _ => println!("Cargo runs normally on this computer."),
            }
            if settings.enabled && settings.incoming {
                println!("Paired computers can send builds here.");
            }
        }
        Action::Active { args } => {
            if !args.is_empty() && !doma_build_server::builds_remotely(&args) {
                std::process::exit(1)
            }
            // The queue must distinguish an inactive client from damaged
            // settings. Only the first case may start a local build.
            match doma_build_server::active(&state) {
                Ok(true) => (),
                Ok(false) => std::process::exit(1),
                Err(error) => {
                    eprintln!("error: {error:#}");
                    std::process::exit(101)
                }
            }
        }
        Action::History => println!("{}", serde_json::to_string_pretty(&state.history()?)?),
        Action::Report { id } => {
            let record = state
                .history()?
                .into_iter()
                .find(|r| r.id == id)
                .context("Build not found.")?;
            println!("{}", serde_json::to_string_pretty(&record)?);
        }
        Action::Log { id } => print!("{}", state.log(&id)?),
        Action::Cancel { id } => state.cancel(&id)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpStream};

    #[test]
    fn the_ipv6_listener_also_accepts_ipv4_addresses() -> Result<()> {
        let address = Ipv4Addr::LOCALHOST;
        let listener = match both_families(SocketAddrV6::new(address.to_ipv6_mapped(), 0, 0, 0)) {
            Err(e) if e.raw_os_error() == Some(libc::EAFNOSUPPORT) => return Ok(()),
            other => other?,
        };
        let peer = TcpStream::connect((address, listener.local_addr()?.port()))?;
        let (_, from) = listener.accept()?;
        assert_eq!(from.ip().to_canonical(), peer.local_addr()?.ip());
        Ok(())
    }
}
