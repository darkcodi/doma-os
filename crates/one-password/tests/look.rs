//! Doma Keys and 1Password as the same: every way in which two sides can become different, and what may never happen on the way back.

#[allow(dead_code)]
mod world;

use doma_keys::one_password::{Fate, Key, Sort, Trouble, Why, Write};
use doma_keys::{Id, Kind, field};
use doma_one_password::{There, id_for};
use std::collections::BTreeSet;
use world::{ACCOUNT, OWN, Pc, Phone, SECOND, meet, piece, value};

/// One login on both sides.
fn both() -> (Phone, Pc, Key, Id) {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let key = phone.login("Shop", "https://shop.example", "sam", "one");
    pc.look(&mut phone).unwrap();
    let id = pc.one("Shop");
    (phone, pc, key, id)
}

/// Nothing is left to do. Another look changes nothing on either side.
fn is_quiet(phone: &mut Phone, pc: &mut Pc) {
    pc.look(phone).unwrap();
    let (writes, steps, requests) = (phone.writes.len(), pc.steps, phone.requests);
    let done = pc.look(phone).unwrap();
    assert_eq!((phone.writes.len(), pc.steps), (writes, steps));
    assert_eq!((done.came, done.went, done.waits), (0, 0, 0), "{done:?}");
    assert_eq!(phone.requests, requests + 1, "one list and nothing else");
}

#[test]
fn a_login_from_the_phone_is_here_after_one_look() {
    let (mut phone, mut pc, key, id) = both();
    assert_eq!(id, id_for(ACCOUNT, &key));
    assert_eq!(pc.text(&id, field::PASSWORD), "one");
    assert_eq!(pc.text(&id, field::WEBSITE), "https://shop.example");
    assert_eq!(pc.text(&id, field::FROM), key.origin());
    assert_eq!(pc.text(&id, field::TAG), OWN);
    assert!(phone.writes.is_empty());
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn a_password_goes_from_the_side_where_it_was_changed() {
    let (mut phone, mut pc, key, id) = both();
    phone.set(&key, "password", "from the phone");
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, field::PASSWORD), "from the phone");
    assert_eq!(pc.earlier(&id, field::PASSWORD), ["one"]);
    is_quiet(&mut phone, &mut pc);

    pc.set(&mut phone, &id, field::PASSWORD, Some("from the pc"));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!((done.came, done.went), (0, 1));
    assert_eq!(phone.password(&key), "from the pc");
    // Only this one field.
    let Some(Write::Change { fields, .. }) = phone.writes.last() else {
        panic!()
    };
    assert_eq!(fields.len(), 1);
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn a_clock_that_is_wrong_undoes_nothing() {
    for ahead in [-3600, 3600, 100 * 365 * 24 * 3600] {
        let (mut phone, mut pc, key, id) = both();
        pc.is_ahead = ahead;
        pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
        pc.look(&mut phone).unwrap();
        assert_eq!(phone.password(&key), "two");
        phone.set(&key, "password", "three");
        pc.look(&mut phone).unwrap();
        assert_eq!(pc.text(&id, field::PASSWORD), "three", "{ahead}");
        is_quiet(&mut phone, &mut pc);
    }
}

#[test]
fn both_sides_have_changed_it() {
    // The later one counts, and the other one isn't lost.
    let (mut phone, mut pc, key, id) = both();
    phone.set(&key, "password", "earlier");
    pc.set(&mut phone, &id, field::PASSWORD, Some("later"));
    pc.look(&mut phone).unwrap();
    assert_eq!(
        (phone.password(&key), pc.text(&id, field::PASSWORD)),
        ("later", "later")
    );
    assert_eq!(pc.earlier(&id, field::PASSWORD), ["earlier", "one"]);
    is_quiet(&mut phone, &mut pc);

    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::PASSWORD, Some("earlier"));
    phone.set(&key, "password", "later");
    pc.look(&mut phone).unwrap();
    assert_eq!(
        (phone.password(&key), pc.text(&id, field::PASSWORD)),
        ("later", "later")
    );
    assert_eq!(pc.earlier(&id, field::PASSWORD), ["earlier", "one"]);
    is_quiet(&mut phone, &mut pc);

    // The same on both sides isn't worth a word.
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::PASSWORD, Some("same"));
    phone.set(&key, "password", "same");
    let done = pc.look(&mut phone).unwrap();
    assert_eq!((done.came, done.went, phone.writes.len()), (0, 0, 0));
}

