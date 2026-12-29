use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use doma_build_engine::Config;
use doma_build_server::{PORT, Service, State};
use std::io::Write;
use std::net::{SocketAddr, TcpListener};

#[derive(Parser)]
#[command(about = "Build Rust projects on another Doma computer")]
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
    Enable,
    /// Stop the server and leave it off.
    Disable,
    /// Pair by Tailscale IP, or by IP and one-time code on another network.
    Connect {
        address: String,
        #[arg(long)]
        code: Option<String>,
    },
    /// Make a single-use pairing code valid for ten minutes.
    Code,
    /// Build locally again.
    Disconnect,
    /// Say which computer handles builds.
    Status,
    /// Exit successfully only if commands should go to another computer.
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
            let service = Service::new(
                state,
                Config {
                    parallel,
                    processors,
                    mold,
                    ..Config::default()
                },
            )?;
            let listener = match listen {
                Some(address) => TcpListener::bind(address)?,
                None => TcpListener::bind(("::", PORT))
                    .or_else(|_| TcpListener::bind(("0.0.0.0", PORT)))?,
            };
            println!("{}", listener.local_addr()?);
            std::io::stdout().flush()?;
            service.serve(listener)?;
        }
        Action::Enable => state.set_enabled(true)?,
        Action::Disable => state.set_enabled(false)?,
        Action::Connect { address, code } => {
            let server = state.connect(&address, code.as_deref())?;
            println!("{} ({})", server.name, server.address);
        }
        Action::Code => println!("{}", state.pairing_code()?),
        Action::Disconnect => state.disconnect()?,
        Action::Status => {
            println!(
                "Build server is {}.",
                if state.enabled() { "enabled" } else { "off" }
            );
            match state.remote()? {
                Some(server) => println!("Remote builds on {} ({}).", server.name, server.address),
                None => println!("Builds run on this computer."),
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
