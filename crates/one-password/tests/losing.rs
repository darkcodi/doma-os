//! In which order of events could something be lost, doubled, brought back or overwritten by something older? Each of these was a mistake once.
//! `losing_random.rs` looks for more of them.

#[allow(dead_code)]
mod world;

use doma_keys::one_password::{Fate, Got, Item, Key, List, MARK, Sort, Trouble, Why, Write};
use doma_keys::{Id, Kind, NewEntry, Secret, field};
use doma_one_password::{Applied, Entry, Here, Kept, Known, Short, Step, There, id_for, look};
use doma_vault::{InMemory, Stamp, Vault};
use std::sync::Arc;
use world::{ACCOUNT, OWN, Pc, Phone, SECOND, SHARED, meet, piece, time, value};

fn both() -> (Phone, Pc, Key, Id) {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let key = phone.login("Shop", "https://shop.example", "sam", "one");
    phone.login("Other", "https://other.example", "sam", "x");
    pc.look(&mut phone).unwrap();
    let id = pc.one("Shop");
    (phone, pc, key, id)
}

/// As often as it takes, with everything in order.
fn settle(phone: &mut Phone, pcs: &mut [&mut Pc]) {
    phone.clock += 3600;
    for _ in 0..6 {
        for pc in pcs.iter_mut() {
            let _ = pc.look(phone);
        }
        if let [pc, laptop] = pcs {
            meet(pc, laptop);
        }
    }
}

fn titled(phone: &Phone, title: &str) -> usize {
    phone
        .there()
        .filter(|thing| thing.item.title == title)
        .count()
}

// ---- A file of 1Password and the sync ----

/// What stands in an entry from a file that doesn't know the numbers of the vaults.
fn from_odd_file(key: &Key) -> String {
    format!("1password:{}", key.item())
}

/// First the file, then the sync. Everything from the file is at 1Password already.
#[test]
fn a01_after_a_file_the_first_look_doubles_nothing() {
    after_a_file(Key::origin);
    after_a_file(from_odd_file);
}

fn after_a_file(form: fn(&Key) -> String) {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let note = phone.add(
        OWN,
        "SECURE_NOTE",
        "Wi-Fi",
        vec![piece("notesPlain", Sort::Note, "door")],
    );
    let token = phone.add(
        OWN,
        "API_CREDENTIAL",
        "npm",
        vec![piece("credential", Sort::Hidden, "npm_x")],
    );
    let bare = phone.add(
        OWN,
        "LOGIN",
        "Safe",
        vec![piece("password", Sort::Password, "1234")],
    );
    for (key, kind, fields) in [
        (
            &note,
            Kind::Note,
            vec![
                (field::TITLE, "Wi-Fi"),
                (field::NOTE, "door"),
                (field::TAG, OWN),
            ],
        ),
        (
            &token,
            Kind::Token,
            vec![
                (field::TITLE, "npm"),
                (field::TOKEN, "npm_x"),
                (field::TAG, OWN),
            ],
        ),
        (
            &bare,
            Kind::Login,
            vec![
                (field::TITLE, "Safe"),
                (field::PASSWORD, "1234"),
                (field::TAG, OWN),
            ],
        ),
    ] {
        let id = pc.add(&mut phone, &kind, &fields);
        pc.set(&mut phone, &id, field::FROM, Some(&form(key)));
    }
    settle(&mut phone, &mut [&mut pc]);
    let here = ["Wi-Fi", "npm", "Safe"].map(|title| pc.called(title).len());
    let there = ["Wi-Fi", "npm", "Safe"].map(|title| titled(&phone, title));
    assert_eq!((here, there), ([1, 1, 1], [1, 1, 1]));
}

/// First the sync, then the file on top.
#[test]
fn a02_a_file_on_top_of_the_sync_doubles_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let mut vault = Vault::new(
        &folder.path().join("set"),
        Arc::new(InMemory::default()),
        "pc",
    )
    .unwrap();
    let (phone, pc, key, id) = both();
    let own = &pc.entries[&id];
    let path = format!("entries/{}/{}", &id.as_str()[..1], &id.as_str()[1..]);
    vault.put_all([(path, own.entry.clone())].into()).unwrap();
    let item = phone.item(&key);
    let mut new = NewEntry::login("Shop", "https://shop.example", "sam", Secret::new("one"))
        .with(field::FROM, &key.origin());
    (new.made, new.changed) = (Some(item.made), Some(item.changed));
    let done = vault.import(&[new], 1_900_000_000_000).unwrap();
    assert_eq!((done.new, vault.entries().count()), (0, 1));
}

/// The same, and the item has moved to another vault since the file was made.
#[test]
fn a03_an_older_file_on_top_after_a_move_doubles_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let mut vault = Vault::new(
        &folder.path().join("set"),
        Arc::new(InMemory::default()),
        "pc",
    )
    .unwrap();
    let (mut phone, mut pc, key, id) = both();
    phone.move_to(&key, SECOND);
    pc.look(&mut phone).unwrap();
    let path = format!("entries/{}/{}", &id.as_str()[..1], &id.as_str()[1..]);
    vault
        .put_all([(path, pc.entries[&id].entry.clone())].into())
        .unwrap();
    let new = NewEntry::login("Shop", "https://shop.example", "sam", Secret::new("one"))
        .with(field::FROM, &key.origin());
    let done = vault.import(&[new], 1_900_000_000_000).unwrap();
    assert_eq!((done.new, vault.entries().count()), (0, 1));
}

/// A file, months later some are deleted on the phone, and then the sync begins.
#[test]
fn a04_what_was_deleted_on_the_phone_before_the_sync_doesnt_go_there_again() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    phone.login("Other", "https://other.example", "sam", "x");
    let old = phone.login("Old", "https://old.example", "sam", "x");
    let id = pc.login(&mut phone, "Old", "https://old.example", "sam", "x");
    pc.set(&mut phone, &id, field::FROM, Some(&old.origin()));
    phone.delete(&old, true);
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(titled(&phone, "Old"), 0);
}