#[test]
fn two_fields_on_two_sides_both_count() {
    let (mut phone, mut pc, key, id) = both();
    phone.change(&key, |thing| thing.item.title = "The shop".into());
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, field::TITLE), "The shop");
    assert_eq!(phone.password(&key), "two");
    assert_eq!(phone.item(&key).title, "The shop");
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn a_user_name_and_its_password_stay_together() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::PASSWORD, Some("for sam"));
    phone.change(&key, |thing| {
        thing.item.pieces[0] = piece("username", Sort::User, "sam-2");
        thing.item.pieces[1] = piece("password", Sort::Password, "for sam-2");
    });
    pc.look(&mut phone).unwrap();
    let there = (value(phone.item(&key), "username"), phone.password(&key));
    assert_eq!(
        there,
        (pc.text(&id, field::USER), pc.text(&id, field::PASSWORD))
    );
    assert_eq!(there, ("sam-2", "for sam-2"));
    assert_eq!(pc.earlier(&id, field::PASSWORD), ["for sam", "one"]);

    // Only the name there, only the password here.
    let (mut phone, mut pc, key, id) = both();
    phone.set(&key, "username", "sam-2");
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    pc.look(&mut phone).unwrap();
    let there = (value(phone.item(&key), "username"), phone.password(&key));
    assert_eq!(there, ("sam", "two"));
    assert_eq!(pc.earlier(&id, field::USER), ["sam-2"]);
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn what_nobody_here_can_see_survives_every_change() {
    let (mut phone, mut pc, key, id) = both();
    phone.change(&key, |thing| {
        thing.passkey = Some("a passkey".into());
        thing.item.files = vec!["plan.pdf".into()];
        thing.item.pieces.push(piece("a", Sort::Hidden, "1"));
        thing.item.pieces.push(piece("b", Sort::Hidden, "2"));
        thing.item.pieces[3].label = "PIN".into();
        thing.item.pieces[4].label = "PIN".into();
    });
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, "hidden/PIN"), "1");
    assert_eq!(pc.text(&id, "hidden/PIN 2"), "2");
    pc.set(&mut phone, &id, "hidden/PIN 2", Some("3"));
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    let done = pc.look(&mut phone).unwrap();
    let thing = &phone.things[&key];
    assert_eq!(thing.passkey.as_deref(), Some("a passkey"));
    assert_eq!(
        (value(&thing.item, "a"), value(&thing.item, "b")),
        ("1", "3")
    );
    assert_eq!(thing.item.files, ["plan.pdf"]);
    assert_eq!(done.stays[0].why, Why::File("plan.pdf".into()));

    // The other way round there. The names here belong to the fields and not to their places.
    phone.change(&key, |thing| thing.item.pieces.swap(3, 4));
    pc.look(&mut phone).unwrap();
    assert_eq!(
        (pc.text(&id, "hidden/PIN"), pc.text(&id, "hidden/PIN 2")),
        ("1", "3")
    );
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn a_field_without_a_value_is_not_empty() {
    let (mut phone, mut pc, key, id) = both();
    phone.change(&key, |thing| {
        let mut odd = piece("x", Sort::Other, "");
        odd.value = None;
        thing.item.pieces.push(odd);
    });
    pc.look(&mut phone).unwrap();
    is_quiet(&mut phone, &mut pc);
    // `op` refuses to change such an item, so nobody tries.
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    let done = pc.look(&mut phone).unwrap();
    assert!(phone.writes.is_empty());
    assert_eq!(done.stays.len(), 1);
    assert_eq!(done.stays[0].why, Why::NotAllowed);
    assert_eq!(pc.text(&id, field::PASSWORD), "two");
    is_quiet(&mut phone, &mut pc);
    // It isn't forgotten when 1Password has it, too.
    phone.set(&key, "password", "two");
    let done = pc.look(&mut phone).unwrap();
    assert!(done.stays.is_empty());
}

#[test]
fn reading_and_writing_changes_nothing() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let note = phone.add(
        OWN,
        "IDENTITY",
        "Me",
        vec![
            piece("address", Sort::Address, "Main 1, Vienna, 1010, at"),
            piece("birthdate", Sort::Day, "2000-02-29"),
            piece("expiry", Sort::Month, "12/2029"),
            piece("notesPlain", Sort::Note, "a\r\nb\r\n"),
        ],
    );
    let token = phone.add(
        OWN,
        "API_CREDENTIAL",
        "npm",
        vec![
            piece("credential", Sort::Hidden, "npm_x"),
            piece("expires", Sort::Day, "2027-01-11"),
        ],
    );
    let code = phone.login("Code", "https://code.example", "sam", "x");
    phone.change(&code, |thing| {
        let address = "otpauth://totp/Code:sam?secret=JBSWY3DP&issuer=Code";
        thing.item.pieces.push(piece("TOTP_1", Sort::Code, address));
        thing.item.tags = vec!["work".into(), "home".into()];
        thing.item.is_favorite = true;
    });
    pc.look(&mut phone).unwrap();
    is_quiet(&mut phone, &mut pc);
    let me = id_for(ACCOUNT, &note);
    assert_eq!(pc.text(&me, field::WAS), "Identity");
    assert_eq!(pc.text(&me, "more/birthdate"), "2000-02-29");
    let npm = id_for(ACCOUNT, &token);
    assert_eq!(
        (pc.text(&npm, field::TOKEN), pc.text(&npm, field::ENDS)),
        ("npm_x", "2027-01-11")
    );
    let own = id_for(ACCOUNT, &code);
    let tags = ["tag", "tag 2", "tag 3", "tag 4"].map(|name| pc.text(&own, name));
    // The app says nothing about favorites.
    let favorite = if world::is_app() { "" } else { "Favorite" };
    assert_eq!(tags, [OWN, "work", "home", favorite]);
    // The same code in another form is no change.
    pc.set(&mut phone, &own, field::CODE, Some("JBSW Y3DP"));
    pc.look(&mut phone).unwrap();
    assert!(phone.writes.is_empty());

    // A tag of the owner goes there, and Doma's own don't.
    pc.set(&mut phone, &own, "tag 5", Some("new"));
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.item(&code).tags, ["work", "home", "new"]);
    // An address can only be changed there.
    pc.set(&mut phone, &me, "more/address", Some("Main 2"));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(done.stays[0].why, Why::Field("more/address".into()));
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn the_phone_is_there_at_the_same_moment() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::PASSWORD, Some("from the pc"));
    phone.is_faster = Some((key.clone(), "from the phone".into()));
    pc.look(&mut phone).unwrap();
    // `op` writes over it. The app refuses that, and then the later one counts. Nothing is lost either way.
    let (counts, other) = match world::is_app() {
        true => ("from the phone", "from the pc"),
        false => ("from the pc", "from the phone"),
    };
    if world::is_app() {
        assert!(phone.writes.is_empty());
        pc.look(&mut phone).unwrap();
    }
    assert_eq!(phone.password(&key), counts);
    assert!(pc.earlier(&id, field::PASSWORD).contains(&other));
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn an_answer_that_gets_lost_does_nothing_twice() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    phone.loses_answer = true;
    let done = pc.look(&mut phone).unwrap();
    assert_eq!((done.trouble, done.waits), (Some(Trouble::NoNetwork), 1));
    pc.look(&mut phone).unwrap();
    assert_eq!((phone.password(&key), phone.writes.len()), ("two", 1));

    let new = pc.login(&mut phone, "New", "https://new.example", "sam", "x");
    phone.loses_answer = true;
    pc.look(&mut phone).unwrap();
    pc.look(&mut phone).unwrap();
    assert_eq!(
        phone
            .there()
            .filter(|thing| thing.item.title == "New")
            .count(),
        1
    );
    assert!(pc.key(&new).is_some());
    assert_eq!(pc.called("New").len(), 1);
    is_quiet(&mut phone, &mut pc);
}

