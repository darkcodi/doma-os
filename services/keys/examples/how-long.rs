//! How long a password takes on this computer: `how-long [MiB] [rounds]`. On the ThinkPad T460s, it has to stay under a second.

use argon2::{Algorithm, Argon2, Params, Version};
use std::time::Instant;

fn main() {
    let number = |place, or| {
        std::env::args()
            .nth(place)
            .and_then(|n| n.parse().ok())
            .unwrap_or(or)
    };
    let (memory, rounds): (u32, u32) = (number(1, 64), number(2, 3));
    for _ in 0..5 {
        let begun = Instant::now();
        let params = Params::new(memory * 1024, rounds, 1, Some(32)).unwrap();
        let mut key = [0; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(b"amber", b"0123456789abcdef", &mut key)
            .unwrap();
        println!(
            "{memory} MiB, {rounds} rounds: {} ms",
            begun.elapsed().as_millis()
        );
    }
}
