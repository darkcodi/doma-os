//! The `pre-push` hook. See the library.
//!
//! Git starts it as `doma-push-check REMOTE ADDRESS`, and says on its standard input which branches go where.

use doma_push_check::{
    Check, Verdict, git::Git, leaving::Leaving, look::Limits, place::Place, pushing::Pushing,
};
use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    doma_log::start("warn");
    let mut words = std::env::args().skip(1).peekable();
    let mut github = "https://github.com".to_string();
    // Tests have a GitHub of their own.
    if words.next_if(|word| word == "--github").is_some() {
        github = words.next().unwrap_or_default();
    }
    let (Some(remote), Some(address)) = (words.next(), words.next()) else {
        eprintln!("doma-push-check is a hook of Git. It looks for keys in what a push sends away.");
        return ExitCode::from(2);
    };
    let mut lines = String::new();
    // Git waits until all of it is read, or complains about a broken pipe.
    let _ = std::io::stdin().take(1 << 24).read_to_string(&mut lines);
    let pushing = Pushing::find();
    if pushing.is_dry() {
        return ExitCode::SUCCESS;
    }
    let git = Git::of_hook();
    let place = Place::of(&address);
    let leaving = if place.is_here() {
        Leaving::default()
    } else {
        Leaving::from_hook(&lines, &git, &remote, &place)
    };
    let check = Check {
        git: &git,
        place,
        leaving,
        limits: Limits::default(),
        github: &github,
        gone: pushing.ends(),
        is_git_push: true,
    };
    match check.run() {
        Verdict::Go(note) => {
            if let Some(note) = note {
                eprintln!("{note}");
            }
            ExitCode::SUCCESS
        }
        Verdict::Stop(text) => {
            eprint!("{text}");
            ExitCode::FAILURE
        }
    }
}