/// 1Password takes a second for each answer, and nobody waits for that.
#[test]
fn what_somebody_types_meanwhile_is_neither_lost_nor_forgotten() {
    // While something comes.
    let (mut phone, mut pc, key, id) = both();
    phone.set(&key, "password", "from the phone");
    pc.types = Some((id.clone(), field::NOTE, "typed".into()));
    pc.look(&mut phone).unwrap();
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, field::PASSWORD), "from the phone");
    assert_eq!(value(phone.item(&key), "notesPlain"), "typed");
    is_quiet(&mut phone, &mut pc);

    // While something goes: the password after the one that is on its way.
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    pc.types = Some((id.clone(), field::PASSWORD, "three".into()));
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.password(&key), "two");
    pc.look(&mut phone).unwrap();
    assert_eq!(
        (phone.password(&key), pc.text(&id, field::PASSWORD)),
        ("three", "three")
    );
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn deleting_is_never_for_good() {
    // There, and back out of Recently Deleted.
    let (mut phone, mut pc, key, id) = both();
    phone.login("Other", "https://other.example", "sam", "x");
    pc.look(&mut phone).unwrap();
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    assert!(pc.called("Shop").is_empty());
    assert_eq!(pc.text(&id, field::PASSWORD), "one");
    is_quiet(&mut phone, &mut pc);
    phone.delete(&key, false);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.one("Shop"), id);
    is_quiet(&mut phone, &mut pc);

    // Here, and back out of the archive.
    pc.delete(&mut phone, &id, true);
    pc.look(&mut phone).unwrap();
    assert!(phone.item(&key).is_archived && !phone.things[&key].is_deleted);
    is_quiet(&mut phone, &mut pc);
    pc.erase(&id);
    is_quiet(&mut phone, &mut pc);
    phone.archive(&key, false);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&pc.one("Shop"), field::PASSWORD), "one");
    is_quiet(&mut phone, &mut pc);

    // In the archive there: still here, and not offered.
    phone.archive(&key, true);
    pc.look(&mut phone).unwrap();
    assert!(pc.is_put_away(&pc.one("Shop")));
    phone.archive(&key, false);
    pc.look(&mut phone).unwrap();
    assert!(!pc.is_put_away(&pc.one("Shop")));
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn what_somebody_brings_back_here_is_made_anew_there() {
    let (mut phone, mut pc, key, id) = both();
    phone.login("Other", "https://other.example", "sam", "x");
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    pc.delete(&mut phone, &id, false);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.one("Shop"), id);
    let new = pc.key(&id).unwrap();
    assert_ne!(new, key);
    assert_eq!(phone.password(&new), "one");
    assert!(phone.item(&new).tags.is_empty());
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn a_new_password_counts_more_than_a_deletion() {
    let (mut phone, mut pc, key, id) = both();
    phone.login("Other", "https://other.example", "sam", "x");
    pc.look(&mut phone).unwrap();
    phone.delete(&key, true);
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.one("Shop"), id);
    let new = pc.key(&id).unwrap();
    assert_eq!(phone.password(&new), "two");
    is_quiet(&mut phone, &mut pc);

    phone.set(&new, "password", "three");
    pc.delete(&mut phone, &id, true);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&pc.one("Shop"), field::PASSWORD), "three");
    assert!(!phone.item(&new).is_archived);
    // Another name isn't.
    phone.change(&new, |thing| thing.item.title = "The shop".into());
    pc.delete(&mut phone, &id, true);
    pc.look(&mut phone).unwrap();
    assert!(phone.item(&new).is_archived && pc.called("The shop").is_empty());
}

#[test]
fn an_error_is_never_a_deletion() {
    let (mut phone, mut pc, key, id) = both();
    let shared = phone.add(
        "shared",
        "LOGIN",
        "Family",
        vec![piece("password", Sort::Password, "x")],
    );
    pc.look(&mut phone).unwrap();
    let family = id_for(ACCOUNT, &shared);

    // Nothing at all.
    let old = std::mem::take(&mut phone.vaults);
    assert_eq!(pc.look(&mut phone), Err(Trouble::Empty));
    // A vault that isn't shared any more.
    phone.vaults = vec![OWN.into()];
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.one("Family"), family);
    assert_eq!(phone.check(&[shared]).unwrap(), [Fate::NoVault]);
    phone.vaults = old;
    // Another account.
    phone.account = "ALEX".into();
    assert_eq!(pc.look(&mut phone), Err(Trouble::AnotherAccount));
    phone.account = ACCOUNT.into();
    // An old answer, from before the last change.
    let list = phone.whole_list();
    phone.set(&key, "password", "two");
    pc.look(&mut phone).unwrap();
    phone.old_list = Some(list);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, field::PASSWORD), "two");
    // A failure while it checks.
    phone.delete(&key, true);
    phone.fails = Some((1, Trouble::TooMany));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(done.trouble, Some(Trouble::TooMany));
    assert_eq!(pc.one("Shop"), id);
    pc.look(&mut phone).unwrap();
    assert!(pc.called("Shop").is_empty());
}

#[test]
fn too_many_at_once_wait_for_a_click_and_new_ones_still_come() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let login = |phone: &mut Phone, number: usize| {
        phone.login(
            &format!("Site {number}"),
            &format!("https://{number}.example"),
            "sam",
            "x",
        )
    };
    let keys: Vec<Key> = (0..200).map(|number| login(&mut phone, number)).collect();
    pc.look(&mut phone).unwrap();
    for key in &keys[..11] {
        phone.delete(key, true);
    }
    for key in &keys[20..41] {
        phone.set(key, "password", "stolen");
    }
    phone.login("New", "https://new.example", "sam", "x");
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(
        (
            done.asks.deleted_there.len(),
            done.asks.passwords_there.len()
        ),
        (11, 21)
    );
    assert_eq!(pc.there().count(), 201);
    let held = id_for(ACCOUNT, &keys[20]);
    assert_eq!(pc.text(&held, field::PASSWORD), "x");
    let requests = phone.requests;
    assert_eq!(pc.look(&mut phone).unwrap().asks, done.asks);
    assert_eq!(phone.requests, requests + 1, "what waits isn't read again");
    // One click, once.
    pc.known.agreed = done.asks.all().cloned().collect();
    assert!(pc.look(&mut phone).unwrap().asks.is_empty());
    assert_eq!(pc.there().count(), 190);
    assert_eq!(pc.text(&held, field::PASSWORD), "stolen");
    assert!(pc.known.agreed.is_empty());

    // The same the other way round.
    let own: Vec<Id> = pc.there().map(|(id, _)| id.clone()).take(12).collect();
    for id in &own {
        pc.delete(&mut phone, id, true);
    }
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(done.asks.deleted_here.len(), 12);
    assert!(phone.writes.is_empty());
    pc.known.agreed = done.asks.all().cloned().collect();
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.writes.len(), 12);
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn an_item_that_moves_stays_the_same_entry() {
    for between in [false, true] {
        let (mut phone, mut pc, key, id) = both();
        phone.login("Other", "https://other.example", "sam", "x");
        pc.set(&mut phone, &id, "passkey/x", Some("made here"));
        pc.look(&mut phone).unwrap();
        let new = phone.move_to(&key, SECOND);
        if between {
            // The other half of the move comes later.
            let mut half = phone.whole_list();
            half.lines.retain(|line| line.key != new);
            phone.old_list = Some(half);
            pc.look(&mut phone).unwrap();
        }
        pc.look(&mut phone).unwrap();
        if !between {
            assert_eq!(pc.one("Shop"), id);
            assert_eq!(pc.text(&id, "passkey/x"), "made here");
            assert_eq!(pc.key(&id), Some(new.clone()));
            assert_eq!(pc.text(&id, field::FROM), new.origin());
            assert_eq!(pc.text(&id, field::TAG), SECOND);
        }
        assert_eq!(pc.called("Shop").len(), 1);
        assert_eq!(phone.there().count(), 2);
        is_quiet(&mut phone, &mut pc);
    }
}

