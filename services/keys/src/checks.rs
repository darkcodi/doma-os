//! What the owner should look at: weak passwords, the same one twice, leaked ones, and tokens that end soon. And what goes in and out all at
//! once. Package 9.
//!
//! **Everything is compared in here.** What goes out are numbers of entries, and for the leaks five letters of a checksum.

mod leaks;
mod weak;

use crate::core::{Here, Open, id};
use doma_key_programs::keys::tidy;
use doma_keys::{
    About, Bytes, Exported, Hint, How, Id, Kind, NewEntry, Refusal, Reply, Request, field, host,
};
use doma_vault::Entry;
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use std::collections::BTreeMap;

/// A token that ends within so many days is worth a line.
const SOON: i64 = 14;

/// What counts for this computer, with its number. Without what is deleted.
fn entries(open: &Open) -> impl Iterator<Item = (Id, &Entry)> {
    let all = open.vault.entries();
    all.filter(|(_, entry)| entry.deleted().is_none())
        .filter_map(|(path, entry)| Some((id(path)?, entry)))
}

/// The logins with their passwords.
fn passwords(open: &Open) -> impl Iterator<Item = (Id, &Entry, &str)> {
    entries(open)
        .filter(|(_, entry)| Kind::parse(&entry.kind) == Kind::Login)
        .filter_map(|(id, entry)| {
            let password = entry.get(field::PASSWORD).filter(|text| !text.is_empty())?;
            Some((id, entry, password))
        })
}

/// Since when this password counts. The answer about a leak is about this one, and not about the next.
fn since(entry: &Entry) -> Timestamp {
    let time = entry.since(field::PASSWORD).map_or(0, |at| at.time);
    let time = i64::try_from(time).ok();
    let time = time.and_then(|time| Timestamp::from_millisecond(time).ok());
    time.unwrap_or(Timestamp::MAX)
}

/// For **To look at**, the most urgent ones first, without those that the owner has ignored. `core.rs` adds what it knows itself, such as
/// that the words are missing.
pub fn hints(open: &Open, now: Timestamp) -> Vec<Hint> {
    let hint = |id: Id, about| Hint {
        id: Some(id),
        about,
    };
    let not_confirmed = entries(open)
        .filter(|(_, entry)| entry.get(field::NEW_PASSWORD).is_some())
        .map(|(id, _)| hint(id, About::NotConfirmed));
    let mut hints: Vec<Hint> = not_confirmed.collect();

    hints.extend(all_leaks(open));

    let last = now.saturating_add(SignedDuration::from_hours(24 * SOON));
    let last = last.unwrap_or(now).to_zoned_datetime(TimeZone::UTC).date();
    let mut ends: Vec<(Date, Id)> = entries(open)
        .filter_map(|(id, entry)| Some((entry.get(field::ENDS)?.parse().ok()?, id)))
        .filter(|(day, _)| *day <= last)
        .collect();
    ends.sort();
    hints.extend(ends.into_iter().map(|(day, id)| hint(id, About::Ends(day))));

    hints.extend(doubles(open));
    hints.extend(twice(open));
    let weak = passwords(open)
        // Whoever changes a leaked one hears then whether the new one is weak.
        .filter(|(id, entry, password)| {
            weak::is_weak(password) && leaked(open, id, entry).is_none()
        })
        .map(|(id, ..)| hint(id, About::Weak));
    hints.extend(weak);
    hints.retain(|hint| !is_ignored(&open.here, hint));
    hints
}

