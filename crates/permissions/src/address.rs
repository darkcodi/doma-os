//! Internet addresses and devices at home: how a line in the list is read, and what it counts for.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The address of a line, read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Pattern {
    /// `*`
    Everything,
    /// `*.*.*.*`: everything that an app reaches by its number and not by a name.
    AnyNumber,
    /// `203.0.113.7` or `[2001:db8::1]`
    Number(IpAddr),
    /// `download.blender.org`
    Name(String),
    /// `*.blender.org`: that, and everything in front of it.
    Below(String),
}

impl Pattern {
    /// The error is a sentence for the owner.
    pub fn read(text: &str) -> Result<Pattern, String> {
        let text = text.trim();
        let none = || {
            format!(
                "\"{}\" is no address. One looks like download.blender.org, *.blender.org or 203.0.113.7.",
                shown(text)
            )
        };
        match text {
            "" => return Err("Type an address, such as download.blender.org.".into()),
            "*" => return Ok(Pattern::Everything),
            "*.*.*.*" => return Ok(Pattern::AnyNumber),
            _ => {}
        }
        if let Some(ip) = number(text) {
            return Ok(Pattern::Number(ip));
        }
        let (below, rest) = match text.strip_prefix("*.") {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        if rest.contains('*') {
            return Err(
                "A * can only stand for the whole front part, as in *.blender.org.".into(),
            );
        }
        let name = name(rest).ok_or_else(none)?;
        Ok(match below {
            true => Pattern::Below(name),
            false => Pattern::Name(name),
        })
    }

    /// How exactly this names what an app wants. The line with the most counts. `None`: it is about something else.
    pub(crate) fn fits(&self, name: Option<&str>, ip: Option<IpAddr>) -> Option<usize> {
        match self {
            Pattern::Everything => Some(0),
            Pattern::AnyNumber => (name.is_none() && ip.is_some()).then_some(1),
            Pattern::Number(number) => (ip == Some(*number)).then_some(usize::MAX),
            Pattern::Name(exact) => (name == Some(exact)).then_some(usize::MAX),
            Pattern::Below(site) => {
                let front = name?.strip_suffix(site.as_str())?;
                (front.is_empty() || front.ends_with('.')).then(|| 1 + site.split('.').count())
            }
        }
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Pattern::Everything => f.write_str("*"),
            Pattern::AnyNumber => f.write_str("*.*.*.*"),
            Pattern::Number(IpAddr::V4(ip)) => write!(f, "{ip}"),
            Pattern::Number(IpAddr::V6(ip)) => write!(f, "[{ip}]"),
            Pattern::Name(name) => f.write_str(name),
            Pattern::Below(site) => write!(f, "*.{site}"),
        }
    }
}

/// What somebody typed, short enough for a sentence and without anything that moves the text around.
pub(crate) fn shown(text: &str) -> String {
    let mut short: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(60)
        .collect();
    if text.chars().nth(60).is_some() {
        short.push('…');
    }
    short
}

/// `203.0.113.7`, `2001:db8::1` or the same in brackets.
pub(crate) fn number(text: &str) -> Option<IpAddr> {
    let bare = text
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'));
    let ip = match bare {
        Some(bare) => IpAddr::V6(bare.parse().ok()?),
        None => text.parse().ok()?,
    };
    Some(canonical(ip))
}

/// A name in its one form: lower case, other alphabets as `xn--`, no dot at the end. `None` if no name server knows such a name.
pub(crate) fn name(text: &str) -> Option<String> {
    let text = text.strip_suffix('.').unwrap_or(text);
    let name = idna::domain_to_ascii(text).ok()?;
    let is_label = |label: &str| {
        (1..=63).contains(&label.len())
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    };
    // `127.1`, `0x7f.1` and `2130706433` are numbers in clothes. Nothing that ends like this is a name.
    let last = name.rsplit('.').next()?;
    let hex = last.strip_prefix("0x").unwrap_or("-");
    let is_number = last.bytes().all(|b| b.is_ascii_digit())
        || hex.bytes().all(|b| b.is_ascii_hexdigit());
    (name.len() <= 253 && name.split('.').all(is_label) && !is_number).then_some(name)
}

/// Where a number leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Internet,
    /// **Devices at home**, and everything else that isn't the internet, such as the other computers of Tailscale.
    Home,
    /// This computer itself. No app in a room reaches it, whatever it is allowed.
    Computer,
}

/// The same number in its shortest form: `::ffff:192.0.2.1` is `192.0.2.1`.
pub fn canonical(ip: IpAddr) -> IpAddr {
    ip.to_canonical()
}

/// Where this number leads to. `own`: the addresses of this computer, each with how many bits of it name its network, as
/// `ip address` lists them. A number in one of those networks is at home, also if it could be reached from the internet, which with
/// IPv6 is so for every device.
pub fn place(ip: IpAddr, own: &[(IpAddr, u8)]) -> Place {
    let ip = canonical(ip);
    if own.iter().any(|(mine, _)| canonical(*mine) == ip) {
        return Place::Computer;
    }
    let known = match ip {
        IpAddr::V4(ip) => place_of_four(ip),
        IpAddr::V6(ip) => place_of_six(ip),
    };
    let is_near = known == Place::Internet
        && own
            .iter()
            .any(|(mine, bits)| same_network(canonical(*mine), ip, *bits));
    if is_near { Place::Home } else { known }
}

