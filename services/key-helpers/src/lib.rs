//! Three small programs that AWS, Docker and Git start when they need a key that has moved into Doma Keys. What they say is in
//! `crates/loose-keys/src/helpers.rs`, and whether the owner allows it is up to Doma Keys.

use doma_loose_keys::helpers::{Given, Gives, Refused};
use doma_loose_keys::outside::{Entry, Kept, Trouble};
use std::process::ExitCode;

/// Doma Keys, as these programs reach it.
pub struct Vault;

impl Gives for Vault {
    fn give(&mut self, _: &str) -> Result<Option<Given>, Trouble> {
        Err(Trouble::Missing)
    }

    fn keep(&mut self, _: &Entry) -> Result<Kept, Trouble> {
        Err(Trouble::Missing)
    }
}

/// Runs one of the helpers. Its answer is on the standard output, and what went wrong on the other one, where a person sees it.
pub fn run(helper: impl FnOnce(&[String], &mut dyn Gives) -> Result<(), Refused>) -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    match helper(&words, &mut Vault) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("Doma Keys: {why}");
            ExitCode::FAILURE
        }
    }
}
