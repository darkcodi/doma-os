//! A sender can choose the name but never instruct Mail to reach a local
//! service. Check the exact socket addresses handed to the TLS connector.

use std::net::IpAddr;

use doma_permissions::{Place, at_home_by_name, place};
use ureq::{
    Error,
    config::Config,
    http::Uri,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::NextTimeout,
    },
};
use url::Url;

pub(super) fn parse(source: &str) -> Option<Url> {
    if source.len() > 4096 || source.contains(['\\', '\r', '\n', '\t', '\0']) {
        return None;
    }
    let (scheme, rest) = source.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if !scheme.eq_ignore_ascii_case("https") || authority.is_empty() || authority.contains('@') {
        return None;
    }
    let mut url = Url::parse(source).ok()?;
    let domain = url.domain()?;
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || domain.len() > 253
        || domain.split('.').any(|label| {
            !(1..=63).contains(&label.len())
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || at_home_by_name(domain)
        || domain.ends_with(".localhost")
        || domain.ends_with(".onion")
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

#[derive(Debug)]
pub(super) struct Public;

impl Resolver for Public {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        let addresses = DefaultResolver::default().resolve(uri, config, timeout)?;
        let local = local_networks().map_err(|_| Error::HostNotFound)?;
        // No second lookup between this check and connect. Reject a mixed
        // answer as a whole, even if the first address would have worked.
        if addresses
            .iter()
            .any(|addr| addr.port() != 443 || !public(addr.ip(), &local))
        {
            return Err(Error::HostNotFound);
        }
        Ok(addresses)
    }
}

fn local_networks() -> nix::Result<Vec<(IpAddr, u8)>> {
    Ok(nix::ifaddrs::getifaddrs()?
        .filter_map(|interface| {
            let a = interface.address?;
            let mask = interface.netmask?;
            if let Some(a) = a.as_sockaddr_in() {
                let mask = mask.as_sockaddr_in()?.ip().to_bits();
                Some((IpAddr::V4(a.ip()), mask.leading_ones() as u8))
            } else {
                let mask = mask.as_sockaddr_in6()?.ip().to_bits();
                Some((
                    IpAddr::V6(a.as_sockaddr_in6()?.ip()),
                    mask.leading_ones() as u8,
                ))
            }
        })
        .collect())
}

pub(super) fn public(ip: IpAddr, local: &[(IpAddr, u8)]) -> bool {
    if place(ip, local) != Place::Internet {
        return false;
    }
    // Keep special-purpose, documentation and tunnel prefixes out too.
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_documentation()
                && !matches!(
                    v4.octets(),
                    [192, 0, 0, _] | [192, 88, 99, _] | [198, 18..=19, _, _]
                )
        }
        IpAddr::V6(v6) => {
            let parts = v6.segments();
            (0x2000..=0x3fff).contains(&parts[0])
                && !matches!(
                    parts,
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0x0fff, ..]
                )
        }
    }
}
