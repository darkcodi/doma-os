//! Which entries belong to a page.
//!
//! **Only Firefox says where a page is from,** and nothing about it counts that the page says itself. An entry belongs to its host and to
//! everything below: that of `example.org` to `shop.example.org`, too. It never belongs to a name that many share, such as `co.uk` or
//! `github.io`.

/// Where a page is from, taken apart. Only what is encrypted counts, or comes from this computer itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    host: String,
    /// Unless it is the usual one.
    port: Option<u16>,
    is_here: bool,
}

/// How well an entry belongs to a page. The best one first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fits {
    /// The same host.
    Exactly,
    /// A host above it. The list names that.
    Above,
}

/// `shop.example` and its port, from an address or only a name.
fn parts(address: &str) -> Option<(Option<&str>, String, Option<u16>)> {
    let address = address.trim();
    let (scheme, rest) = match address.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        None => (None, address),
    };
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let rest = &rest[..end];
    let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    // `[::1]:8080`
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') && !port.is_empty() => {
            (host, Some(port.parse().ok()?))
        }
        _ => (rest, None),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let fits = |c: char| c.is_alphanumeric() || "-._[]:".contains(c);
    // The longest name that there can be.
    let is_name = (1..=253).contains(&host.len()) && host.chars().all(fits);
    is_name.then_some((scheme, host, port))
}

fn is_here(host: &str) -> bool {
    let four: Option<std::net::Ipv4Addr> = host.parse().ok();
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "[::1]"
        || four.is_some_and(|address| address.is_loopback())
}

fn is_number(host: &str) -> bool {
    host.starts_with('[') || host.parse::<std::net::Ipv4Addr>().is_ok()
}

/// A name that somebody can have for themselves, such as `example.org`, and not `co.uk`. A name without a dot, such as that of a printer, isn't
/// one, so nothing below it counts.
fn is_somebodys(host: &str) -> bool {
    psl::domain_str(host).is_some()
}

impl Site {
    /// `None` for a page that gets nothing: one that isn't encrypted, a file, and a frame whose origin nobody knows.
    pub fn of(origin: &str) -> Option<Site> {
        let (scheme, host, port) = parts(origin)?;
        let is_here = is_here(&host);
        let usual = match scheme? {
            "https" => 443,
            "http" if is_here => 80,
            _ => return None,
        };
        let port = port.filter(|port| *port != usual);
        Some(Site {
            host,
            port,
            is_here,
        })
    }

    /// `shop.example`, as the first line of the list has it.
    pub fn name(&self) -> String {
        match self.port {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }

    /// The same without `www.`, for a new entry and for *Not for this site*.
    pub fn short_name(&self) -> String {
        let name = self.name();
        name.strip_prefix("www.")
            .filter(|rest| rest.contains('.'))
            .map_or(name.clone(), Into::into)
    }

    /// Whether an entry with this website belongs here.
    pub fn fits(&self, website: &str) -> Option<Fits> {
        let (scheme, own, port) = parts(website)?;
        let usual = |port: &u16| *port != 443 && *port != 80;
        let port = port.filter(usual);
        // Each program on this computer has a port of its own, and one of them could be anybody's.
        if self.is_here {
            let is_same = own == self.host && port == self.port;
            return is_same.then_some(Fits::Exactly);
        }
        if port.is_some() && port != self.port
            || scheme.is_some_and(|scheme| scheme.contains("ssh"))
        {
            return None;
        }
        if own == self.host {
            return Some(Fits::Exactly);
        }
        if is_number(&self.host) || is_number(&own) {
            return None;
        }
        let bare = |host: &str| {
            let rest = host.strip_prefix("www.").filter(|rest| is_somebodys(rest));
            rest.map_or(host.to_owned(), Into::into)
        };
        let own = bare(&own);
        if own == bare(&self.host) {
            return Some(Fits::Exactly);
        }
        let below = self.host.strip_suffix(&own)?.strip_suffix('.')?;
        (!below.is_empty() && is_somebodys(&own)).then_some(Fits::Above)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fits(origin: &str, website: &str) -> Option<Fits> {
        Site::of(origin)?.fits(website)
    }

    #[test]
    fn an_entry_belongs_to_its_host_and_what_is_below() {
        use Fits::*;
        for (origin, website, result) in [
            (
                "https://shop.example",
                "https://shop.example/login",
                Some(Exactly),
            ),
            ("https://shop.example", "shop.example", Some(Exactly)),
            (
                "https://SHOP.example.",
                "https://sam@Shop.Example:443",
                Some(Exactly),
            ),
            ("https://www.npmjs.com", "npmjs.com", Some(Exactly)),
            ("https://npmjs.com", "https://www.npmjs.com/", Some(Exactly)),
            ("https://shop.example.org", "example.org", Some(Above)),
            ("https://example.org", "shop.example.org", None),
            ("https://badexample.org", "example.org", None),
            ("https://example.org.evil.example", "example.org", None),
            ("https://mail.example.org", "shop.example.org", None),
            // Names that many share.
            ("https://shop.co.uk", "co.uk", None),
            ("https://evil.github.io", "github.io", None),
            ("https://evil.github.io", "sam.github.io", None),
            ("https://a.www.com", "www.com", Some(Above)),
            ("https://nas", "nas", Some(Exactly)),
            ("https://a.nas", "nas", None),
            // Another port is only the same if the entry names none.
            (
                "https://shop.example:8443",
                "https://shop.example",
                Some(Exactly),
            ),
            ("https://shop.example", "https://shop.example:8443", None),
            // Not encrypted.
            ("http://shop.example", "shop.example", None),
            ("null", "null", None),
            ("", "", None),
            ("file:///home/sam/x.html", "x", None),
            // This computer.
            (
                "http://localhost:3000",
                "http://localhost:3000/login",
                Some(Exactly),
            ),
            ("http://localhost:3000", "http://localhost:4000", None),
            ("http://localhost:3000", "localhost", None),
            ("http://localhost", "localhost", Some(Exactly)),
            ("http://a.localhost", "localhost", None),
            ("http://127.0.0.1:80", "127.0.0.1", Some(Exactly)),
            ("http://[::1]:3000", "http://[::1]:3000", Some(Exactly)),
            ("https://10.0.0.1", "0.0.1", None),
            // The entry of an SSH key is for another program.
            ("https://github.com", "ssh://github.com", None),
            // Signs that look like others stay what they are.
            ("https://xn--shp-tna.example", "shop.example", None),
        ] {
            assert_eq!(fits(origin, website), result, "{origin} {website}");
        }
    }

    #[test]
    fn a_site_has_a_name_for_people() {
        let name = |origin| Site::of(origin).map(|site| (site.name(), site.short_name()));
        let both = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(
            name("https://www.npmjs.com"),
            both("www.npmjs.com", "npmjs.com")
        );
        assert_eq!(name("https://www.com"), both("www.com", "www.com"));
        assert_eq!(
            name("http://localhost:3000"),
            both("localhost:3000", "localhost:3000")
        );
        assert_eq!(name("https://a b"), None);
    }
}
