//! Whose an address of the internet is.

/// The part of a name that belongs to one owner: `blender.org` of `download.blender.org`, and `ana.github.io` of
/// `www.ana.github.io`. All of it together is `*.blender.org`.
///
/// `None` for a number, for a name that many share, such as `co.uk` or `github.io`, and for one whose end isn't on the
/// [Public Suffix List](https://publicsuffix.org/), such as `printer.lan`. Nothing wider than the name itself is safe there.
pub fn site(name: &str) -> Option<String> {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.parse::<std::net::IpAddr>().is_ok() || name.split('.').any(str::is_empty) {
        return None;
    }
    let domain = psl::domain(name.as_bytes())?;
    domain
        .suffix()
        .is_known()
        .then(|| std::str::from_utf8(domain.as_bytes()).ok())
        .flatten()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::site;

    #[test]
    fn a_site_never_belongs_to_several_owners() {
        for (name, whose) in [
            ("download.blender.org", Some("blender.org")),
            ("Blender.org.", Some("blender.org")),
            ("a.b.example.co.uk", Some("example.co.uk")),
            ("co.uk", None),
            ("www.ana.github.io", Some("ana.github.io")),
            ("github.io", None),
            ("org", None),
            ("printer.lan", None),
            ("printer", None),
            ("203.0.113.7", None),
            ("2001:db8::1", None),
            ("..org", None),
            ("", None),
        ] {
            assert_eq!(site(name).as_deref(), whose, "{name}");
        }
    }
}