/// 200 rows of a browser, with passwords from years ago.
#[test]
fn a05_a_table_on_top_doesnt_send_hundreds_of_old_logins_without_a_word() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    for number in 0..200 {
        phone.login(
            &format!("Site {number}"),
            &format!("https://{number}.example"),
            "sam",
            "new",
        );
    }
    pc.look(&mut phone).unwrap();
    for number in 0..200 {
        pc.login(
            &mut phone,
            &format!("{number}.example"),
            &format!("https://{number}.example"),
            "sam",
            "old",
        );
    }
    let done = pc.look(&mut phone).unwrap();
    assert_eq!((done.went, done.asks.new_here.len()), (0, 200));
    pc.known.agreed = done.asks.all().cloned().collect();
    assert_eq!(pc.look(&mut phone).unwrap().went, 200);
}

// ---- 1Password answers half ----

#[test]
fn b01_an_item_that_cant_be_read_once_comes_with_the_next_look() {
    let (mut phone, mut pc, ..) = both();
    let new = phone.login("New", "https://new.example", "sam", "x");
    phone.hiccups.insert(new);
    pc.look(&mut phone).unwrap();
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.called("New").len(), 1);
}

/// And the same for a new password of one that is here.
#[test]
fn b02_a_new_password_that_cant_be_read_once_comes_with_the_next_look() {
    let (mut phone, mut pc, key, id) = both();
    phone.set(&key, "password", "two");
    phone.hiccups.insert(key);
    pc.look(&mut phone).unwrap();
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.text(&id, field::PASSWORD), "two");
}

/// The vault refuses one, because it is too large.
struct Refuses<'a>(&'a mut Pc, Id);

impl Here for Refuses<'_> {
    fn all(&mut self) -> Result<Vec<Short>, Trouble> {
        self.0.all()
    }
    fn entry(&mut self, id: &Id) -> Result<Option<Entry>, Trouble> {
        self.0.entry(id)
    }
    fn apply(&mut self, step: Step) -> Result<Applied, Trouble> {
        match step.id == self.1 {
            true => Ok(Applied::Refused("This is too large for Doma Keys.".into())),
            false => self.0.apply(step),
        }
    }
}

#[test]
fn b03_one_that_the_vault_doesnt_take_stops_no_other() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let keys: Vec<Key> = (0..9)
        .map(|number| {
            phone.login(
                &format!("Site {number}"),
                &format!("https://{number}.example"),
                "sam",
                "x",
            )
        })
        .collect();
    let large = id_for(ACCOUNT, &keys[0]);
    let (mut known, mut kept) = (
        Known {
            has_begun: true,
            ..Known::default()
        },
        Kept::new(),
    );
    let mut last = None;
    for _ in 0..3 {
        let now = time(phone.clock);
        let mut here = Refuses(&mut pc, large.clone());
        last = Some(look(&mut here, &mut phone, &mut known, &mut kept, now).unwrap());
    }
    assert_eq!(pc.there().count(), 8);
    let stays = last.unwrap().stays;
    assert_eq!((stays.len(), stays[0].title.as_str()), (1, "Site 0"));
    assert_eq!(
        stays[0].why,
        Why::Refused("This is too large for Doma Keys.".into())
    );
}

/// A list and an answer from a moment ago, from a server that hasn't heard of the new one yet.
struct Late<'a>(&'a mut Phone, List, Vec<Key>);

impl There for Late<'_> {
    fn list(&mut self) -> Result<List, Trouble> {
        Ok(self.1.clone())
    }
    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        self.0.get(keys)
    }
    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        Ok(keys
            .iter()
            .map(|key| {
                if self.2.contains(key) {
                    Fate::There
                } else {
                    Fate::Gone
                }
            })
            .collect())
    }
    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        self.0.write(write)
    }
}

#[test]
fn b04_one_late_answer_doesnt_delete_what_was_just_made() {
    let (mut phone, mut pc, ..) = both();
    let old = phone.whole_list();
    let keys = old.lines.iter().map(|line| line.key.clone()).collect();
    pc.login(&mut phone, "New", "https://new.example", "sam", "x");
    pc.look(&mut phone).unwrap();
    let (mut known, mut kept) = (pc.known.clone(), Kept::new());
    let now = time(phone.clock);
    look(
        &mut pc,
        &mut Late(&mut phone, old, keys),
        &mut known,
        &mut kept,
        now,
    )
    .unwrap();
    pc.known = known;
    let at_once = pc.called("New").len();
    settle(&mut phone, &mut [&mut pc]);
    println!("at once {at_once}, later {}", pc.called("New").len());
    assert_eq!(pc.called("New").len(), 1);
}

// ---- Deleting and bringing back ----

/// What never was at 1Password isn't deleted from there. A passkey that is only here opens an account that nothing else opens.
#[test]
fn c01_a_passkey_of_doma_outlives_its_item() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, "passkey/x", Some("only here"));
    pc.look(&mut phone).unwrap();
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    assert!(
        pc.entries[&id].entry.deleted().is_none(),
        "after 30 days, the passkey is gone for good"
    );
}

/// Its file went away when it came into Doma, and somebody tidies up on the phone.
#[test]
fn c02_an_ssh_key_from_this_computer_outlives_its_item() {
    let (mut phone, mut pc, ..) = both();
    let public = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
    let fields = [
        (field::TITLE, "PC"),
        (field::PUBLIC_KEY, public),
        (field::PRIVATE_KEY, "a file of OpenSSH"),
        (
            field::FROM,
            "ssh:SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU",
        ),
    ];
    let own = pc.add(&mut phone, &Kind::SshKey, &fields);
    let pieces = vec![
        piece("private_key", Sort::PrivateKey, "the same key"),
        piece("public_key", Sort::PublicKey, public),
    ];
    let key = phone.add(OWN, "SSH_KEY", "PC", pieces);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.key(&own), Some(key.clone()));
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    assert!(pc.entries[&own].entry.deleted().is_none());
}

