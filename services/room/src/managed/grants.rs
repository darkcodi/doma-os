//! A remembered Yes must let the request that prompted it finish.
//! Keep the two address lists separate, even if they contain the same text.

use doma_permissions::{Address, App, Kind, Level, May, Pattern};
use std::collections::BTreeMap;

pub(super) fn kept(old: &App, new: &App) -> bool {
    [Kind::Internet, Kind::Home]
        .into_iter()
        .all(|kind| old.level(kind) == new.level(kind) || new.level(kind) == Level::Yes)
        && only_grants(&old.addresses, &new.addresses)
        && only_grants(&old.at_home, &new.at_home)
        // A fallback Yes no longer names the pinned object. Keep a
        // picker upgrade, but never substitute a temporary grant.
        && old.files.iter().all(|past| {
            past.until_closed || !matches!(past.may, May::Read | May::ReadAndChange)
                || new.files.iter().any(|now| {
                    now.path == past.path
                        && now.is_folder == past.is_folder
                        && !now.until_closed
                        && (now.may == past.may || now.may == May::ReadAndChange)
                })
        })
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

#[test]
fn a_pinned_file_needs_its_own_grant_even_when_the_fallback_is_yes() {
    use doma_permissions::FileRule;
    let mut old = App::default();
    old.levels.insert(Kind::Folders, Level::Yes);
    old.files.push(FileRule {
        path: "~/work".into(),
        may: May::Read,
        is_folder: true,
        until_closed: false,
        last_used: None,
    });
    let mut new = old.clone();
    new.files[0].last_used = Some(2);
    new.files[0].may = May::ReadAndChange;
    assert!(kept(&old, &new));
    assert!(!kept(&new, &old));
    new.files[0].is_folder = false;
    assert!(!kept(&old, &new));
    new.files[0].is_folder = true;
    new.files[0].until_closed = true;
    assert!(!kept(&old, &new));
    new.files.clear();
    assert!(!old.needs_restart(&new));
    assert!(!kept(&old, &new));
}
