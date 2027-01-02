//! A remembered Yes must let the request that prompted it finish.
//! Keep the two address lists separate, even if they contain the same text.

use doma_permissions::{Address, App, Kind, Level, Pattern};
use std::collections::BTreeMap;

pub(super) fn kept(old: &App, new: &App) -> bool {
    [Kind::Internet, Kind::Home]
        .into_iter()
        .all(|kind| old.level(kind) == new.level(kind) || new.level(kind) == Level::Yes)
        && only_grants(&old.addresses, &new.addresses)
        && only_grants(&old.at_home, &new.at_home)
}

// Adding an allow rule cannot turn an earlier Yes into No, even for
// overlapping wildcards. Reject deletions, changes of lifetime and
// ambiguous answers. The time of last use does not change a grant.
fn only_grants(old: &[Address], new: &[Address]) -> bool {
    let mut left = BTreeMap::new();
    for line in new {
        if !Pattern::read(&line.address).is_ok_and(|name| name.to_string() == line.address)
            || left.insert(&line.address, line).is_some()
        {
            return false;
        }
    }
    for past in old {
        let Some(now) = left.remove(&past.address) else {
            return false;
        };
        if past.until_closed != now.until_closed || (past.allow && !now.allow) {
            return false;
        }
    }
    left.values().all(|line| line.allow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_yes_can_only_add_access_in_its_own_list() {
        let mut app = App::default();
        let mut changed = app.clone();
        let yes = Address {
            address: "site.example".into(),
            allow: true,
            last_used: None,
            until_closed: false,
        };
        changed.addresses.push(yes.clone());
        assert!(kept(&app, &changed));
        assert!(!kept(&changed, &app));
        app.at_home.push(yes.clone());
        assert!(!kept(&app, &changed));
        assert!(!kept(&changed, &app));
        app = changed.clone();
        changed.addresses[0].last_used = Some(1);
        assert!(kept(&app, &changed));
        changed.addresses[0].allow = false;
        assert!(!kept(&app, &changed));
        assert!(kept(&changed, &app));
        changed.addresses.push(yes);
        assert!(!kept(&app, &changed));
        for kind in [Kind::Internet, Kind::Home] {
            changed = app.clone();
            changed.levels.insert(kind, Level::Yes);
            assert!(kept(&app, &changed));
            assert!(!kept(&changed, &app));
        }
    }
}
