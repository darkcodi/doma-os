//! SSH keys, as far as Control Panel has to know them: what to call one.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256};

/// `SHA256:…` as `ssh-keygen -l` prints it, from a line such as `ssh-ed25519 AAAA… amber@desktop`.
pub fn fingerprint(public: &str) -> Option<String> {
    let blob = public.split_whitespace().nth(1)?;
    let blob = STANDARD.decode(blob).ok()?;
    Some(format!(
        "SHA256:{}",
        STANDARD_NO_PAD.encode(Sha256::digest(blob))
    ))
}

/// Beginning and end are enough to tell two keys apart: `SHA256:m3Yt…9wQa`.
pub fn short(fingerprint: &str) -> String {
    let (kind, hash) = fingerprint.split_once(':').unwrap_or(("", fingerprint));
    let chars: Vec<char> = hash.chars().collect();
    if chars.len() <= 9 {
        return fingerprint.into();
    }
    let start: String = chars[..4].iter().collect();
    let end: String = chars[chars.len() - 4..].iter().collect();
    format!("{kind}:{start}…{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_fingerprint_as_ssh_keygen() {
        // From `ssh-keygen -lf`, for a key whose bytes are 1 to 32.
        let key = crate::testing::PUBLIC_KEY;
        let print = fingerprint(key).unwrap();
        assert_eq!(print, "SHA256:mKqU+0K8OhKmA8bBQi9Rz0Q5l7/g160hIP+rJYSTNj4");
        assert_eq!(short(&print).chars().count(), "SHA256:".len() + 9);
        assert_eq!(fingerprint("nonsense"), None);
        assert_eq!(fingerprint("ssh-ed25519 !!!"), None);
        assert_eq!(short("SHA256:abc"), "SHA256:abc");
    }
}