/// Logins for the same account of the same site that have another password each, so nobody knows which one counts. **Not one out of a vault
/// that others can write to:** that one always stays beside the owner's.
fn doubles(open: &Open) -> Vec<Hint> {
    let mut by_account: BTreeMap<(String, String), Vec<(Id, &str)>> = BTreeMap::new();
    for (id, entry, password) in passwords(open) {
        let of = |name: &str| entry.get(name).unwrap_or_default().trim().to_lowercase();
        let (site, user) = (of(field::WEBSITE), of(field::USER));
        let is_shared = entry.get(field::SHARED).is_some();
        if !host(&site).is_empty() && !user.is_empty() && !is_shared {
            let all = by_account.entry((host(&site).to_owned(), user));
            all.or_default().push((id, password));
        }
    }
    let mut hints: Vec<Hint> = by_account
        .into_values()
        .map(|mut all| {
            let is_put_away = |id: &Id| open.row(id).is_some_and(|row| row.is_put_away());
            if all.len() > 1 {
                all.retain(|(id, _)| !is_put_away(id));
            }
            all
        })
        .filter(|all| all.iter().any(|(_, password)| *password != all[0].1))
        .map(|all| {
            let mut ids: Vec<Id> = all.into_iter().map(|(id, _)| id).collect();
            ids.sort();
            Hint {
                id: Some(ids.remove(0)),
                about: About::Twice(ids),
            }
        })
        .collect();
    hints.sort_by(|a, b| a.id.cmp(&b.id));
    hints
}

/// How often the password that counts now was in the lists.
fn leaked(open: &Open, id: &Id, entry: &Entry) -> Option<u32> {
    let (looked, count) = open.here.leaked.get(id.as_str())?;
    (*looked == since(entry) && *count > 0).then_some(*count)
}

/// The most common ones first, also those that the owner has ignored.
fn all_leaks(open: &Open) -> Vec<Hint> {
    let mut leaks: Vec<(Id, u32)> = passwords(open)
        .filter_map(|(id, entry, _)| {
            let count = leaked(open, &id, entry)?;
            Some((id, count))
        })
        .collect();
    leaks.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let hint = |(id, count)| Hint {
        id: Some(id),
        about: About::Leaked(count),
    };
    leaks.into_iter().map(hint).collect()
}

/// One hint for each password that several accounts have.
fn twice(open: &Open) -> Vec<Hint> {
    let mut by_password: BTreeMap<&str, Vec<(Id, &Entry)>> = BTreeMap::new();
    for (id, entry, password) in passwords(open) {
        by_password.entry(password).or_default().push((id, entry));
    }
    let mut hints = Vec::new();
    for (_, all) in by_password {
        // The same account may be in there twice, such as for `gist.github.com` and `github.com`. That isn't the same password for two.
        let mut accounts: Vec<(Id, &Entry)> = Vec::new();
        for one in all {
            if !accounts
                .iter()
                .any(|(_, other)| is_same_account(other, one.1))
            {
                accounts.push(one);
            }
        }
        let mut ids = accounts.into_iter().map(|(id, _)| id);
        if let Some(id) = ids.next()
            && let others = ids.collect::<Vec<Id>>()
            && !others.is_empty()
        {
            hints.push(Hint {
                id: Some(id),
                about: About::SameAs(others),
            });
        }
    }
    // Not in the order of the passwords, which would say something about them.
    hints.sort_by(|a, b| a.id.cmp(&b.id));
    hints
}