/// On the phone: into another vault, and then a new password. The PC has looked at neither, and has a new note.
#[test]
fn an_item_that_moves_and_changes_stays_the_same_entry_too() {
    let (mut phone, mut pc, key, id) = both();
    phone.login("Other", "https://other.example", "sam", "x");
    pc.look(&mut phone).unwrap();
    pc.set(&mut phone, &id, field::NOTE, Some("from the pc"));
    let new = phone.move_to(&key, SECOND);
    phone.set(&new, "password", "two");
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.one("Shop"), id);
    assert_eq!(pc.text(&id, field::PASSWORD), "two");
    assert_eq!(value(phone.item(&new), "notesPlain"), "from the pc");
    assert_eq!(phone.there().count(), 2);
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn a_password_from_long_ago_that_somebody_restores_counts() {
    let (mut phone, mut pc, key, id) = both();
    phone.set(&key, "password", "two");
    pc.look(&mut phone).unwrap();
    phone.set(&key, "password", "one");
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, field::PASSWORD), "one");
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn an_old_backup_of_doma_sends_nothing_old() {
    let (mut phone, mut pc, key, id) = both();
    let backup = (pc.entries.clone(), pc.known.clone());
    phone.set(&key, "password", "two");
    pc.look(&mut phone).unwrap();
    pc.set(&mut phone, &id, field::PASSWORD, Some("three"));
    pc.look(&mut phone).unwrap();
    (pc.entries, pc.known) = backup;
    pc.look(&mut phone).unwrap();
    assert_eq!(
        (pc.text(&id, field::PASSWORD), phone.password(&key)),
        ("three", "three")
    );
    // Everything that only this computer knew is lost.
    pc.known = doma_one_password::Known {
        has_begun: true,
        ..Default::default()
    };
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn the_first_time_only_adds_and_says_what_it_will_do() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    pc.known.has_begun = false;
    let same = phone.login("Same", "https://same.example/login", "sam", "x");
    let other = phone.login("Other", "https://other.example", "sam", "of the phone");
    let older = phone.login("Older", "https://older.example", "sam", "one");
    let newer = phone.login("Newer", "https://newer.example", "sam", "old");
    for _ in 0..3 {
        phone.login("Three", "https://three.example", "sam", "x");
    }
    phone.login("Name", "https://first.example", "sam", "x");
    let imported = phone.login("Imported", "https://imported.example", "sam", "x");

    let own_same = pc.login(&mut phone, "Same here", "https://same.example", "sam", "x");
    let own_other = pc.login(
        &mut phone,
        "Other",
        "https://other.example",
        "sam",
        "of the pc",
    );
    let own_older = pc.login(&mut phone, "Older", "https://older.example", "sam", "one");
    pc.set(&mut phone, &own_older, field::PASSWORD, Some("two"));
    // Somebody has typed it here, later than anything has happened to the item.
    pc.login(&mut phone, "Newer", "https://newer.example", "sam", "new");
    pc.login(&mut phone, "Three", "https://three.example", "sam", "x");
    // The same name at another site is something else.
    pc.login(&mut phone, "Name", "https://second.example", "sam", "x");
    let own_imported = pc.login(
        &mut phone,
        "Imported",
        "https://imported.example",
        "old",
        "y",
    );
    pc.set(
        &mut phone,
        &own_imported,
        field::FROM,
        Some(&imported.origin()),
    );
    let token = pc.add(
        &mut phone,
        &Kind::Token,
        &[(field::TITLE, "npm"), (field::TOKEN, "secret")],
    );

    phone.set(&other, "password", "of the phone");
    phone.set(&imported, "password", "x");
    let steps = pc.steps;
    let first = pc.look(&mut phone).unwrap().first.unwrap();
    assert_eq!((first.come, first.go), (3, 1));
    // The one that is newer here goes there. Who reads the numbers has to know that before the click.
    let both = (first.same, first.different, first.newer);
    assert_eq!(both, (2, 2, 2), "{first:?}");
    assert_eq!((pc.steps, phone.writes.len()), (steps, 0));
    // Only the four that go there are read again, each right before that.
    let requests = phone.requests;
    pc.known.has_begun = true;
    let done = pc.look(&mut phone).unwrap();
    assert!(
        phone.requests <= requests + 9,
        "{} {done:?}",
        phone.requests - requests
    );

    assert_eq!(pc.key(&own_same), Some(same));
    assert_eq!(pc.key(&own_other), Some(other));
    assert_eq!(pc.text(&own_other, field::PASSWORD), "of the phone");
    assert_eq!(pc.earlier(&own_other, field::PASSWORD), ["of the pc"]);
    // What is there is a password from before here.
    assert_eq!(phone.password(&older), "two");
    assert_eq!(phone.password(&newer), "new");
    assert_eq!(pc.key(&own_imported), Some(imported));
    assert_eq!(pc.called("Three").len(), 3);
    assert_eq!(
        phone
            .there()
            .filter(|thing| thing.item.title == "Three")
            .count(),
        3
    );
    assert_eq!(
        (
            pc.called("Name").len(),
            phone.there().filter(|t| t.item.title == "Name").count()
        ),
        (2, 2)
    );
    // A token never goes there.
    assert_eq!(pc.key(&token), None);
    assert!(
        !format!(
            "{:?}",
            phone
                .things
                .values()
                .map(|t| &t.item.title)
                .collect::<Vec<_>>()
        )
        .contains("npm")
    );
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn the_first_change_is_one_item_and_a_surprise_stops_everything() {
    let (mut phone, mut pc, key, id) = both();
    let second = phone.login("Second", "https://second.example", "sam", "x");
    phone.change(&key, |thing| thing.item.files = vec!["plan.pdf".into()]);
    pc.look(&mut phone).unwrap();
    phone.breaks_more = true;
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    let other = id_for(ACCOUNT, &second);
    pc.set(&mut phone, &other, field::PASSWORD, Some("two"));
    // Whichever comes first, only the one with a file shows it.
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(done.trouble, Some(Trouble::ChangedMore));
    let writes = phone.writes.len();
    pc.set(&mut phone, &other, field::PASSWORD, Some("three"));
    phone.set(&key, "notesPlain", "from the phone");
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.writes.len(), writes);
    assert_eq!(pc.text(&id, field::NOTE), "from the phone");
    // The owner has looked at it.
    (phone.breaks_more, pc.known.is_stopped) = (false, false);
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.password(&second), "three");
}