/// A wrong click here, and back again a minute later.
#[test]
fn c03_deleted_here_and_brought_back_here_is_everywhere_again() {
    let (mut phone, mut pc, _, id) = both();
    pc.delete(&mut phone, &id, true);
    pc.look(&mut phone).unwrap();
    pc.delete(&mut phone, &id, false);
    let done = pc.look(&mut phone).unwrap();
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.called("Shop").len(), 1);
    assert!(
        !pc.is_put_away(&id),
        "Firefox doesn't offer it, and what the window says is {:?}",
        done.stays
    );
    assert_eq!(titled(&phone, "Shop"), 1);
}

/// The same within the second in which it goes into the archive.
#[test]
fn c04_brought_back_while_it_goes_into_the_archive() {
    let (mut phone, mut pc, key, id) = both();
    pc.delete(&mut phone, &id, true);
    let own = id.clone();
    pc.then = Some((0, Box::new(move |pc| pc.delete_now(&own, false))));
    pc.look(&mut phone).unwrap();
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.called("Shop").len(), 1);
    assert!(!phone.item(&key).is_archived || titled(&phone, "Shop") == 1);
    assert!(!pc.is_put_away(&id));
}

/// The phone has put a login into the archive, and somebody deletes it here, too. Who brings it back later has it everywhere again, whether or
/// not Doma has looked in between.
#[test]
fn c07_brought_back_after_the_phone_had_archived_it() {
    for looks_between in [true, false] {
        let (mut phone, mut pc, key, id) = both();
        phone.archive(&key, true);
        pc.look(&mut phone).unwrap();
        assert!(pc.is_put_away(&id));
        pc.delete(&mut phone, &id, true);
        if looks_between {
            pc.look(&mut phone).unwrap();
        }
        pc.delete(&mut phone, &id, false);
        assert!(!pc.is_put_away(&id), "Firefox offers it at once");
        settle(&mut phone, &mut [&mut pc]);
        assert_eq!(pc.one("Shop"), id);
        assert!(!pc.is_put_away(&id));
        let new = pc.key(&id).unwrap();
        assert_ne!(new, key);
        assert_eq!(phone.password(&new), "one");
        // The one from before stays where the phone has put it, and nobody sees it twice.
        assert!(phone.item(&key).is_archived);
        assert_eq!(titled(&phone, "Shop"), 1);
    }
}

/// The same, and the laptop sees the new item before it hears that anybody has deleted anything.
#[test]
fn c08_what_the_phone_had_archived_comes_back_once_on_both_computers() {
    for hears_of_it in [true, false] {
        let (mut phone, mut pc, key, id) = both();
        let mut laptop = Pc::new("laptop");
        laptop.look(&mut phone).unwrap();
        phone.archive(&key, true);
        pc.look(&mut phone).unwrap();
        laptop.look(&mut phone).unwrap();
        pc.delete(&mut phone, &id, true);
        if hears_of_it {
            meet(&mut pc, &mut laptop);
        }
        pc.delete(&mut phone, &id, false);
        pc.look(&mut phone).unwrap();
        laptop.look(&mut phone).unwrap();
        settle(&mut phone, &mut [&mut pc, &mut laptop]);
        assert_eq!((pc.one("Shop"), laptop.one("Shop")), (id.clone(), id));
        assert_eq!(titled(&phone, "Shop"), 1);
    }
}

/// The laptop deletes a login and is off for a month. The phone has given it another password since then, and uses it every day.
#[test]
fn c05_a_month_later_a_login_in_use_doesnt_go_into_the_archive() {
    let (mut phone, mut laptop, key, id) = both();
    laptop.delete(&mut phone, &id, true);
    phone.clock += 20 * 24 * 3600;
    phone.set(&key, "password", "two");
    phone.clock += 11 * 24 * 3600;
    // It opens, and what was deleted more than 30 days ago is let go of.
    laptop.erase(&id);
    laptop.look(&mut phone).unwrap();
    assert!(!phone.item(&key).is_archived);
}

/// A new password on the laptop, on a journey. The phone deletes the item, and the PC lets go of the entry after 30 days.
#[test]
fn c06_erasing_never_takes_a_password_that_nobody_has_seen() {
    let at = |time: u64, by: &str| Stamp {
        time,
        by: by.into(),
    };
    let mut pc = doma_vault::Entry::new("login", at(1, "pc"));
    pc.set("password", Some("one"), at(1, "pc"));
    let mut laptop = pc.clone();
    laptop.set("password", Some("from the journey"), at(1000, "laptop"));
    pc.delete(at(2000, "1password"));
    pc.tidy(2000, 2001 + 30 * 24 * 60 * 60 * 1000);
    assert!(pc.is_erased());
    let both = pc.merge(&laptop);
    let has = both.get("password").is_some() || !both.earlier("password").is_empty();
    assert!(
        has,
        "it is gone from both, and nobody has seen it in Deleted"
    );
}

/// The same with everything in between, and the laptop looks at 1Password first.
#[test]
fn c07_a_laptop_that_comes_back_after_the_item_is_gone() {
    let (mut phone, mut pc, key, id) = both();
    let mut laptop = Pc::new("laptop");
    laptop.look(&mut phone).unwrap();
    laptop.set(&mut phone, &id, field::PASSWORD, Some("from the journey"));
    phone.clock += 100;
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    phone.clock += 31 * 24 * 3600;
    // What `erase` leaves, with the same rule for the other computer.
    let own = pc.entries.get_mut(&id).unwrap();
    own.entry.erase();
    own.notes.retain(|name, _| !name.starts_with("common/"));
    laptop.look(&mut phone).unwrap();
    meet(&mut pc, &mut laptop);
    settle(&mut phone, &mut [&mut pc, &mut laptop]);
    let there = phone
        .there()
        .any(|thing| value(&thing.item, "password") == "from the journey");
    assert!(
        there && pc.called("Shop").len() == 1,
        "in the archive: {}",
        phone
            .things
            .values()
            .any(|thing| thing.item.is_archived
                && value(&thing.item, "password") == "from the journey")
    );
}