fn is_same_account(a: &Entry, b: &Entry) -> bool {
    let of = |entry: &Entry, name: &str| entry.get(name).unwrap_or_default().to_lowercase();
    let (one, other) = (of(a, field::WEBSITE), of(b, field::WEBSITE));
    let (one, other) = (host(&one), host(&other));
    let is_below = |long: &str, short: &str| {
        let rest = long.strip_suffix(short);
        !short.is_empty() && rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    of(a, field::USER) == of(b, field::USER) && (is_below(one, other) || is_below(other, one))
}

fn is_ignored(here: &Here, hint: &Hint) -> bool {
    here.ignored.iter().any(|ignored| {
        let is_leak = |about: &About| matches!(about, About::Leaked(_));
        // The list on the internet grows, and the answer of the owner stays the same.
        ignored == hint || ignored.id == hint.id && is_leak(&ignored.about) && is_leak(&hint.about)
    })
}

/// Something about this entry has changed, so what was ignored about it is a question again. Call it after every change.
pub fn is_different(here: &mut Here, id: &Id) {
    here.ignored.retain(|hint| {
        let about_it = matches!(&hint.about, About::SameAs(others) | About::Twice(others) if others.contains(id));
        hint.id.as_ref() != Some(id) && !about_it
    });
}

/// Answers `LeakQuestions`, `Leaked`, `FoundLeaks`, `Import` and `Export`.
pub fn more(open: &mut Open, request: Request) -> Result<Reply, Refusal> {
    match request {
        Request::LeakQuestions => Ok(Reply::Leaks(leaks::questions(open))),
        Request::Leaked { question, answer } => {
            leaks::answered(open, &question, &answer)?;
            Ok(Reply::Done)
        }
        Request::FoundLeaks => Ok(Reply::Hints(all_leaks(open))),
        Request::Import { mut entries } => {
            entries.iter_mut().for_each(one_form);
            import(open, &entries, Timestamp::now())
        }
        Request::Export { how } => export(open, how),
        _ => Err(Refusal::NotKnown),
    }
}

/// An SSH key gets the form that every other one has, or it would be another value each time. One that the agent can't use, such as a very
/// short RSA key, becomes a note, so that it neither gets lost nor stops the others.
fn one_form(entry: &mut NewEntry) {
    if tidy(entry).is_ok() {
        return;
    }
    entry.kind = Kind::Note;
    for (name, _) in &mut entry.fields {
        let other = match name.as_str() {
            field::PRIVATE_KEY => format!("{}Private key", field::HIDDEN),
            field::PUBLIC_KEY => format!("{}Public key", field::MORE),
            _ => continue,
        };
        *name = other;
    }
}

fn import(open: &mut Open, entries: &[NewEntry], now: Timestamp) -> Result<Reply, Refusal> {
    let now = u64::try_from(now.as_millisecond()).unwrap_or(1);
    let done = open.vault.import(entries, now).map_err(sentence)?;
    for path in &done.touched {
        if let Some(id) = id(path) {
            is_different(&mut open.here, &id);
        }
    }
    Ok(Reply::Imported {
        new: done.new,
        changed: done.changed,
        same: done.same,
        deleted: done.deleted,
        unread: done.unread,
    })
}

fn export(open: &Open, how: How) -> Result<Reply, Refusal> {
    match how {
        How::Sealed => {
            let file = open
                .vault
                .sealed_copy(crate::service::now())
                .map_err(sentence)?;
            Ok(Reply::Exported {
                file: Exported::Sealed(Bytes(file)),
                left_out: 0,
            })
        }
        How::Table => {
            let (table, left_out) = open.vault.as_table();
            Ok(Reply::Exported {
                file: Exported::Table(table.into()),
                left_out,
            })
        }
    }
}

/// The errors of the vault are sentences for the owner, without a secret in them.
fn sentence(error: doma_vault::Error) -> Refusal {
    Refusal::Other(error.to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use doma_keys::Secret;
    use doma_vault::{InMemory, RecoveryKey, Vault};

    const NOW: u64 = 1_798_632_300_000;

    pub(crate) fn now() -> Timestamp {
        Timestamp::from_millisecond(NOW as i64).unwrap()
    }

    pub(crate) fn empty() -> (tempfile::TempDir, Open) {
        let folder = tempfile::tempdir().unwrap();
        let own = std::sync::Arc::new(InMemory::default());
        let vault = Vault::new(&folder.path().join("set"), own, "pc").unwrap();
        let here = Here::default();
        (folder, Open { vault, here })
    }

    pub(crate) fn bring(open: &mut Open, entries: Vec<NewEntry>) -> [usize; 4] {
        let reply = more(open, Request::Import { entries }).unwrap();
        let Reply::Imported {
            new,
            changed,
            same,
            deleted,
            ..
        } = reply
        else {
            panic!("{reply:?}")
        };
        [new, changed, same, deleted]
    }

    pub(crate) fn login(title: &str, user: &str, password: &str) -> NewEntry {
        let site = format!("https://{title}.example");
        NewEntry::login(title, &site, user, Secret::new(password))
            .with(field::FROM, &format!("1password:{title}"))
    }

    pub(crate) fn find(open: &Open, title: &str) -> Id {
        let mut found = entries(open).filter(|(_, entry)| entry.get(field::TITLE) == Some(title));
        found.next().unwrap_or_else(|| panic!("{title}")).0
    }

    pub(crate) fn change(open: &mut Open, id: &Id, name: &str, text: &str) {
        let path = crate::core::path(id);
        let set = |entry: &mut Entry, at| entry.set(name, Some(text), at);
        open.vault.change(&path, NOW, set).unwrap();
        is_different(&mut open.here, id);
    }

    #[test]
    fn it_finds_what_is_weak_twice_ending_or_open() {
        let (_folder, mut open) = empty();
        let strong = "x7Kq9mPzT4-vRw2b";
        bring(
            &mut open,
            vec![
                login("npm", "sam", strong),
                login("library", "sam", strong),
                // The same account, and the same password for it. That is right.
                login("shop", "sam", "w8Lr3nQyU5-tHj6c"),
                NewEntry::login(
                    "Shop admin",
                    "https://admin.shop.example/x",
                    "SAM",
                    Secret::new("w8Lr3nQyU5-tHj6c"),
                ),
                login("forum", "sam", "sam123"),
                login("bank", "sam", "h2Vd8kXsN9-mGf4p")
                    .with_secret(field::NEW_PASSWORD, Secret::new("n")),
                NewEntry::token(
                    "crates.io",
                    "cargo:crates-io",
                    "crates.io",
                    Secret::new("t"),
                )
                .with(field::ENDS, "2027-01-11"),
                NewEntry::token("old", "x:old", "x.example", Secret::new("t"))
                    .with(field::ENDS, "2025-01-11"),
                NewEntry::token("later", "x:later", "x.example", Secret::new("t"))
                    .with(field::ENDS, "2027-01-14"),
                NewEntry::note("sam123", Secret::new("sam123")),
            ],
        );
        let id = |title: &str| find(&open, title);
        let (npm, library) = (id("npm"), id("library"));
        let (first, second) = match npm < library {
            true => (npm, library),
            false => (library, npm),
        };
        let expected = [
            (id("bank"), About::NotConfirmed),
            (id("old"), About::Ends(jiff::civil::date(2025, 1, 11))),
            (id("crates.io"), About::Ends(jiff::civil::date(2027, 1, 11))),
            (first, About::SameAs(vec![second])),
            (id("forum"), About::Weak),
        ];
        let expected = expected.map(|(id, about)| Hint {
            id: Some(id),
            about,
        });
        assert_eq!(hints(&open, now()), expected);
    }

    #[test]
    fn two_logins_for_one_account_are_a_question() {
        let (_folder, mut open) = empty();
        let at = |title: &str, user: &str, password: &str| {
            let site = "https://shop.example/login";
            NewEntry::login(title, site, user, Secret::new(password))
                .with(field::FROM, &format!("1password:{title}"))
        };
        let old = at("old", "sam", "w8Lr3nQyU5-tHj6c");
        let new = at("new", "Sam", "h2Vd8kXsN9-mGf4p");
        let others = at("others", "sam", "x7Kq9mPzT4-vRw2b").with(field::SHARED, "Family");
        let another = at("another", "sam-bot", "q3Fg7hJkL2-bNm8v");
        bring(&mut open, vec![old, new, others, another]);
        let mut ids = [find(&open, "old"), find(&open, "new")];
        ids.sort();
        let [first, second] = ids;
        let twice = Hint {
            id: Some(first),
            about: About::Twice(vec![second.clone()]),
        };
        assert_eq!(hints(&open, now()), std::slice::from_ref(&twice));
        open.here.ignored = vec![twice];
        assert_eq!(hints(&open, now()), []);
        // The same password in both does no harm, and is no question.
        change(&mut open, &second, field::USER, "SAM");
        assert_eq!(hints(&open, now()).len(), 1);
        let (old, new) = (find(&open, "old"), find(&open, "new"));
        for id in [old, new] {
            change(&mut open, &id, field::PASSWORD, "n4Tz6yCxW1-rEp9s");
        }
        assert_eq!(hints(&open, now()), []);
    }

    #[test]
    fn what_was_ignored_comes_back_once_something_changes() {
        let (_folder, mut open) = empty();
        bring(
            &mut open,
            vec![login("npm", "sam", "one"), login("library", "sam", "one")],
        );
        let all = hints(&open, now());
        assert_eq!(all.len(), 3, "twice, and both are weak");
        open.here.ignored = all;
        assert_eq!(hints(&open, now()), []);
        // Another weak one at one of the two. The other one was ignored for itself.
        let library = find(&open, "library");
        change(&mut open, &library, field::PASSWORD, "two");
        assert_eq!(hints(&open, now()).len(), 1);
        let old = login("npm", "sam", "three");
        assert_eq!(bring(&mut open, vec![old]), [0, 1, 0, 0]);
        assert_eq!(hints(&open, now()).len(), 2);
    }

    #[test]
    fn deleted_ones_are_nobodys_business_any_more() {
        let (_folder, mut open) = empty();
        bring(
            &mut open,
            vec![login("npm", "sam", "one"), login("library", "sam", "one")],
        );
        for title in ["npm", "library"] {
            let path = crate::core::path(&find(&open, title));
            open.vault
                .change(&path, NOW, |entry, at| entry.delete(at))
                .unwrap();
        }
        assert_eq!(hints(&open, now()), []);
        assert_eq!(
            more(&mut open, Request::LeakQuestions),
            Ok(Reply::Leaks(Vec::new()))
        );
        // And the import of the same file says so.
        assert_eq!(
            bring(&mut open, vec![login("npm", "sam", "one")]),
            [0, 0, 0, 1]
        );
    }

    #[test]
    fn a_key_that_nobody_can_use_is_a_note_and_a_right_one_is_there_once() {
        let (_folder, mut open) = empty();
        let made_up = NewEntry::ssh_key("Old", Secret::new("made-up"))
            .with(field::PUBLIC_KEY, "ssh-dss AAAA");
        let new = doma_key_programs::keys::Key::new("sam@pc").unwrap();
        let file = Secret::new(new.file().unwrap().as_str());
        let right = NewEntry::ssh_key("PC", file).with(field::FROM, &new.origin());
        let both = || vec![made_up.clone(), right.clone()];
        assert_eq!(bring(&mut open, both()), [2, 0, 0, 0]);
        let of = |title: &str| open.row(&find(&open, title)).unwrap();
        assert_eq!((of("Old").kind, of("PC").kind), (Kind::Note, Kind::SshKey));
        assert!(new.line().starts_with(of("PC").public_key.trim()));
        let old = crate::core::path(&find(&open, "Old"));
        let old = open.vault.get(&old).unwrap();
        assert_eq!(old.get("hidden/Private key"), Some("made-up"));
        // The key is known again. The note has nothing to be known by.
        assert_eq!(bring(&mut open, vec![right.clone()]), [0, 0, 1, 0]);
    }

    #[test]
    fn everything_goes_out_as_a_table_and_sealed() {
        let (_folder, mut open) = empty();
        bring(
            &mut open,
            vec![
                login("a-title-that-nobody-has", "sam", "made-up password"),
                NewEntry::note("n", Secret::new("x")),
            ],
        );
        let reply = more(&mut open, Request::Export { how: How::Table }).unwrap();
        let Reply::Exported {
            file: Exported::Table(table),
            left_out,
        } = reply
        else {
            panic!("{reply:?}")
        };
        assert!(table.reveal().contains("\"sam\",\"made-up password\""));
        assert_eq!(left_out, 1);
        // Nothing could open it before the words are typed.
        let sealed = Request::Export { how: How::Sealed };
        assert!(more(&mut open, sealed).is_err());
        open.vault.set_words(&RecoveryKey::generate(), 1).unwrap();
        let reply = more(&mut open, Request::Export { how: How::Sealed }).unwrap();
        let Reply::Exported {
            file: Exported::Sealed(file),
            ..
        } = reply
        else {
            panic!("{reply:?}")
        };
        let has = |text: &str| {
            file.0
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        };
        assert!(!file.0.is_empty() && !has("made-up password") && !has("a-title-that-nobody-has"));
    }
}