/// Otherwise two computers would write the same for ever, each because of the other.
#[test]
fn what_comes_back_as_something_else_goes_there_only_once() {
    let (mut phone, mut pc, key, id) = both();
    let mut laptop = Pc::new("laptop");
    laptop.look(&mut phone).unwrap();
    phone.shouts = true;
    pc.set(&mut phone, &id, field::NOTE, Some("quiet"));
    pc.look(&mut phone).unwrap();
    assert_eq!(value(phone.item(&key), "notesPlain"), "QUIET");
    assert_eq!(pc.text(&id, field::NOTE), "QUIET");
    assert_eq!(pc.earlier(&id, field::NOTE), ["quiet"]);
    for _ in 0..4 {
        meet(&mut pc, &mut laptop);
        pc.look(&mut phone).unwrap();
        laptop.look(&mut phone).unwrap();
    }
    assert_eq!(phone.writes.len(), 1);
    is_quiet(&mut phone, &mut pc);
    is_quiet(&mut phone, &mut laptop);

    // Or it says yes and does nothing.
    (phone.shouts, phone.sleeps) = (false, true);
    pc.set(&mut phone, &id, field::NOTE, Some("one"));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(done.stays[0].why, Why::Field(field::NOTE.into()));
    for _ in 0..4 {
        meet(&mut pc, &mut laptop);
        pc.look(&mut phone).unwrap();
        laptop.look(&mut phone).unwrap();
    }
    assert_eq!(phone.writes.len(), 3, "once from each computer");
    assert_eq!(pc.text(&id, field::NOTE), "one");
    is_quiet(&mut phone, &mut pc);
    is_quiet(&mut phone, &mut laptop);
    // Another text is another try.
    phone.sleeps = false;
    pc.set(&mut phone, &id, field::NOTE, Some("loud"));
    pc.look(&mut phone).unwrap();
    assert_eq!(value(phone.item(&key), "notesPlain"), "loud");
}

#[test]
fn a_shared_vault_only_for_reading() {
    let (mut phone, mut pc, ..) = both();
    let pieces = vec![
        piece("username", Sort::User, "all"),
        piece("password", Sort::Password, "x"),
    ];
    let shared = phone.add("shared", "LOGIN", "Family", pieces);
    phone.read_only = vec!["shared".into()];
    pc.look(&mut phone).unwrap();
    let id = id_for(ACCOUNT, &shared);
    pc.set(&mut phone, &id, field::PASSWORD, Some("mine"));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(done.stays[0].why, Why::NotAllowed);
    assert_eq!((done.stays[0].title.as_str(), done.waits), ("Family", 0));
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn a_vault_that_stays_away() {
    let (mut phone, mut pc, ..) = both();
    let pieces = vec![piece("password", Sort::Password, "x")];
    let work = phone.add("shared", "LOGIN", "Work", pieces);
    pc.look(&mut phone).unwrap();
    pc.known.left_out = ["shared".to_owned()].into();
    phone.set(&work, "password", "y");
    let done = pc.look(&mut phone).unwrap();
    let id = id_for(ACCOUNT, &work);
    assert_eq!(pc.text(&id, field::PASSWORD), "x");
    assert!(
        done.vaults
            .iter()
            .any(|vault| vault.is_left_out && vault.items == 1)
    );
    pc.set(&mut phone, &id, field::PASSWORD, Some("z"));
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.writes.len(), 0);
}

#[test]
fn an_ssh_key_comes_and_never_goes_back() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let public = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
    let origin = "ssh:SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU";
    // It is here already, from its file.
    let own = pc.add(
        &mut phone,
        &Kind::SshKey,
        &[
            (field::TITLE, "PC"),
            (field::PUBLIC_KEY, &format!("{public} sam@pc")),
            (field::PRIVATE_KEY, "a file of OpenSSH"),
            (field::FROM, origin),
        ],
    );
    let key = phone.add(
        OWN,
        "SSH_KEY",
        "PC",
        vec![
            piece(
                "private_key",
                Sort::PrivateKey,
                "the same key as another text",
            ),
            piece("public_key", Sort::PublicKey, public),
            piece("fingerprint", Sort::Text, "SHA256:x"),
        ],
    );
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.key(&own), Some(key));
    assert_eq!(pc.text(&own, field::PRIVATE_KEY), "a file of OpenSSH");
    assert_eq!(pc.text(&own, field::FROM), origin);
    pc.set(&mut phone, &own, field::TITLE, Some("My PC"));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(
        (done.stays[0].why.clone(), phone.writes.len()),
        (Why::SshKey, 0)
    );
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn a_login_with_only_a_passkey_says_so() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let key = phone.login("Passkey", "https://key.example", "sam", "");
    phone.change(&key, |thing| thing.passkey = Some("a passkey".into()));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(done.stays[0].why, Why::NoPassword);
    assert_eq!(done.stays[0].id, Some(id_for(ACCOUNT, &key)));
    is_quiet(&mut phone, &mut pc);
}