/// Somebody makes a login and throws it away again, while it is on its way there.
#[test]
fn c08_deleted_while_it_goes_there_stays_deleted() {
    let (mut phone, mut pc, ..) = both();
    let new = pc.login(&mut phone, "New", "https://new.example", "sam", "x");
    let own = new.clone();
    pc.then = Some((0, Box::new(move |pc| pc.delete_now(&own, true))));
    pc.look(&mut phone).unwrap();
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!((pc.called("New").len(), titled(&phone, "New")), (0, 0));
}

/// The same while others go there before it, which takes a second for each.
#[test]
fn c09_deleted_before_it_goes_there_never_gets_there() {
    let (mut phone, mut pc, ..) = both();
    let one = pc.login(&mut phone, "New 1", "https://one.example", "sam", "x");
    let two = pc.login(&mut phone, "New 2", "https://two.example", "sam", "x");
    let (first, last) = (one.clone().min(two.clone()), one.max(two));
    let title = pc.text(&last, field::TITLE).to_owned();
    let own = last.clone();
    // After the first one was sent, when its answer is written down.
    pc.then = Some((0, Box::new(move |pc| pc.delete_now(&own, true))));
    pc.look(&mut phone).unwrap();
    assert!(pc.key(&first).is_some());
    let has_gone_there = phone.things.values().any(|thing| thing.item.title == title);
    settle(&mut phone, &mut [&mut pc]);
    assert!(pc.called(&title).is_empty(), "it is back here");
    assert_eq!(titled(&phone, &title), 0);
    assert!(!has_gone_there);
}

/// Ten in each look, because 1Password hears of them bit by bit.
#[test]
fn c10_a_slow_deletion_of_many_waits_for_a_click_too() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let keys: Vec<Key> = (0..400)
        .map(|number| {
            phone.login(
                &format!("Site {number}"),
                &format!("https://{number}.example"),
                "sam",
                "x",
            )
        })
        .collect();
    pc.look(&mut phone).unwrap();
    let mut asked = false;
    for some in keys[..200].chunks(10) {
        some.iter().for_each(|key| phone.delete(key, true));
        asked |= !pc.look(&mut phone).unwrap().asks.is_empty();
    }
    assert!(
        asked,
        "{} are left of 400, and nobody was asked",
        pc.there().count()
    );
}

/// Two items for the same login. The PC changes the password of one, and somebody tidies up on the phone and deletes that one.
#[test]
fn c11_a_new_password_counts_more_than_a_deletion_also_with_a_twin() {
    let (mut phone, mut pc, key, id) = both();
    phone.login("Shop again", "https://shop.example", "sam", "one");
    pc.look(&mut phone).unwrap();
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    phone.delete(&key, true);
    settle(&mut phone, &mut [&mut pc]);
    let there = phone
        .there()
        .any(|thing| value(&thing.item, "password") == "two");
    let here = pc
        .there()
        .any(|(_, entry)| entry.get(field::PASSWORD) == Some("two"));
    assert!(
        there && here,
        "there {there}, here {here}: only the old password is left"
    );
}

/// It has moved, and somebody gets the old one out of Recently Deleted.
#[test]
fn c12_the_old_one_of_a_move_comes_back() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, "passkey/x", Some("made here"));
    let new = phone.move_to(&key, SECOND);
    pc.look(&mut phone).unwrap();
    phone.set(&new, "password", "two");
    pc.look(&mut phone).unwrap();
    phone.delete(&key, false);
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.called("Shop").len(), 2);
    assert_eq!(
        pc.key(&id),
        Some(new),
        "the entry with the passkey belongs to the one in use"
    );
    assert_eq!(pc.text(&id, field::PASSWORD), "two");
}

// ---- Fields ----

/// There is a vault *shared* and a tag *shared*.
#[test]
fn d01_a_tag_that_is_called_like_a_vault_stays() {
    let (mut phone, mut pc, key, id) = both();
    let family = phone.add(
        "shared",
        "LOGIN",
        "Family",
        vec![piece("password", Sort::Password, "x")],
    );
    phone.change(&key, |thing| {
        thing.item.tags = vec!["shared".into(), "work".into()]
    });
    pc.look(&mut phone).unwrap();
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(phone.item(&key).tags, ["shared", "work"]);
    let _ = family;
}

/// The site has given out a new secret: the old field goes, a new one comes.
#[test]
fn d02_a_new_one_time_code_is_the_code() {
    let (mut phone, mut pc, key, id) = both();
    phone.change(&key, |thing| {
        thing.item.pieces.push(piece(
            "TOTP_1",
            Sort::Code,
            "otpauth://totp/a?secret=JBSWY3DP",
        ));
    });
    pc.look(&mut phone).unwrap();
    assert!(pc.text(&id, field::CODE).contains("JBSWY3DP"));
    phone.change(&key, |thing| {
        thing.item.pieces.retain(|piece| piece.id != "TOTP_1");
        thing.item.pieces.push(piece(
            "TOTP_2",
            Sort::Code,
            "otpauth://totp/a?secret=GEZDGNBV",
        ));
    });
    settle(&mut phone, &mut [&mut pc]);
    let names: Vec<&str> = pc.entries[&id].entry.names().collect();
    assert!(pc.text(&id, field::CODE).contains("GEZDGNBV"), "{names:?}");
}

