//! Which answer counts for a folder, and what somebody typed as an address. Paths are as in [`FileRule`]: `~/Pictures`, or absolute
//! outside of Home.

use doma_permissions::{App, FileRule};
use std::path::Path;

/// `~/Pictures`, or the whole path outside of Home. `None` if it isn't text, because no answer can name it.
pub fn short(home: &Path, path: &Path) -> Option<String> {
    let Ok(rest) = path.strip_prefix(home) else {
        return path.to_str().map(String::from);
    };
    Some(match rest.to_str()? {
        "" => "~".into(),
        rest => format!("~/{rest}"),
    })
}

/// Whether an answer for `folder` counts for `path`: the same, or something in it.
pub fn covers(folder: &str, path: &str) -> bool {
    match path.strip_prefix(folder.trim_end_matches('/')) {
        Some(rest) => rest.is_empty() || rest.starts_with('/'),
        None => false,
    }
}

/// The answer that counts for a path: the longest one that fits.
pub fn rule<'a>(app: &'a App, path: &str) -> Option<&'a FileRule> {
    let fitting = app.files.iter().filter(|rule| covers(&rule.path, path));
    fitting.max_by_key(|rule| rule.path.trim_end_matches('/').len())
}

/// Whether an answer for an address counts for another one: `*.blender.org` for `docs.blender.org`.
pub fn fits(rule: &str, address: &str) -> bool {
    match rule.strip_prefix("*.") {
        Some(rest) => {
            address == rule
                || address
                    .strip_suffix(rest)
                    .is_some_and(|front| front.ends_with('.'))
        }
        None => rule == address,
    }
}

/// An address as it was typed or pasted, in the form that the answers have. `None` if it isn't one.
///
/// ```
/// use doma_permission_windows::rules::address;
/// assert_eq!(address("https://Docs.Blender.org/manual"), Some("docs.blender.org".into()));
/// assert_eq!(address("*.blender.org"), Some("*.blender.org".into()));
/// assert_eq!(address("2001:db8::1"), Some("[2001:db8::1]".into()));
/// assert_eq!(address("blender org"), None);
/// ```
pub fn address(typed: &str) -> Option<String> {
    let typed = typed.trim().to_lowercase();
    let rest = typed.split_once("://").map_or(&*typed, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next()?;
    if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
        return Some(format!("[{ip}]"));
    }
    if let Some(inside) = host.strip_prefix('[') {
        let ip: std::net::Ipv6Addr = inside.split_once(']')?.0.parse().ok()?;
        return Some(format!("[{ip}]"));
    }
    // A port doesn't matter here.
    let host = match host.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|c| c.is_ascii_digit()) => host,
        _ => host,
    };
    let host = host.trim_end_matches('.');
    let name = host.strip_prefix("*.").unwrap_or(host);
    let part = |part: &str| {
        let of_a_name = |c: u8| c.is_ascii_alphanumeric() || c == b'-' || c == b'_';
        !part.is_empty()
            && part.len() <= 63
            && part.trim_matches('-') == part
            && part.bytes().all(of_a_name)
    };
    let numbers = name.bytes().all(|c| c.is_ascii_digit() || c == b'.');
    let is_name = name.len() <= 253 && name.split('.').all(part);
    let is_fine = match numbers {
        true => host == name && name.parse::<std::net::Ipv4Addr>().is_ok(),
        false => is_name,
    };
    is_fine.then(|| host.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permissions::May;

    #[test]
    fn the_longest_answer_counts() {
        let rule_for = |path: &str, may| FileRule {
            path: path.into(),
            may,
            is_folder: true,
            last_used: None,
            until_closed: false,
        };
        let app = App {
            files: vec![
                rule_for("~/Documents/Secret", May::No),
                rule_for("~/Documents", May::Read),
            ],
            ..App::default()
        };
        let may = |path: &str| rule(&app, path).map(|rule| rule.may);
        assert_eq!(may("~/Documents/Secret/diary.txt"), Some(May::No));
        assert_eq!(may("~/Documents/Secrets"), Some(May::Read));
        assert_eq!(may("~/Pictures"), None);
        assert!(covers("/", "/run/media/stick") && covers("~", "~/Pictures"));
    }

    #[test]
    fn paths_are_short_in_home() {
        let short = |path: &str| short(Path::new("/home/ana"), Path::new(path)).unwrap();
        assert_eq!(short("/home/ana/Pictures/sea.png"), "~/Pictures/sea.png");
        assert_eq!(short("/home/ana"), "~");
        assert_eq!(short("/home/anabel/x"), "/home/anabel/x");
    }

    #[test]
    fn what_is_no_address_is_refused() {
        for bad in [
            "",
            " ",
            "*",
            "*.",
            ".",
            "a b",
            "a..b",
            "-",
            "a.-b",
            "1.2.3",
            "300.1.1.1",
            "*.1.2.3.4",
            "[::1",
            "a\nb.org",
            "bü.de",
        ] {
            assert_eq!(address(bad), None, "{bad:?}");
        }
        assert_eq!(address("192.168.1.20:8080"), Some("192.168.1.20".into()));
        assert_eq!(address("printer"), Some("printer".into()));
        assert_eq!(address("http://[::1]:80/x"), Some("[::1]".into()));
        assert!(fits("*.blender.org", "docs.blender.org"));
        assert!(!fits("*.blender.org", "blender.org") && !fits("*.a.org", "ba.org"));
    }
}
