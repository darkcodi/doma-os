//! Made-up keys for tests, put together while they run. None of them stands in the source, or GitHub would refuse it.

use crate::coding::{base62, bech32_finish, crc32};

pub const WORD: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
pub const BASE64: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub const URL: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
pub const HEX: &str = "0123456789abcdef";
pub const LOWER: &str = "abcdefghijklmnopqrstuvwxyz0123456789";
pub const CAPITAL: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// The same letters for the same seed, always.
pub fn letters(seed: u64, of: &str, long: usize) -> String {
    let of = of.as_bytes();
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5bd1_e995_7b7d_159d;
    let next = || {
        // SplitMix64.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        char::from(of[((z ^ (z >> 31)) % of.len() as u64) as usize])
    };
    std::iter::repeat_with(next).take(long).collect()
}

/// A token of GitHub (`ghp_`) or npm (`npm_`), with the right checksum.
pub fn with_sum(start: &str, seed: u64) -> String {
    let own = letters(seed, WORD, 30);
    let sum = base62(crc32(own.as_bytes()));
    format!(
        "{start}{own}{}",
        std::str::from_utf8(&sum).expect("letters")
    )
}

pub fn github(seed: u64) -> String {
    with_sum(&["gh", "p_"].concat(), seed)
}

pub fn cargo(seed: u64) -> String {
    format!("cio{}", letters(seed, WORD, 32))
}

pub fn aws_id(seed: u64) -> String {
    format!("{}{}", ["AK", "IA"].concat(), letters(seed, CAPITAL, 16))
}

pub fn aws_secret(seed: u64) -> String {
    letters(seed, BASE64, 40)
}

pub fn google(seed: u64) -> String {
    format!("{}{}", ["AI", "za"].concat(), letters(seed, URL, 35))
}

pub fn age(seed: u64) -> String {
    let name = ["AGE-SECRET", "-KEY-"].concat();
    format!(
        "{name}1{}",
        bech32_finish(
            &name,
            letters(seed, "qpzry9x8gf2tvdw0s3jn54khce6mua7l", 52).as_bytes()
        )
    )
}

/// The lines between, for a kind such as `RSA PRIVATE KEY`.
fn block(title: &str, body: &str) -> String {
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).expect("letters"))
        .collect();
    let dashes = "-".repeat(5);
    format!(
        "{dashes}BEGIN {title}{dashes}\n{}\n{dashes}END {title}{dashes}\n",
        lines.join("\n")
    )
}

/// It has the lines of a private key, and nobody can sign with it.
pub fn private_key(seed: u64) -> String {
    block("PRIVATE KEY", &letters(seed, BASE64, 300))
}

/// An SSH key as `ssh-keygen` writes it, as far as anybody can see without using it.
pub fn ssh(seed: u64, locked: bool) -> String {
    // "openssh-key-v1", and then the name of the cipher: none, or aes256-ctr.
    let start = if locked {
        "b3BlbnNzaC1rZXktdjEAAAAACmFlczI1Ni1jdHIAAAAGYmNyeXB0"
    } else {
        "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAAB"
    };
    block(
        "OPENSSH PRIVATE KEY",
        &format!("{start}{}", letters(seed, BASE64, 400)),
    )
}