/// The item had no user name. Somebody types one here, and the phone changes the password.
#[test]
fn d03_a_user_name_that_was_missing_there_stays() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    phone.login("Other", "https://other.example", "sam", "x");
    let key = phone.login("Shop", "https://shop.example", "", "one");
    pc.look(&mut phone).unwrap();
    let id = pc.one("Shop");
    pc.set(&mut phone, &id, field::USER, Some("sam"));
    phone.set(&key, "password", "two");
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.text(&id, field::PASSWORD), "two");
    assert_eq!(
        (
            pc.text(&id, field::USER),
            value(phone.item(&key), "username")
        ),
        ("sam", "sam")
    );
}

/// `op` can't add a second website, so it is only here.
#[test]
fn d04_a_website_that_is_only_here_stays() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, "website 2", Some("https://second.example"));
    pc.look(&mut phone).unwrap();
    phone.change(&key, |thing| {
        thing.item.websites = vec!["https://shop.example/new".into()]
    });
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.text(&id, field::WEBSITE), "https://shop.example/new");
    assert_eq!(pc.text(&id, "website 2"), "https://second.example");
}

/// The phone has another user name and password a moment before the write of the PC, which only has a password.
#[test]
fn d05_the_same_moment_makes_no_mixed_pair() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::PASSWORD, Some("for sam"));
    let own = key.clone();
    phone.before_write = Some(Box::new(move |phone| {
        phone.change(&own, |thing| {
            thing.item.pieces[0] = piece("username", Sort::User, "sam-2");
            thing.item.pieces[1] = piece("password", Sort::Password, "for sam-2");
        });
    }));
    settle(&mut phone, &mut [&mut pc]);
    let there = (value(phone.item(&key), "username"), phone.password(&key));
    assert!(
        [("sam", "for sam"), ("sam-2", "for sam-2")].contains(&there),
        "{there:?}"
    );
}

/// The same moment with a note. **Nobody but 1Password's own history has what the phone has typed,** because `op` can't say *only if it is still
/// this version*. So Doma says where to look.
#[test]
fn d06_the_same_moment_says_so() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::NOTE, Some("from the pc"));
    let own = key.clone();
    phone.before_write = Some(Box::new(move |phone| {
        phone.set(&own, "notesPlain", "from the phone")
    }));
    settle(&mut phone, &mut [&mut pc]);
    let done = pc.look(&mut phone).unwrap();
    let why: Vec<&Why> = done.stays.iter().map(|stay| &stay.why).collect();
    if world::is_app() {
        // The app can say it, so both are here and nobody has to look anywhere.
        let mut all = pc.earlier(&id, field::NOTE);
        all.push(pc.text(&id, field::NOTE));
        assert!(all.contains(&"from the phone") && all.contains(&"from the pc"));
        return assert!(why.is_empty(), "{why:?}");
    }
    assert_eq!(why, [&Why::SameMoment]);
    assert_eq!(done.stays[0].id, Some(id));
}

/// First the password on the phone, then on the PC, then a tag on the phone. 1Password only says when the item was changed last, so the wrong
/// one of the two counts. It is the same on both sides, and the other one isn't lost.
#[test]
fn d07_an_older_password_that_counts_leaves_the_newer_one_among_the_earlier_ones() {
    let (mut phone, mut pc, key, id) = both();
    phone.set(&key, "password", "first");
    pc.set(&mut phone, &id, field::PASSWORD, Some("then"));
    phone.change(&key, |thing| thing.item.tags = vec!["work".into()]);
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(
        (pc.text(&id, field::PASSWORD), phone.password(&key)),
        ("first", "first")
    );
    assert_eq!(pc.earlier(&id, field::PASSWORD)[0], "then");
}

/// Two years old there, and from yesterday here. Nobody has looked before.
#[test]
fn d08_the_first_time_an_old_password_doesnt_take_the_place_of_a_newer_one() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let key = phone.login("Shop", "https://shop.example", "sam", "from long ago");
    phone.clock += 700 * 24 * 3600;
    let id = pc.login(
        &mut phone,
        "Shop",
        "https://shop.example",
        "sam",
        "from yesterday",
    );
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(
        (pc.text(&id, field::PASSWORD), phone.password(&key)),
        ("from yesterday", "from yesterday")
    );
}

#[test]
fn d09_what_somebody_has_forgotten_stays_forgotten() {
    let (mut phone, mut pc, key, id) = both();
    pc.entries.get_mut(&id).unwrap().entry.forget_earlier();
    phone.set(&key, "password", "two");
    pc.look(&mut phone).unwrap();
    pc.entries.get_mut(&id).unwrap().entry.forget_earlier();
    phone.set(&key, "password", "three");
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.earlier(&id, field::PASSWORD), ["two"]);
}

// ---- Two computers ----

