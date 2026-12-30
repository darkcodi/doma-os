//! How long a version has to be public before Cargo may choose it. The client says what counts for the project, because the
//! sandbox has none of its settings. Only choosing goes by that. A version in `Cargo.lock` is always taken.

use std::collections::BTreeMap;

pub const GLOBAL: &str = "CARGO_REGISTRY_GLOBAL_MIN_PUBLISH_AGE";
pub const ALLOW: &str = "CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE";
/// All that a job may say about it, as Cargo names it in the environment.
pub const RULES: [&str; 3] = [GLOBAL, "CARGO_REGISTRIES_CRATES_IO_MIN_PUBLISH_AGE", ALLOW];

/// What the sandbox gets. A newer client may say more, and that is left out instead of refused.
pub(crate) fn known(rule: &BTreeMap<String, String>) -> impl Iterator<Item = (&String, &String)> {
    rule.iter().filter(|(name, value)| {
        RULES.contains(&name.as_str())
            && value.len() <= 64
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b' ')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// They become variables of the program that has the network.
    #[test]
    fn a_job_can_only_name_the_age_of_versions() {
        let rule = [
            (GLOBAL, "7 days"),
            (ALLOW, "allow"),
            ("CARGO_REGISTRIES_CRATES_IO_MIN_PUBLISH_AGE", "7\ndays"),
            ("CARGO_HTTP_PROXY", "example"),
            ("PATH", "0"),
        ];
        let rule = rule.map(|(name, value)| (name.into(), value.into()));
        let rule = BTreeMap::from(rule);
        let known: Vec<_> = known(&rule)
            .map(|(name, value)| (&**name, &**value))
            .collect();
        assert_eq!(known, [(GLOBAL, "7 days"), (ALLOW, "allow")]);
    }
}
