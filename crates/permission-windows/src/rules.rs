//! What the lists need to know about the answers beyond [`doma_permissions`].

use doma_permissions::{App, Kind, Level};

/// The answer for everything of a kind without a line of its own, without what ends with the app.
pub fn lasting(app: &App, kind: Kind) -> Level {
    if app.everything {
        return Level::Yes;
    }
    app.levels.get(&kind).copied().unwrap_or(kind.at_first())
}

/// Whether an answer for `folder` counts for `path`, too: the same, or something in it.
pub fn covers(folder: &str, path: &str) -> bool {
    match path.strip_prefix(folder.trim_end_matches('/')) {
        Some(rest) => rest.is_empty() || rest.starts_with('/'),
        None => false,
    }
}

/// Whether a line counts for an address: `*.blender.org` for `docs.blender.org`.
pub fn fits(line: &str, address: &str) -> bool {
    match line.strip_prefix("*.") {
        Some(site) => address
            .strip_suffix(site)
            .is_some_and(|front| front.is_empty() || front.ends_with('.')),
        None => line == address,
    }
}

/// The address in what somebody has typed, or pasted from a browser. Whether it is one shows when it is applied.
///
/// ```
/// use doma_permission_windows::rules::address_in;
/// assert_eq!(address_in("https://docs.blender.org/manual?x"), "docs.blender.org");
/// assert_eq!(address_in("192.168.1.20:8080 "), "192.168.1.20");
/// assert_eq!(address_in("2001:db8::1"), "2001:db8::1");
/// ```
pub fn address_in(typed: &str) -> &str {
    let typed = typed.trim();
    let rest = typed.split_once("://").map_or(typed, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    match host.rsplit_once(':') {
        Some((name, port))
            if (!name.contains(':') || name.ends_with(']'))
                && !name.is_empty()
                && port.bytes().all(|c| c.is_ascii_digit()) =>
        {
            name
        }
        _ => host,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_counts_for_what_is_in_it() {
        assert!(covers("~/Documents", "~/Documents/Secret"));
        assert!(covers("~/Documents/", "~/Documents"));
        assert!(!covers("~/Documents", "~/Documents2"));
        assert!(covers("/", "/run/media/stick") && covers("~", "~/Pictures"));
    }

    #[test]
    fn a_star_counts_for_the_site_itself_too() {
        assert!(fits("*.blender.org", "docs.blender.org"));
        assert!(fits("*.blender.org", "blender.org"));
        assert!(!fits("*.a.org", "ba.org") && !fits("a.org", "b.a.org"));
    }

    #[test]
    fn an_address_from_a_browser_is_cut_out() {
        assert_eq!(address_in("http://[::1]:80/x"), "[::1]");
        assert_eq!(address_in("*.blender.org"), "*.blender.org");
        assert_eq!(address_in("a b"), "a b");
    }
}