/// A copy on the phone, for a second account at the same site. It has the hidden number of the first one.
#[test]
fn e01_a_copy_of_an_item_is_another_entry_on_every_computer() {
    let mut mixed = Vec::new();
    for rounds in 0..8 {
        let (mut phone, mut pc, ..) = both();
        // So that the copy sometimes comes before the first one.
        (0..rounds).for_each(|_| drop(phone.login("Any", "https://any.example", "sam", "x")));
        let id = pc.login(&mut phone, "Mine", "https://mine.example", "sam", "for sam");
        pc.set(&mut phone, &id, field::NOTE, Some("the note of sam"));
        pc.look(&mut phone).unwrap();
        let copy = phone.copy(&pc.key(&id).unwrap());
        phone.change(&copy, |thing| {
            thing.item.title = "Kim".into();
            thing.item.pieces[0].value = Some(Secret::new("kim"));
            for piece in &mut thing.item.pieces {
                match piece.id.as_str() {
                    "username" => piece.value = Some(Secret::new("kim")),
                    "password" => piece.value = Some(Secret::new("for kim")),
                    "notesPlain" => piece.value = Some(Secret::new("")),
                    _ => {}
                }
            }
        });
        // A new laptop looks at 1Password before the repository.
        let mut laptop = Pc::newcomer("laptop");
        laptop.look(&mut phone).unwrap();
        pc.look(&mut phone).unwrap();
        meet(&mut pc, &mut laptop);
        settle(&mut phone, &mut [&mut pc, &mut laptop]);
        let all = |title: &str, user: &str, password: &str, note: &str| {
            let there = phone.there().filter(|thing| thing.item.title == title);
            let there: Vec<_> = there
                .map(|thing| {
                    ["username", "password", "notesPlain"]
                        .map(|id| value(&thing.item, id).to_owned())
                })
                .collect();
            there == [[user, password, note].map(str::to_owned)]
                && pc.called(title).len() == 1
                && pc.text(&pc.called(title)[0], field::PASSWORD) == password
        };
        if !all("Mine", "sam", "for sam", "the note of sam") || !all("Kim", "kim", "for kim", "") {
            for thing in phone
                .there()
                .filter(|thing| ["Mine", "Kim"].contains(&thing.item.title.as_str()))
            {
                println!(
                    "there {} {} {} {:?} {:?}",
                    thing.item.key,
                    thing.item.title,
                    value(&thing.item, "username"),
                    value(&thing.item, "password"),
                    value(&thing.item, "notesPlain")
                );
            }
            for (id, entry) in pc
                .there()
                .filter(|(_, entry)| ["Mine", "Kim"].contains(&entry.get(field::TITLE).unwrap()))
            {
                println!(
                    "here {:?} {:?} {:?} {:?} {:?} earlier {:?}",
                    pc.key(id),
                    entry.get("title"),
                    entry.get("user"),
                    entry.get("password"),
                    entry.get("note"),
                    pc.earlier(id, "password")
                );
            }
            mixed.push(rounds);
        }
    }
    assert!(mixed.is_empty(), "mixed or doubled in {mixed:?}");
}

/// The PC has a new password that isn't at 1Password yet. The phone changes the title, and a new laptop sees the item for the first time.
#[test]
fn e02_a_new_laptop_doesnt_make_an_old_password_new() {
    let (mut phone, mut pc, key, id) = both();
    pc.set(&mut phone, &id, field::PASSWORD, Some("two"));
    phone.clock += 2 * 24 * 3600;
    phone.change(&key, |thing| thing.item.title = "The shop".into());
    let new = phone.login("New", "https://new.example", "sam", "x");
    let mut laptop = Pc::newcomer("laptop");
    let done = laptop.look(&mut phone).unwrap();
    // The PC may know more about the old ones. What somebody has just made on the phone is here at once.
    assert_eq!((done.holds, laptop.there().count()), (2, 1));
    assert_eq!(laptop.key(&laptop.one("New")), Some(new));
    meet(&mut pc, &mut laptop);
    settle(&mut phone, &mut [&mut pc, &mut laptop]);
    assert_eq!(
        (pc.text(&id, field::PASSWORD), phone.password(&key)),
        ("two", "two")
    );
}

/// The same where 1Password never takes the change: a vault that is only for reading.
#[test]
fn e03_a_new_laptop_doesnt_undo_what_only_doma_has() {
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
    pc.look(&mut phone).unwrap();
    phone.change(&shared, |thing| thing.item.tags = vec!["tv".into()]);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, field::PASSWORD), "mine");
    phone.clock += 2 * 24 * 3600;
    let mut laptop = Pc::newcomer("laptop");
    laptop.look(&mut phone).unwrap();
    meet(&mut pc, &mut laptop);
    settle(&mut phone, &mut [&mut pc, &mut laptop]);
    assert_eq!(pc.text(&id, field::PASSWORD), "mine");
}

/// The entry is from a newer Doma on the laptop, so this one can't read it. It has a passkey that this one doesn't know.
#[test]
fn e04_a_file_from_a_newer_doma_isnt_overwritten() {
    let folder = tempfile::tempdir().unwrap();
    let set = folder.path().join("set");
    let own = Arc::new(InMemory::default());
    drop(Vault::new(&set, own.clone(), "pc").unwrap());
    let (_, pc, _, id) = both();
    let path = format!("entries/{}/{}", &id.as_str()[..1], &id.as_str()[1..]);
    std::fs::create_dir_all(set.join(&path).parent().unwrap()).unwrap();
    std::fs::write(set.join(&path), b"DOMA KEYS 2\nfrom a newer one").unwrap();
    let mut vault = Vault::open(&set, own, "pc").unwrap();
    assert_eq!(vault.newer(), 1);
    // To `look`, there is no such entry. So it makes it.
    assert!(vault.get(&path).is_none());
    let _ = vault.put_all([(path, pc.entries[&id].entry.clone())].into());
    assert_eq!(
        vault.newer(),
        1,
        "the file from the newer Doma is overwritten"
    );
}

// ---- Vaults and accounts ----

/// The box for a vault is off, and the item moves into it, or out of it.
#[test]
fn f01_into_a_vault_that_stays_away_isnt_deleted() {
    for vault in [SECOND, SHARED] {
        let (mut phone, mut pc, key, id) = both();
        let pieces = vec![piece("password", Sort::Password, "x")];
        phone.add(vault, "LOGIN", "Work", pieces);
        pc.known.left_out = [vault.to_owned()].into();
        pc.look(&mut phone).unwrap();
        let new = phone.move_to(&key, vault);
        let done = pc.look(&mut phone).unwrap();
        assert!(
            pc.entries[&id].entry.deleted().is_none(),
            "it is in use, and 30 days later it is gone here"
        );
        assert_eq!(done.stays[0].why, Why::NoVault);
        // The owner wants the vault after all.
        pc.known.left_out.clear();
        settle(&mut phone, &mut [&mut pc]);
        if vault == SECOND {
            assert_eq!(pc.key(&pc.one("Shop")), Some(new));
            assert_eq!(pc.one("Shop"), id);
        }
    }
}

