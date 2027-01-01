use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use doma_build_engine::Config;
use doma_build_server::{BuildMode, Limits, PORT, Service, StartCancelled, State};
use rustix::net::{AddressFamily, SocketFlags, SocketType, bind, listen, socket_with, sockopt};
use std::io::Write;
use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6, TcpListener};
use std::os::fd::AsFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr as UnixAddr, UnixDatagram};
use std::path::PathBuf;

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
    /// Start the server and keep it enabled across sign-ins. The first time, this downloads the compiler and its tools.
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
    /// What doma-room runs for one build in the room of an app, with the line to it as standard input.
    #[command(hide = true)]
    ForRoom {
        #[arg(long)]
        app: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        offline: bool,
    },
    /// What doma-build-tools.service runs.
    #[command(hide = true)]
    GetTools {
        #[arg(long)]
        nix: PathBuf,
        #[arg(long)]
        from: PathBuf,
    },
    /// What doma-build-server.service runs before each start.
    #[command(hide = true)]
    RenewTools {
        #[arg(long)]
        from: PathBuf,
    },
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

// systemd expresses CPUQuota as a percentage of one processor. Count the
// machine's processors independently of the previous service quota so raising
// the limit after a restart actually works.
fn quotas(limits: Limits, processors: usize) -> [String; 3] {
    let memory = limits.memory_percent;
    [
        format!("CPUQuota={}%", processors * usize::from(limits.cpu_percent)),
        format!("MemoryHigh={}%", (usize::from(memory) * 9 / 10).max(1)),
        format!("MemoryMax={memory}%"),
    ]
}

fn configure_limits(limits: Limits) -> Result<usize> {
    let processors = std::fs::read_to_string("/proc/stat")?
        .lines()
        .filter(|line| {
            line.strip_prefix("cpu")
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        })
        .count()
        .max(1);
    // Only the installed user unit sets this variable. Standalone servers
    // and isolated tests do not change the desktop's systemd units.
    if let Some(systemctl) = std::env::var_os("DOMA_BUILD_SYSTEMCTL") {
        let result = std::process::Command::new(systemctl)
            .args([
                "--user",
                "set-property",
                "--runtime",
                "doma-build-server.service",
            ])
            .args(quotas(limits, processors))
            .output()
            .context("Cannot apply the processor and memory limits.")?;
        anyhow::ensure!(
            result.status.success(),
            "Could not apply build limits. {}",
            String::from_utf8_lossy(&result.stderr).trim()
        );
    }
    Ok((processors * usize::from(limits.cpu_percent) / 100).max(1))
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
            let processors = if listen.is_none() {
                let available = configure_limits(settings.limits)?;
                if processors == 0 {
                    available
                } else {
                    processors.min(available)
                }
            } else {
                processors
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
                    memory_percent: settings.limits.memory_percent,
                    cache_gib: settings.limits.cache_gib,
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
            if let Err(error) = state.editing()?.enable(incoming) {
                if error.is::<StartCancelled>() {
                    eprintln!("{error}");
                    std::process::exit(130)
                }
                return Err(error);
            }
        }
        Action::Disable => state.editing()?.set_enabled(false)?,
        Action::Connect { address, code } => {
            let server = state.editing()?.connect(&address, Some(&code))?;
            println!("{} ({})", server.name, server.address);
        }
        Action::Code => println!("{}", state.pairing_code()?),
        Action::Disconnect => state.editing()?.disconnect()?,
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
        Action::ForRoom { app, name, offline } => {
            let socket = std::io::stdin().as_fd().try_clone_to_owned()?;
            doma_build_server::for_room(socket.into(), &app, name, offline)?
        }
        Action::GetTools { nix, from } => state.get_tools(&nix, &from)?,
        Action::RenewTools { from } => state.renew_tools(&from)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpStream};

    #[test]
    fn quotas_apply_to_all_workers_and_use_the_entire_machine_as_the_base() {
        let limits = Limits {
            cpu_percent: 25,
            memory_percent: 40,
            ..Limits::default()
        };
        assert_eq!(
            quotas(limits, 8),
            ["CPUQuota=200%", "MemoryHigh=36%", "MemoryMax=40%"]
        );
    }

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
