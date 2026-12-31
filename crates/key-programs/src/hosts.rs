//! Servers whose keys are built in, by their checksums. Every program of the owner can write any name into `known_hosts`, so such a name
//! never comes from there.

type Host = (&'static str, &'static [&'static str]);

/// GitHub publishes them at <https://api.github.com/meta>, GitLab and Codeberg in their documentation. Compared with what the servers say on
/// 30 December 2026. If one of them gets another key, a window says *a server* until Doma knows it, and offers only **Once**.
const WELL_KNOWN: [Host; 3] = [
    (
        "github.com",
        &[
            "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU",
            "SHA256:p2QAMXNIC1TJYWeIOttrVc98/R1BUFWu3/LiyKgUfQM",
            "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s",
        ],
    ),
    (
        "gitlab.com",
        &[
            "SHA256:eUXGGm1YGsMAS7vkcx6JOJdOGHPem5gQp4taiCfCLB8",
            "SHA256:GPQejtZppT30ZIAkUg/zDhPJ8CDF7Zrn7bBE0EJO+co",
            "SHA256:HbW3g8zUjNSksFbqTiUWPWg2Bq1x8xdGUrliXFzSnUw",
            "SHA256:ROQFvPThGrW4RuWLoL9tq9I9zJ42fK4XywyRtbOz/EQ",
        ],
    ),
    (
        "codeberg.org",
        &[
            "SHA256:mIlxA9k46MmM6qdJOdMnAQpzGxF4WIVVL+fj+wZbw0g",
            "SHA256:T9FYDEHELhVkulEKKwge5aVhVTbqCW0MIRwAfpARs/E",
            "SHA256:6QQmYi4ppFS4/+zSZ5S4IU+4sa6rwvQ4PbhCtPEBekQ",
        ],
    ),
];

/// The name of the server with this key: `github.com`.
pub fn named(checksum: &str) -> Option<&'static str> {
    let mut hosts = WELL_KNOWN.iter();
    let host = hosts.find(|(_, keys)| keys.contains(&checksum));
    host.map(|(name, _)| *name)
}

/// Which of them has this name, also for `ssh.github.com` and `[ssh.github.com]:443`. For such a name, only the keys here count.
fn of(host: &str) -> Option<&'static Host> {
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => host,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    WELL_KNOWN.iter().find(|(name, _)| {
        let below = host.strip_suffix(name);
        below.is_some_and(|below| below.is_empty() || below.ends_with('.'))
    })
}

/// Whether `known`, the checksums that somebody has found for this name, may be believed.
pub fn is_built_in(host: &str) -> bool {
    of(host).is_some()
}

/// Whether the server with this key is the one of this name. `known` are the checksums that `known_hosts` has for it.
pub fn is_at(host: &str, known: &[String], checksum: &str) -> bool {
    match of(host) {
        Some((_, keys)) => keys.contains(&checksum),
        None => is_a_name(host) && known.iter().any(|known| known == checksum),
    }
}

/// All keys that the server of this name can have.
pub fn keys<'a>(host: &str, known: &'a [String]) -> Vec<&'a str> {
    match of(host) {
        Some((_, keys)) => keys.to_vec(),
        None => known.iter().map(String::as_str).collect(),
    }
}

/// `gіthub.com` with a letter of another alphabet looks like the real one. DNS has only these.
fn is_a_name(host: &str) -> bool {
    let fits = |byte: u8| byte.is_ascii_alphanumeric() || b".-_:[]%".contains(&byte);
    !host.is_empty() && host.bytes().all(fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GITHUB: &str = "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU";

    #[test]
    fn nobody_else_can_be_called_github() {
        let known = ["SHA256:evil".to_owned()];
        assert_eq!(named(GITHUB), Some("github.com"));
        for host in [
            "github.com",
            "GitHub.com.",
            "ssh.github.com",
            "[ssh.github.com]:443",
        ] {
            assert!(is_built_in(host), "{host}");
            assert!(!is_at(host, &known, "SHA256:evil"), "{host}");
            assert!(is_at(host, &[], GITHUB), "{host}");
            assert_eq!(keys(host, &known).len(), 3);
        }
        for host in ["notgithub.com", "github.com.evil.example", "10.0.0.4"] {
            assert!(is_at(host, &known, "SHA256:evil"), "{host}");
            assert!(!is_at(host, &known, GITHUB), "{host}");
        }
        for host in ["", "gіthub.com", "git hub.com", "x\n"] {
            assert!(!is_at(host, &known, "SHA256:evil"), "{host:?}");
        }
    }
}
