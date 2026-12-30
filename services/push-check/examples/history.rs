//! Looks through the whole history of repositories, without any limit, and prints what it finds without the keys. For a look at false
//! alarms:
//!
//! `tests/queue.sh cargo run --release -p doma-push-check --example history -- REPOSITORY...`

use doma_push_check::{git::Git, leaving::Leaving, look};
use std::path::Path;
use std::time::{Duration, Instant};

fn main() {
    for folder in std::env::args().skip(1) {
        // A bare one is only the folder that is `.git` elsewhere.
        let own = Path::new(&folder).join(".git");
        let own = if own.exists() {
            own
        } else {
            folder.clone().into()
        };
        let git = Git::at(Path::new("git"), &own);
        let head = git
            .line(&["rev-list", "--all", "--max-count=1"])
            .expect("a repository with commits");
        let leaving = Leaving {
            new: vec![head],
            ..Leaving::default()
        };
        let limits = look::Limits {
            commits: 100_000_000,
            bytes: u64::MAX,
            time: Duration::MAX,
        };
        let start = Instant::now();
        let looked = look::look(&git, &leaving, &limits).expect("Git reads its own commits");
        for key in &looked.keys {
            let at = &key.places[0];
            println!(
                "{:?}\t{}\t{}:{}\t{}\t{}",
                key.sure,
                key.kind.name(),
                String::from_utf8_lossy(&at.path),
                at.line,
                &at.commit[..8],
                key.shown
            );
        }
        eprintln!(
            "{folder}: {} keys in {:?}",
            looked.keys.len(),
            start.elapsed()
        );
    }
}
