//! `doma-watcher`: notices apps that are stuck. The session manager starts it with every session.

use std::process::ExitCode;
use std::time::Duration;

use doma_watcher::timers::hold_signal;
use doma_watcher::watch::{Pace, run};
use tokio::signal::unix::{SignalKind, signal};

fn main() -> ExitCode {
    doma_log::start("info");
    let mut pace = Pace::default();
    // For tests: how many seconds of processor time an app may have, and when programs that start get their timers.
    let seconds: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|n| n.parse().ok())
        .collect();
    if let [budget, settles] = seconds[..] {
        pace.budget = Duration::from_secs(budget);
        pace.settles = Duration::from_secs(settles);
    }
    match start(pace) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn start(pace: Pace) -> Result<(), Box<dyn std::error::Error>> {
    hold_signal()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut end = signal(SignalKind::terminate())?;
        run(pace, async move { _ = end.recv().await }).await?;
        Ok(())
    })
}
