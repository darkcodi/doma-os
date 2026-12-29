//! Where a number leads right now: to this computer, to a device at home, or into the internet.

use crate::netlink::{Leads, Netlink};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// This computer. No app may talk to it.
    Computer,
    /// Everybody at home at once, or a group.
    Everybody,
    Home,
    Internet,
}

/// Asks the kernel for the way to this number. So the addresses count that this computer has at this moment, and its networks.
pub fn place(kernel: &Netlink, ip: IpAddr) -> Place {
    let ip = doma_permissions::canonical(ip);
    if ip.is_multicast() || ip == IpAddr::V4(Ipv4Addr::BROADCAST) {
        return Place::Everybody;
    }
    // Tailscale answers there itself, on this computer.
    let tailscale = [
        IpAddr::V4(Ipv4Addr::new(100, 100, 100, 100)),
        IpAddr::V6(Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0x53)),
    ];
    if tailscale.contains(&ip) {
        return Place::Computer;
    }
    match (doma_permissions::place(ip, &[]), kernel.leads(ip)) {
        (doma_permissions::Place::Computer, _) | (_, Ok(Leads::Here)) => Place::Computer,
        (_, Ok(Leads::Many)) => Place::Everybody,
        // A printer can have an address of the internet, too, and is next to this computer all the same.
        (doma_permissions::Place::Home, Ok(_)) | (_, Ok(Leads::NextTo)) => Place::Home,
        (doma_permissions::Place::Internet, Ok(_)) => Place::Internet,
        (_, Err(why)) => {
            tracing::error!("can't find out where {ip} leads: {why}");
            Place::Computer
        }
    }
}

/// Whether only the network at home knows a name. `endings` are what `/etc/resolv.conf` says for it.
pub fn name_at_home(name: &str, endings: &[String]) -> bool {
    let below = |ending: &String| {
        let front = name.strip_suffix(ending.as_str());
        ending.contains('.') && front.is_some_and(|f| f.is_empty() || f.ends_with('.'))
    };
    doma_permissions::at_home_by_name(name) || endings.iter().any(below)
}

/// The number in a question like `7.2.0.192.in-addr.arpa`: who has this number?
pub fn reversed(name: &str) -> Option<IpAddr> {
    if let Some(front) = name.strip_suffix(".in-addr.arpa") {
        let mut octets = [0; 4];
        let mut parts = front.split('.');
        for octet in octets.iter_mut().rev() {
            *octet = parts.next()?.parse().ok()?;
        }
        return parts
            .next()
            .is_none()
            .then(|| Ipv4Addr::from(octets).into());
    }
    let front = name.strip_suffix(".ip6.arpa")?;
    let mut number = 0u128;
    let mut digits = 0;
    for part in front.rsplit('.') {
        if part.len() != 1 || digits == 32 {
            return None;
        }
        number = number << 4 | u128::from_str_radix(part, 16).ok()?;
        digits += 1;
    }
    (digits == 32).then(|| Ipv6Addr::from(number).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_at_home() {
        let endings = ["tail1.ts.net".to_string(), "com".into()];
        for home in ["printer", "nas.fritz.box", "a.tail1.ts.net", "tail1.ts.net"] {
            assert!(name_at_home(home, &endings), "{home}");
        }
        for away in [
            "example.com",
            "eviltail1.ts.net",
            "tail1.ts.net.example.org",
        ] {
            assert!(!name_at_home(away, &endings), "{away}");
        }
    }

    #[test]
    fn reads_a_number_backwards() {
        let ip = |name: &str| reversed(name).map(|ip| ip.to_string());
        assert_eq!(ip("7.2.0.192.in-addr.arpa").as_deref(), Some("192.0.2.7"));
        let six = format!("1.{}8.b.d.0.1.0.0.2.ip6.arpa", "0.".repeat(23));
        assert_eq!(ip(&six).as_deref(), Some("2001:db8::1"));
        assert_eq!(ip("2.0.192.in-addr.arpa"), None);
        assert_eq!(ip("300.2.0.192.in-addr.arpa"), None);
        assert_eq!(ip("1.0.ip6.arpa"), None);
    }
}