#[test]
fn f02_out_of_a_vault_that_stays_away_isnt_doubled() {
    let (mut phone, mut pc, ..) = both();
    let work = phone.add(
        "shared",
        "LOGIN",
        "Work",
        vec![
            piece("username", Sort::User, "sam"),
            piece("password", Sort::Password, "x"),
        ],
    );
    phone.change(&work, |thing| {
        thing.item.websites = vec!["https://work.example".into()]
    });
    pc.look(&mut phone).unwrap();
    pc.known.left_out = ["shared".to_owned()].into();
    pc.look(&mut phone).unwrap();
    let new = phone.move_to(&work, OWN);
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.called("Work").len(), 1);
    let _ = new;
}

/// From one's own account into that of the family. All items have other numbers there.
#[test]
fn f03_another_account_with_the_same_items_doubles_nothing() {
    let (mut phone, mut pc, ..) = both();
    phone.add(
        OWN,
        "SECURE_NOTE",
        "Wi-Fi",
        vec![piece("notesPlain", Sort::Note, "door")],
    );
    phone.add(
        OWN,
        "LOGIN",
        "Safe",
        vec![piece("password", Sort::Password, "1234")],
    );
    phone.add(
        OWN,
        "CREDIT_CARD",
        "Visa",
        vec![piece("ccnum", Sort::Hidden, "4111")],
    );
    pc.look(&mut phone).unwrap();
    let before = pc.there().count();
    let mut family = Phone::new();
    family.account = "FAMILY".into();
    family.vaults = vec!["family".into()];
    family.own = vec!["family".into()];
    family.clock = phone.clock;
    for thing in phone.there() {
        let new = family.add(
            "family",
            &thing.item.category,
            &thing.item.title,
            thing.item.pieces.clone(),
        );
        // Another number than in the other account.
        let new = Key::new("family", &format!("other{}", new.item()))
            .map(|key| (new, key))
            .unwrap();
        let mut moved = family.things.remove(&new.0).unwrap();
        moved.item.key = new.1.clone();
        moved.item.websites = thing.item.websites.clone();
        family.things.insert(new.1, moved);
    }
    // Signed out, and signed in there.
    pc.known = Known {
        has_begun: true,
        ..Known::default()
    };
    pc.kept = Kept::new();
    settle(&mut family, &mut [&mut pc]);
    assert_eq!(
        (pc.there().count(), family.there().count()),
        (before, before)
    );
}

/// The vault isn't shared any more. A new password here never gets to the phone, and somebody should know.
#[test]
fn f04_a_vault_that_isnt_shared_any_more_says_so() {
    let (mut phone, mut pc, ..) = both();
    let pieces = vec![
        piece("username", Sort::User, "all"),
        piece("password", Sort::Password, "x"),
    ];
    let shared = phone.add("shared", "LOGIN", "Family", pieces);
    pc.look(&mut phone).unwrap();
    phone.vaults = vec![OWN.into()];
    pc.look(&mut phone).unwrap();
    let id = id_for(ACCOUNT, &shared);
    pc.set(&mut phone, &id, field::PASSWORD, Some("new"));
    let done = pc.look(&mut phone).unwrap();
    assert!(!done.stays.is_empty() || done.waits > 0);
}

/// Deleted on the phone, brought back on the PC, and so it is made anew there. Its fields have other numbers now, and the laptop still knows
/// those of the first one.
#[test]
fn g01_the_code_and_the_fields_survive_a_deletion_that_somebody_takes_back() {
    let (mut phone, mut pc, key, id) = both();
    let mut laptop = Pc::new("laptop");
    phone.change(&key, |thing| {
        thing.item.pieces.push(piece(
            "TOTP_1",
            Sort::Code,
            "otpauth://totp/a?secret=JBSWY3DP",
        ));
        thing.item.pieces.push(piece("PIN", Sort::Hidden, "1234"));
    });
    pc.look(&mut phone).unwrap();
    laptop.look(&mut phone).unwrap();
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    laptop.look(&mut phone).unwrap();
    meet(&mut pc, &mut laptop);
    pc.delete(&mut phone, &id, false);
    meet(&mut pc, &mut laptop);
    pc.look(&mut phone).unwrap();
    laptop.look(&mut phone).unwrap();
    settle(&mut phone, &mut [&mut pc, &mut laptop]);
    let new = phone.item(&pc.key(&id).unwrap());
    let there: Vec<&str> = new
        .pieces
        .iter()
        .filter_map(|piece| piece.value.as_ref())
        .map(Secret::reveal)
        .collect();
    assert_eq!(
        (
            pc.text(&id, field::CODE).contains("JBSWY3DP"),
            pc.text(&id, "hidden/PIN")
        ),
        (true, "1234"),
        "1Password has {there:?}"
    );
    assert!(
        there.contains(&"1234") && there.iter().any(|text| text.contains("JBSWY3DP")),
        "{there:?}"
    );
}

/// The same on one computer, if nobody hears that the new one has arrived.
#[test]
fn g02_the_code_survives_a_lost_answer() {
    let (mut phone, mut pc, key, id) = both();
    phone.change(&key, |thing| {
        thing.item.pieces.push(piece(
            "TOTP_1",
            Sort::Code,
            "otpauth://totp/a?secret=JBSWY3DP",
        ));
    });
    pc.look(&mut phone).unwrap();
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    pc.delete(&mut phone, &id, false);
    phone.loses_answer = true;
    pc.look(&mut phone).unwrap();
    settle(&mut phone, &mut [&mut pc]);
    let names: Vec<&str> = pc.entries[&id].entry.names().collect();
    assert!(pc.text(&id, field::CODE).contains("JBSWY3DP"), "{names:?}");
}

