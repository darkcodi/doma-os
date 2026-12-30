//! The name of a server whose key is known.

use aws_lc_rs::hmac;
use base64::{Engine, engine::general_purpose::STANDARD};

/// As GitHub publishes it, <https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints>.
const WELL_KNOWN: [(&str, &str); 1] = [(
    "github.com",
    "AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
)];

/// The names that this server has in `known_hosts`. OpenSSH can keep names as checksums, and then only `guess` can be found, which is
/// what the program itself says.
///
/// Any program may write to that file. Whoever adds a wrong name there gets a signature that is only good at the server with that key,
/// so nothing is lost by it but the right words. Names that this file doesn't decide come first.
pub fn names(key: &[u8], known_hosts: &str, guess: Option<&str>) -> Vec<String> {
    let encoded = STANDARD.encode(key);
    let well_known = WELL_KNOWN.iter().filter(|(_, key)| *key == encoded);
    let mut names: Vec<String> = well_known.map(|(name, _)| (*name).into()).collect();
    if !names.is_empty() {
        return names;
    }
    for line in known_hosts.lines() {
        let mut words = line.split_whitespace();
        let (Some(hosts), Some(_), Some(known)) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        if known != encoded || hosts.starts_with(['#', '@']) {
            continue;
        }
        for host in hosts.split(',') {
            let name = match host.strip_prefix("|1|") {
                Some(sums) => guess
                    .filter(|guess| is_sum_of(sums, guess))
                    .map(str::to_owned),
                None => (!host.contains(['*', '?', '!'])).then(|| host.to_owned()),
            };
            names.extend(name.filter(|name| !names.contains(name)));
        }
    }
    names
}

fn is_sum_of(sums: &str, name: &str) -> bool {
    let check = || {
        let (salt, sum) = sums.split_once('|')?;
        let (salt, sum) = (STANDARD.decode(salt).ok()?, STANDARD.decode(sum).ok()?);
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &salt);
        hmac::verify(&key, name.as_bytes(), &sum).ok()
    };
    check().is_some()
}