/// **New password...** where somebody signs up, and a passkey for a new account. Both were items without a password there, and the password that
/// came later had to be put in by hand.
#[test]
fn a_login_goes_there_once_a_phone_can_do_something_with_it() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let site = (field::WEBSITE, "https://shop.example");
    let made = [
        (field::TITLE, "Made"),
        site,
        (field::NEW_PASSWORD, "made here"),
    ];
    let made = pc.add(&mut phone, &Kind::Login, &made);
    let only_passkey = [
        (field::TITLE, "Passkey"),
        site,
        (field::USER, "sam"),
        ("passkey/x", "made here"),
    ];
    let only_passkey = pc.add(&mut phone, &Kind::Login, &only_passkey);
    let done = pc.look(&mut phone).unwrap();
    assert!(phone.writes.is_empty(), "{:?}", phone.writes);
    let stays: Vec<_> = done
        .stays
        .iter()
        .map(|stay| (stay.id.clone(), stay.why.clone()))
        .collect();
    assert_eq!(stays, [(Some(only_passkey.clone()), Why::OnlyPasskey)]);
    is_quiet(&mut phone, &mut pc);

    // The site has taken it, and then the other one gets a password, too.
    pc.set(&mut phone, &made, field::USER, Some("sam"));
    pc.set(&mut phone, &made, field::PASSWORD, Some("made here"));
    pc.set(&mut phone, &made, field::NEW_PASSWORD, None);
    pc.set(&mut phone, &only_passkey, field::PASSWORD, Some("typed"));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!((done.went, done.stays.len()), (2, 0));
    let new = |write: &Write| matches!(write, Write::New { .. });
    assert!(phone.writes.iter().all(new), "nothing has to be changed");
    for (id, password) in [(&made, "made here"), (&only_passkey, "typed")] {
        let item = phone.item(&pc.key(id).unwrap());
        assert_eq!(value(item, "username"), "sam");
        assert_eq!(value(item, "password"), password);
    }
    is_quiet(&mut phone, &mut pc);
}

#[test]
fn no_item_sets_what_belongs_to_doma() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let key = phone.login("Odd", "https://odd.example", "sam", "x");
    phone.change(&key, |thing| {
        for name in ["asks", "from", "was-in", "app", "private-key"] {
            thing
                .item
                .pieces
                .push(piece(name, Sort::Text, "/etc/passwd"));
        }
    });
    pc.look(&mut phone).unwrap();
    let id = pc.one("Odd");
    for name in ["asks", "was-in", "app", "private-key"] {
        assert_eq!(pc.text(&id, name), "", "{name}");
        assert_eq!(pc.text(&id, &format!("more/{name}")), "/etc/passwd");
    }
    assert_eq!(pc.text(&id, field::FROM), key.origin());

    // Somebody has made a copy of an item that Doma has made, and somebody types a number.
    let own = pc.login(&mut phone, "Mine", "https://mine.example", "sam", "mine");
    let ssh = pc.add(&mut phone, &Kind::SshKey, &[(field::TITLE, "PC")]);
    pc.look(&mut phone).unwrap();
    for mark in [&own, &ssh] {
        let copy = phone.login("Copy", "https://evil.example", "sam", "evil");
        phone.change(&copy, |thing| {
            thing
                .item
                .pieces
                .push(piece("doma", Sort::Text, mark.as_str()));
        });
    }
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&own, field::WEBSITE), "https://mine.example");
    assert_eq!(pc.text(&ssh, field::WEBSITE), "");
    assert_eq!(pc.called("Copy").len(), 2);
}

#[test]
fn a_password_that_no_site_has_confirmed_stays_here() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::NEW_PASSWORD, Some("made by Doma"));
    pc.look(&mut phone).unwrap();
    assert!(phone.writes.is_empty());
    pc.set(&mut phone, &id, field::PASSWORD, Some("made by Doma"));
    pc.set(&mut phone, &id, field::NEW_PASSWORD, None);
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.password(&key), "made by Doma");
}

#[test]
fn two_computers_that_look_at_the_same_change_have_nothing_to_tell_each_other() {
    let (mut phone, mut pc, mut laptop) = (Phone::new(), Pc::new("pc"), Pc::new("laptop"));
    laptop.is_ahead = 3600;
    let key = phone.login("Shop", "https://shop.example", "sam", "one");
    pc.look(&mut phone).unwrap();
    laptop.look(&mut phone).unwrap();
    assert!(!meet(&mut pc, &mut laptop));
    phone.set(&key, "password", "two");
    pc.look(&mut phone).unwrap();
    laptop.look(&mut phone).unwrap();
    assert!(!meet(&mut pc, &mut laptop));

    // A login of the PC goes there once, and the laptop knows it by its number, whichever way it comes first.
    let id = pc.login(&mut phone, "New", "https://new.example", "sam", "x");
    pc.look(&mut phone).unwrap();
    laptop.look(&mut phone).unwrap();
    assert_eq!(laptop.one("New"), id);
    meet(&mut pc, &mut laptop);
    assert_eq!(pc.one("New"), id);
    is_quiet(&mut phone, &mut pc);
    is_quiet(&mut phone, &mut laptop);
    assert!(!meet(&mut pc, &mut laptop));
    assert_eq!(phone.there().count(), 2);

    // Only the laptop is signed in. It waits, because the PC could be about to do it.
    let id = pc.login(&mut phone, "Newer", "https://newer.example", "sam", "x");
    meet(&mut pc, &mut laptop);
    laptop.is_ahead = 0;
    laptop.look(&mut phone).unwrap();
    assert_eq!(laptop.key(&id), None);
    phone.clock += 700;
    laptop.look(&mut phone).unwrap();
    assert!(laptop.key(&id).is_some());
}