/// Somebody deletes a login and brings it back on the PC. It is made anew there, the PC doesn't hear of it, and the laptop sees it first.
#[test]
fn g03_what_the_other_computer_has_brought_back_isnt_there_twice() {
    let (mut phone, mut pc, _, id) = both();
    let mut laptop = Pc::new("laptop");
    laptop.look(&mut phone).unwrap();
    pc.delete(&mut phone, &id, true);
    pc.look(&mut phone).unwrap();
    meet(&mut pc, &mut laptop);
    pc.delete(&mut phone, &id, false);
    phone.loses_answer = true;
    pc.look(&mut phone).unwrap();
    laptop.look(&mut phone).unwrap();
    settle(&mut phone, &mut [&mut pc, &mut laptop]);
    assert_eq!((pc.one("Shop"), laptop.one("Shop")), (id.clone(), id));
    assert_eq!(titled(&phone, "Shop"), 1);
}

/// A login from a file, and right now nobody can list its vault. So nobody can say that it was deleted there.
#[test]
fn b05_what_nobody_can_list_isnt_deleted() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    phone.login("Other", "https://other.example", "sam", "x");
    let old = Key::new(SECOND, "olditem").unwrap();
    let id = pc.login(&mut phone, "Old", "https://old.example", "sam", "x");
    pc.set(&mut phone, &id, field::FROM, Some(&old.origin()));
    let mut list = phone.whole_list();
    list.unread = vec![SECOND.into()];
    let keys = list.lines.iter().map(|line| line.key.clone()).collect();
    let (mut known, mut kept) = (pc.known.clone(), Kept::new());
    let now = time(phone.clock);
    let mut there = Late(&mut phone, list, keys);
    let done = look(&mut pc, &mut there, &mut known, &mut kept, now).unwrap();
    assert_eq!((done.went, done.stays), (0, Vec::new()));
}

/// The phone copies a login for a second account, and that one again for a third. All of them have the number of the entry of the first one in
/// them, which was deleted meanwhile. It stays deleted, and stays what it was.
#[test]
fn g04_a_copy_of_a_copy_never_takes_the_place_of_what_was_deleted() {
    for deletes_here in [true, false] {
        let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
        phone.login("Other", "https://other.example", "sam", "x");
        let id = pc.login(&mut phone, "Shop", "https://shop.example", "sam", "one");
        pc.look(&mut phone).unwrap();
        let first = pc.key(&id).unwrap();
        let copy = |phone: &mut Phone, key: &Key, user: &str| {
            let copy = phone.copy(key);
            phone.set(&copy, "username", user);
            phone.set(&copy, "password", &format!("that of {user}"));
            copy
        };
        let second = copy(&mut phone, &first, "kim");
        pc.look(&mut phone).unwrap();
        match deletes_here {
            true => pc.delete(&mut phone, &id, true),
            false => phone.delete(&first, true),
        }
        pc.look(&mut phone).unwrap();
        copy(&mut phone, &second, "lou");
        settle(&mut phone, &mut [&mut pc]);
        assert!(pc.entries[&id].entry.deleted().is_some());
        assert_eq!(
            (pc.text(&id, field::USER), pc.text(&id, field::PASSWORD)),
            ("sam", "one")
        );
        assert_eq!((pc.called("Shop").len(), titled(&phone, "Shop")), (2, 2));
    }
}

/// It moves away and comes back out of **Recently Deleted**, with its number from before. Then the phone puts it into the archive.
#[test]
fn g05_the_archive_counts_for_one_that_has_its_number_from_before() {
    let (mut phone, mut pc, key, id) = both();
    let moved = phone.move_to(&key, SECOND);
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!(pc.key(&id), Some(moved.clone()));
    phone.delete(&moved, true);
    settle(&mut phone, &mut [&mut pc]);
    phone.delete(&key, false);
    settle(&mut phone, &mut [&mut pc]);
    let own = pc.one("Shop");
    phone.archive(&key, true);
    settle(&mut phone, &mut [&mut pc]);
    assert!(pc.is_put_away(&own), "Firefox still offers it");
}

/// Two entries for one item have become one, such as after an old backup, and the item has the number of the one that gave way in it. The phone
/// moves it to another vault.
#[test]
fn g06_an_item_with_the_number_of_an_entry_that_gave_way_isnt_deleted() {
    let (mut phone, mut pc, key, id) = both();
    let gave_way = pc.login(&mut phone, "Shop", "https://shop.example", "sam", "one");
    pc.entries.get_mut(&gave_way).unwrap().notes = pc.entries[&id].notes.clone();
    pc.delete(&mut phone, &gave_way, true);
    phone.change(&key, |thing| {
        let mark = piece(MARK, Sort::Text, gave_way.as_str());
        thing.item.pieces.push(mark);
    });
    settle(&mut phone, &mut [&mut pc]);
    let moved = phone.move_to(&key, SECOND);
    settle(&mut phone, &mut [&mut pc]);
    assert_eq!((pc.one("Shop"), pc.key(&id)), (id, Some(moved.clone())));
    assert!(!phone.item(&moved).is_archived, "a login in use");
}

/// The same, and the one that gave way knows its item as gone. Whoever deletes the other one has deleted it.
#[test]
fn g07_deleted_stays_deleted_beside_an_entry_that_gave_way() {
    let (mut phone, mut pc, key, id) = both();
    // One of them has a smaller number.
    for _ in 0..4 {
        let gave_way = pc.login(&mut phone, "Shop", "https://shop.example", "sam", "one");
        let mut notes = pc.entries[&id].notes.clone();
        notes.insert(doma_one_password::STATE.into(), (1, "gone".into()));
        pc.entries.get_mut(&gave_way).unwrap().notes = notes;
        pc.delete(&mut phone, &gave_way, true);
    }
    assert!(pc.entries.keys().next() < Some(&id));
    pc.look(&mut phone).unwrap();
    pc.delete(&mut phone, &id, true);
    settle(&mut phone, &mut [&mut pc]);
    assert!(pc.called("Shop").is_empty());
    assert!(phone.item(&key).is_archived);
}