fn place_of_four(ip: Ipv4Addr) -> Place {
    let [a, b, ..] = ip.octets();
    // On Linux, `0.0.0.0` leads to this computer, too.
    if ip.is_loopback() || a == 0 {
        return Place::Computer;
    }
    let is_shared = a == 100 && (64..128).contains(&b);
    // From 224 on: many receivers at once, and what nobody uses.
    if ip.is_private() || ip.is_link_local() || is_shared || a >= 224 {
        return Place::Home;
    }
    Place::Internet
}

fn place_of_six(ip: Ipv6Addr) -> Place {
    let parts = ip.segments();
    let four = |high: u16, low: u16| {
        let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
        place_of_four(Ipv4Addr::new(a, b, c, d))
    };
    match parts {
        [0, 0, 0, 0, 0, 0, 0, 0 | 1] => Place::Computer,
        // Forms that carry an old number: as they were once written, through a translator, and through a tunnel.
        [0, 0, 0, 0, 0, 0, high, low] => four(high, low),
        [0x64, 0xff9b, 0, 0, 0, 0, high, low] => four(high, low),
        [0x2002, high, low, ..] => four(high, low),
        [0x64, 0xff9b, 1, ..] => Place::Home,
        // Unique local, link-local, site-local, and many receivers at once.
        [first, ..] if first & 0xfe00 == 0xfc00 || first >= 0xfe80 => Place::Home,
        _ => Place::Internet,
    }
}

fn same_network(mine: IpAddr, ip: IpAddr, bits: u8) -> bool {
    let bits = u32::from(bits);
    match (mine, ip) {
        // A shorter one is a tunnel for everything and no home.
        (IpAddr::V4(mine), IpAddr::V4(ip)) if (8..=32).contains(&bits) => {
            (mine.to_bits() ^ ip.to_bits()).checked_shr(32 - bits) == Some(0)
        }
        (IpAddr::V6(mine), IpAddr::V6(ip)) if (48..=128).contains(&bits) => {
            (mine.to_bits() ^ ip.to_bits()).checked_shr(128 - bits) == Some(0)
        }
        _ => false,
    }
}

/// Whether a name can only be that of a device at home, before anybody knows its number.
pub fn at_home_by_name(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    let last = name.rsplit('.').next().unwrap_or(&name);
    !name.contains('.')
        || ["local", "lan", "home", "internal", "localdomain"].contains(&last)
        || name == "fritz.box"
        || name.ends_with(".fritz.box")
        || name.ends_with(".home.arpa")
}

/// Whether a name can only be this computer itself.
pub(crate) fn is_this_computer(name: &str) -> bool {
    name == "localhost" || name.ends_with(".localhost") || name.ends_with(".localdomain")
}

/// The second part of endings like `co.uk`.
const SECOND: [&str; 17] = [
    "ac", "co", "com", "edu", "go", "gob", "gov", "gouv", "govt", "id", "ltd", "mil", "ne", "net",
    "nom", "or", "org",
];
/// Under these, each name belongs to somebody else.
const SHARED: [&str; 36] = [
    "amazonaws.com",
    "appspot.com",
    "azureedge.net",
    "azurewebsites.net",
    "blogspot.com",
    "cloudapp.net",
    "cloudfront.net",
    "codeberg.page",
    "ddns.net",
    "deno.dev",
    "duckdns.org",
    "dyndns.org",
    "firebaseapp.com",
    "fly.dev",
    "github.io",
    "gitlab.io",
    "herokuapp.com",
    "myshopify.com",
    "neocities.org",
    "netlify.app",
    "ngrok-free.app",
    "ngrok.app",
    "ngrok.io",
    "no-ip.org",
    "onrender.com",
    "pages.dev",
    "readthedocs.io",
    "sourceforge.io",
    "surge.sh",
    "trycloudflare.com",
    "tumblr.com",
    "vercel.app",
    "web.app",
    "windows.net",
    "wordpress.com",
    "workers.dev",
];

/// The whole site that a name belongs to: `*.blender.org` for `download.blender.org`, and `*.example.co.uk` for
/// `www.example.co.uk`. `None` for a number, and for a name that is no part of anybody's site.
pub fn site(name: &str) -> Option<String> {
    let name = self::name(name)?;
    let labels: Vec<&str> = name.split('.').collect();
    let two = labels.get(labels.len().checked_sub(2)?..)?;
    let is_shared = SHARED.contains(&two.join(".").as_str());
    let ending = match two[1].len() == 2 && SECOND.contains(&two[0]) || is_shared {
        true => 2,
        false => 1,
    };
    let start = labels.len().checked_sub(ending + 1)?;
    Some(format!("*.{}", labels[start..].join(".")))
}