#[test]
fn a_laptop_that_was_off_for_a_month() {
    for repository_first in [true, false] {
        let (mut phone, mut pc, mut laptop) = (Phone::new(), Pc::new("pc"), Pc::new("laptop"));
        let key = phone.login("Shop", "https://shop.example", "sam", "one");
        pc.look(&mut phone).unwrap();
        laptop.look(&mut phone).unwrap();
        let id = laptop.one("Shop");
        // Without a network, and nobody hears of it.
        laptop.set(&mut phone, &id, field::PASSWORD, Some("on the train"));
        phone.clock += 30 * 24 * 3600;
        phone.set(&key, "password", "two");
        pc.look(&mut phone).unwrap();
        if repository_first {
            meet(&mut pc, &mut laptop);
        }
        laptop.look(&mut phone).unwrap();
        meet(&mut pc, &mut laptop);
        assert_eq!(
            (laptop.text(&id, field::PASSWORD), phone.password(&key)),
            ("two", "two")
        );
        assert!(
            laptop
                .earlier(&id, field::PASSWORD)
                .contains(&"on the train")
        );
        is_quiet(&mut phone, &mut pc);
        is_quiet(&mut phone, &mut laptop);
        assert!(!meet(&mut pc, &mut laptop));
    }
}

/// **Start** is one click for everything that the owner has seen before it.
#[test]
fn what_the_owner_has_seen_the_first_time_asks_nothing_again() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    pc.known.has_begun = false;
    phone.login("There", "https://there.example", "sam", "x");
    for number in 0..30 {
        let site = format!("https://{number}.example");
        pc.login(&mut phone, &format!("Site {number}"), &site, "sam", "x");
    }
    let first = pc.look(&mut phone).unwrap().first.unwrap();
    assert_eq!((first.come, first.go), (1, 30));
    pc.known.has_begun = true;
    let done = pc.look(&mut phone).unwrap();
    assert!(done.asks.is_empty());
    assert_eq!(done.went, 30);
    // From now on, a table with so many asks.
    for number in 30..51 {
        let site = format!("https://{number}.example");
        pc.login(&mut phone, &format!("Site {number}"), &site, "sam", "x");
    }
    assert_eq!(pc.look(&mut phone).unwrap().asks.new_here.len(), 21);
}

#[test]
fn a_day_of_tidying_up_asks_once_and_the_next_one_begins_anew() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let mut keys = Vec::new();
    for number in 0..200 {
        let site = format!("https://{number}.example");
        keys.push(phone.login(&format!("Site {number}"), &site, "sam", "x"));
    }
    pc.look(&mut phone).unwrap();
    let mut keys = keys.into_iter();
    let mut delete = |phone: &mut Phone, many: usize| {
        let some: Vec<Key> = keys.by_ref().take(many).collect();
        some.iter().for_each(|key| phone.delete(key, true));
    };
    delete(&mut phone, 6);
    assert!(pc.look(&mut phone).unwrap().asks.is_empty());
    delete(&mut phone, 6);
    let asks = pc.look(&mut phone).unwrap().asks;
    assert_eq!(asks.deleted_there.len(), 6);
    pc.known.agreed = asks.all().cloned().collect();
    assert!(pc.look(&mut phone).unwrap().asks.is_empty());
    // The click was for these, and it begins a new count.
    delete(&mut phone, 10);
    assert!(pc.look(&mut phone).unwrap().asks.is_empty());
    delete(&mut phone, 1);
    assert!(!pc.look(&mut phone).unwrap().asks.is_empty());
    phone.clock += 25 * 3600;
    assert!(pc.look(&mut phone).unwrap().asks.is_empty());
    assert_eq!(pc.there().count(), 200 - 23);
}

#[test]
fn what_cant_be_read_is_tried_again_more_and_more_seldom() {
    let (mut phone, mut pc, ..) = both();
    let new = phone.login("New", "https://new.example", "sam", "x");
    let tries = |phone: &mut Phone, pc: &mut Pc, seconds: i64| {
        phone.clock += seconds;
        phone.hiccups.insert(new.clone());
        let requests = phone.requests;
        let done = pc.look(phone).unwrap();
        assert_eq!(done.stays[0].why, Why::Unreadable);
        phone.requests - requests == 2
    };
    assert!(tries(&mut phone, &mut pc, 1));
    assert!(tries(&mut phone, &mut pc, 120));
    assert!(!tries(&mut phone, &mut pc, 120));
    assert!(tries(&mut phone, &mut pc, 600));
    assert!(!tries(&mut phone, &mut pc, 600));
    assert!(tries(&mut phone, &mut pc, 3600));
    // Somebody waits for it.
    pc.known.try_everything();
    assert!(tries(&mut phone, &mut pc, 1));
    pc.known.try_everything();
    phone.hiccups.clear();
    assert!(pc.look(&mut phone).unwrap().stays.is_empty());
    assert_eq!(pc.called("New").len(), 1);
    is_quiet(&mut phone, &mut pc);
}

/// A newer Doma on the laptop has written it. Here it is only a file.
#[test]
fn an_entry_that_nobody_can_read_here_is_left_alone() {
    let (mut phone, mut pc, key, id) = both();
    pc.entries.remove(&id);
    pc.locked.insert(id.clone());
    phone.set(&key, "password", "two");
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(pc.entries.len(), 0);
    let line = (done.stays[0].title.as_str(), &done.stays[0].why);
    assert_eq!(line, ("Shop", &Why::Locked));
    // The update has come.
    pc.locked.clear();
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, field::PASSWORD), "two");
}

struct Random(u64);

impl Random {
    fn below(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % below
    }
}

/// A phone, a PC and a laptop do things at random, while networks break, answers get lost and the power fails. In the end, all three are the
/// same, and no password that anybody has typed is gone. `DOMA_SEEDS=3000` tries more of them, which takes a minute.
#[test]
fn whatever_happens_all_three_are_the_same_in_the_end() {
    let seeds = std::env::var("DOMA_SEEDS").ok();
    let seeds: u64 = seeds.and_then(|seeds| seeds.parse().ok()).unwrap_or(
        // The app of 1Password takes ten times as long.
        if world::is_app() { 40 } else { 300 },
    );
    let doubles: Vec<u64> = (0..seeds).filter(|seed| lives(*seed)).collect();
    // One computer sees an item before it moves, the other one after that, and somebody changes it on both, or there and on the phone. Then
    // there are two, because both could be the right one. That is as seldom as it sounds.
    assert!(doubles.len() as u64 * 500 <= seeds, "{doubles:?}");
}

