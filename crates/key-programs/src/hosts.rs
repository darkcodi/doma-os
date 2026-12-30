//! The name of a server whose key is known.

use aws_lc_rs::hmac;
use base64::{Engine, engine::general_purpose::STANDARD};

/// As GitHub publishes them at <https://api.github.com/meta>.
const WELL_KNOWN: [(&str, &str); 3] = [
    (
        "github.com",
        "AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
    ),
    (
        "github.com",
        "AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=",
    ),
    (
        "github.com",
        "AAAAB3NzaC1yc2EAAAADAQABAAABgQCj7ndNxQowgcQnjshcLrqPEiiphnt+VTTvDP6mHBL9j1aNUkY4Ue1gvwnGLVlOhGeYrnZaMgRK6+PKCUXaDbC7qtbW8gIkhL7aGCsOr/C56SJMy/BCZfxd1nWzAOxSDPgVsmerOBYfNqltV9/hWCqBywINIR+5dIg6JTJ72pcEpEjcYgXkE2YEFXV1JHnsKgbLWNlhScqb2UmyRkQyytRLtL+38TGxkxCflmO+5Z8CSSNY7GidjMIZ7Q4zMjA2n1nGrlTDkzwDCsw+wqFPGQA179cnfGWOWRVruj16z6XyvxvjJwbz0wQZ75XK5tKSb7FNyeIEs4TT4jk+S4dhPeAUC5y+bDYirYgM4GC7uEnztnZyaVWQ7B381AK4Qdrwt51ZqExKbQpTUNn+EjqoTwvqNj4kqx5QUCI0ThS/YkOxJCXmPUWZbhjpCg56i+2aB6CmK2JGhn57K5mj0MNdBXA4/WnwH6XoPWJzK5Nyu2zB3nAZp+S5hpQs+p1vN1/wsjk=",
    ),
];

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