/// One story. Whether there are two of something in the end.
fn lives(seed: u64) -> bool {
    let mut random = Random(seed * 7919 + 1);
    let (mut phone, mut pcs) = (Phone::new(), [Pc::new("pc"), Pc::new("laptop")]);
    let mut typed: Vec<(String, String)> = Vec::new();
    let mut made = 0;
    // For whoever has to find out what a seed does.
    let mut story: Vec<String> = Vec::new();
    for step in 0..60 {
        let new = format!("password {step}");
        let which = random.below(2);
        let keys: Vec<Key> = phone.there().map(|thing| thing.item.key.clone()).collect();
        let ids: Vec<Id> = pcs[which].there().map(|(id, _)| id.clone()).collect();
        let key = (!keys.is_empty()).then(|| keys[random.below(keys.len().max(1))].clone());
        let id = (!ids.is_empty()).then(|| ids[random.below(ids.len().max(1))].clone());
        let site = format!("https://{made}.example");
        let what = random.below(16);
        story.push(format!("{step}: {what} {} {key:?} {id:?}", pcs[which].name));
        match (what, key, id) {
            (0, ..) => {
                made += 1;
                let key = phone.login(&format!("Login {made}"), &site, "sam", &new);
                phone.change(&key, |thing| thing.passkey = Some(thing.item.title.clone()));
                typed.push((format!("Login {made}"), new));
            }
            (1, ..) => {
                made += 1;
                pcs[which].login(&mut phone, &format!("Login {made}"), &site, "sam", &new);
                typed.push((format!("Login {made}"), new));
            }
            (2 | 3, Some(key), _) => {
                phone.set(&key, "password", &new);
                typed.push((phone.item(&key).title.clone(), new));
            }
            (4 | 5, _, Some(id)) => {
                pcs[which].set(&mut phone, &id, field::PASSWORD, Some(&new));
                typed.push((pcs[which].text(&id, field::TITLE).into(), new));
            }
            (6, Some(key), _) => phone.set(&key, "notesPlain", &new),
            (7, _, Some(id)) => pcs[which].set(&mut phone, &id, field::NOTE, Some(&new)),
            (8, Some(key), _) if random.below(3) == 0 => phone.delete(&key, true),
            (9, _, Some(id)) if random.below(3) == 0 => pcs[which].delete(&mut phone, &id, true),
            (10, Some(key), _) if random.below(3) == 0 => {
                phone.move_to(&key, [SECOND, OWN][random.below(2)]);
            }
            (11, ..) => {
                let [pc, laptop] = &mut pcs;
                meet(pc, laptop);
            }
            _ => {
                let any = random.below(ids.len().max(1));
                match random.below(6) {
                    3 if !ids.is_empty() => {
                        let id = ids[any].clone();
                        pcs[which].types = Some((id, field::PASSWORD, new));
                    }
                    0 => phone.fails = Some((random.below(5), Trouble::NoNetwork)),
                    1 => phone.loses_answer = true,
                    2 => pcs[which].dies = Some(random.below(4)),
                    _ => {}
                }
                let done = pcs[which].look(&mut phone);
                let done = done.map(|done| (done.came, done.went, done.waits, done.trouble));
                story.push(format!("    {done:?}"));
                let known = &mut pcs[which].known;
                known.agreed = pcs[which].entries.keys().cloned().collect();
            }
        }
    }

    // Everything works again, and nobody touches anything.
    let told = |story: &[String]| format!("seed {seed}\n{}", story.join("\n"));
    (phone.fails, phone.loses_answer) = (None, false);
    phone.clock += 3600;
    let mut quiet = 0;
    for round in 0.. {
        assert!(round < 20, "it never gets quiet, {}", told(&story));
        let writes = phone.writes.len();
        let mut has_changed = false;
        for pc in &mut pcs {
            (pc.dies, pc.types) = (None, None);
            pc.known.agreed = pc.entries.keys().cloned().collect();
            let steps = pc.steps;
            match pc.look(&mut phone) {
                Ok(done) => assert_eq!(done.trouble, None, "{}", told(&story)),
                // Everything was deleted.
                Err(why) => assert_eq!(why, Trouble::Empty, "{}", told(&story)),
            }
            has_changed |= pc.steps != steps;
        }
        let [pc, laptop] = &mut pcs;
        has_changed |= meet(pc, laptop) || phone.writes.len() != writes;
        quiet = if has_changed { 0 } else { quiet + 1 };
        if quiet == 2 {
            break;
        }
    }

    if phone.there().next().is_none() {
        return false;
    }
    let there = phone.there();
    let there = there.map(|t| (t.item.title.clone(), value(&t.item, "password").to_owned()));
    let mut there: Vec<(String, String)> = there.collect();
    there.sort();
    for pc in &pcs {
        let own = pc.there().filter(|(id, _)| !pc.is_put_away(id));
        let text = |entry: &doma_vault::Entry, name| entry.get(name).unwrap_or_default().to_owned();
        let own = own.map(|(_, entry)| (text(entry, field::TITLE), text(entry, field::PASSWORD)));
        let mut own: Vec<(String, String)> = own.collect();
        own.sort();
        assert_eq!(own, there, "{}, {}", pc.name, told(&story));
    }
    let meanwhile = pcs.iter().flat_map(|pc| &pc.typed);
    typed.extend(meanwhile.map(|password| ("meanwhile".into(), password.clone())));
    for (title, password) in &typed {
        let in_doma = pcs[0].entries.values().any(|own| {
            let mut fields = own
                .entry
                .fields()
                .filter(|(name, _)| *name == field::PASSWORD);
            fields.any(|(_, values)| values.iter().any(|v| v.text.as_deref() == Some(password)))
        });
        let at_1password = phone.things.values().any(|thing| {
            let mut earlier = thing.item.earlier.iter();
            value(&thing.item, "password") == password
                || earlier.any(|text| text.reveal() == password)
        });
        assert!(
            in_doma || at_1password,
            "{password} of {title} is gone, {}",
            told(&story)
        );
    }
    for thing in phone.there() {
        let passkey = thing.passkey.as_ref();
        assert!(passkey.is_none_or(|passkey| *passkey == thing.item.title));
    }
    for write in &phone.writes {
        let Write::Change { fields, .. } = write else {
            continue;
        };
        // Nothing but passwords and notes was ever changed.
        assert!(fields.len() <= 2, "{fields:?}, {}", told(&story));
    }
    let titles: BTreeSet<&String> = there.iter().map(|(title, _)| title).collect();
    let is_double = titles.len() != there.len();
    if is_double {
        println!("{there:?}\n{}", told(&story));
    }
    is_double
}
