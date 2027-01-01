//! 1Password by way of its app: the whole way from a look to a made-up app, with everything that goes wrong in between, and with programs that lie.
//!
//! **No test here ever gets at a real app.** The made-up one has a name that comes from the test.

#[allow(dead_code)]
mod world;

use doma_guard::Who;
use doma_keys::door::Peer;
use doma_keys::link::{self, Link};
use doma_keys::one_password::{
    At, AtApp, Changes, Fate, Got, Key, Put, SignIn, Sort, TRIAL, Trouble, Why, Write,
};
use doma_keys::{Id, Secret, field};
use doma_one_password::app::fake::{ACCOUNT, Click, MadeUp, OWN, SHARED, What, World};
use doma_one_password::app::{App, Asking, Places};
use doma_one_password::{Account, Helps, Line, Outcome, There, look, serve};
use jiff::Timestamp;
use serde_json::json;
use std::io::{Read, Write as _};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use world::{Pc, time};

/// The service, as far as it is about the app.
struct Service {
    link: Link,
    asking: Asking,
    changes: Changes,
    /// What the guard says about whoever listens.
    is_it: fn(&Peer) -> Result<(), String>,
    waited: usize,
}

impl Helps for Service {
    fn sign_in(&mut self) -> Option<SignIn> {
        let may = self.asking.takes(Timestamp::now());
        may.then(|| MadeUp::sign_in(self.changes))
    }

    fn signed_in(&mut self, account: &str, device: Secret) {
        assert_eq!(account, OWN);
        assert!(device.is_empty(), "nothing to keep");
        self.asking.ends(None, Timestamp::now());
    }

    fn is_not_in(&mut self, why: &Trouble) {
        self.asking.ends(Some(why), Timestamp::now());
    }

    fn why_not(&self) -> Trouble {
        self.asking.why_not()
    }

    fn connect(&mut self) -> Result<OwnedFd, Trouble> {
        self.link.connect(self.is_it)
    }

    fn waits_for_click(&mut self) {
        self.waited += 1;
    }
}

/// A computer with Doma Keys, its three programs in threads, and 1Password.
struct Computer {
    service: Service,
    pc: Pc,
    app: Arc<MadeUp>,
}

fn computer(name: &str) -> Computer {
    computer_with(name, Arc::new(MadeUp::new(name)))
}

fn computer_with(name: &str, app: Arc<MadeUp>) -> Computer {
    let (own, other) = UnixStream::pair().unwrap();
    let places = app.places();
    // `doma-keys-link`, until the service hangs up.
    std::thread::spawn(move || link::serve(&other, || places.find()));
    let peer = Peer::of(&own).unwrap();
    let mut asking = Asking::default();
    asking.is_wanted();
    Computer {
        service: Service {
            link: Link::new(own, Some(peer)),
            asking,
            changes: Changes::All,
            is_it: |_| Ok(()),
            waited: 0,
        },
        pc: Pc::new(name),
        app,
    }
}

impl Computer {
    fn is_unlocked(&mut self) {
        let asked = self.service.asking.asked();
        self.service.asking.opens(asked, false);
    }

    /// Some looks, while Doma Keys stays open.
    fn open<T>(&mut self, does: impl FnOnce(&mut Looks) -> T) -> T {
        let (own, other) = UnixStream::pair().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let mut app = App::new(&other);
                serve(&other, &mut app)
            });
            let mut looks = Looks {
                line: Line::new(own, &mut self.service),
                pc: &mut self.pc,
            };
            does(&mut looks)
        })
    }

    fn look(&mut self) -> Result<Outcome, Trouble> {
        self.open(|looks| looks.look())
    }
}

struct Looks<'a> {
    line: Line<'a>,
    pc: &'a mut Pc,
}

impl Looks<'_> {
    fn look(&mut self) -> Result<Outcome, Trouble> {
        let pc = &mut *self.pc;
        let (mut known, mut kept) = (std::mem::take(&mut pc.known), std::mem::take(&mut pc.kept));
        let done = look(pc, &mut self.line, &mut known, &mut kept, time(1000));
        (pc.known, pc.kept) = (known, kept);
        done
    }
}

fn at(at: AtApp) -> Trouble {
    Trouble::App(at)
}

/// Somebody changes something in the window of Doma Keys.
fn types(pc: &mut Pc, id: &Id, name: &str, text: &str) {
    let own = pc.entries.get_mut(id).unwrap();
    let at = own.entry.next(time(5000).as_millisecond() as u64, "pc");
    own.entry.set(name, Some(text), at);
}

#[test]
fn a_new_login_of_the_phone_is_here_and_a_quiet_look_is_one_request() {
    let mut own = computer("new");
    own.app.opens();
    own.app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    let app = own.app.clone();
    own.open(|looks| {
        looks.look().unwrap();
        assert_eq!(looks.pc.text(&looks.pc.one("Shop"), field::PASSWORD), "one");
        app.world().calls.clear();
        looks.look().unwrap();
        assert_eq!(app.world().calls, ["VaultsList"]);
        app.world()
            .login("Other", "https://other.example", "sam", "x");
        app.world().calls.clear();
        assert_eq!(looks.look().unwrap().came, 1);
        assert_eq!(
            app.world().calls,
            ["VaultsList", "ItemsList", "ItemsGetAll"]
        );
    });
    // The next day. Everything is known, but for what may have changed in the same second.
    own.service.asking.is_wanted();
    app.world().calls.clear();
    let done = own.look().unwrap();
    assert_eq!((done.same, done.came), (2, 0));
    let reads = app
        .world()
        .calls
        .iter()
        .filter(|call| *call == "ItemsGetAll")
        .count();
    assert!(reads <= 1, "{:?}", app.world().calls);
    assert_eq!(app.world().asked, 2, "once each time that Doma Keys opens");
}

#[test]
fn a_change_in_the_same_second_is_seen_too() {
    let mut own = computer("second");
    own.app.opens();
    let key = own
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    let app = own.app.clone();
    own.open(|looks| {
        looks.look().unwrap();
        app.world().change_at_once(&key, |thing| {
            thing.json["fields"][1]["value"] = json!("two");
        });
        looks.look().unwrap();
        assert_eq!(looks.pc.text(&looks.pc.one("Shop"), field::PASSWORD), "two");
    });
}

#[test]
fn changes_go_there_only_for_a_login_that_nobody_needs() {
    let mut own = computer("trial");
    own.service.changes = Changes::Trial;
    own.app.opens();
    let shop = own
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    let trial = own
        .app
        .world()
        .login(&format!("{TRIAL} 1"), "https://test.example", "sam", "one");
    own.app.world().things.get_mut(&trial).unwrap().passkey = Some("a passkey".into());
    own.look().unwrap();
    let (id, test) = (own.pc.one("Shop"), own.pc.one("Doma test 1"));
    for one in [&id, &test] {
        types(&mut own.pc, one, field::PASSWORD, "two");
    }
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert_eq!((done.trouble, done.went, done.waits), (None, 1, 0));
    assert_eq!(done.stays.len(), 1);
    assert_eq!(
        (done.stays[0].id.as_ref(), &done.stays[0].why),
        (Some(&id), &Why::ChangeThere)
    );
    {
        let world = own.app.world();
        assert_eq!(world.value(&shop, "password"), "one");
        assert_eq!(world.value(&trial, "password"), "two");
        assert!(world.things[&trial].passkey.is_some());
        // The app refuses an old version, so the version has to go along.
        assert_eq!(world.things[&trial].json["version"], 3);
    }
    // It isn't tried again and again.
    own.service.asking.is_wanted();
    own.app.world().calls.clear();
    own.look().unwrap();
    assert!(!own.app.world().calls.contains(&"ItemsPut".into()));

    // The owner has seen that the passkey still works.
    own.service.changes = Changes::All;
    own.pc.known.tries_changes();
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert_eq!((done.went, done.stays.len()), (1, 0));
    assert_eq!(own.app.world().value(&shop, "password"), "two");
}

#[test]
fn another_website_goes_there_by_hand() {
    let mut own = computer("website");
    own.app.opens();
    let key = own
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    own.look().unwrap();
    let id = own.pc.one("Shop");
    types(&mut own.pc, &id, field::WEBSITE, "https://new.example");
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert_eq!(done.stays[0].why, Why::ChangeThere);
    // With something else beside it, that goes.
    types(&mut own.pc, &id, field::PASSWORD, "two");
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert_eq!((done.trouble, done.went), (None, 1));
    assert_eq!(done.stays[0].why, Why::Field("website".into()));
    let world = own.app.world();
    assert_eq!(world.value(&key, "password"), "two");
    assert_eq!(
        world.things[&key].json["websites"][0]["url"],
        "https://shop.example"
    );
}

#[test]
fn a_login_of_doma_goes_into_the_own_vault_and_deleting_archives() {
    let mut own = computer("up");
    own.app.opens();
    let mut phone = world::Phone::default();
    let id = own
        .pc
        .login(&mut phone, "Mine", "https://mine.example", "sam", "one");
    own.look().unwrap();
    let key = own.pc.key(&id).unwrap();
    assert_eq!(key.vault(), OWN);
    assert_eq!(own.app.world().value(&key, "password"), "one");
    // Nobody has heard that it arrived, and there is still only one.
    let other = own
        .pc
        .login(&mut phone, "Second", "https://second.example", "sam", "x");
    own.app
        .world()
        .happens
        .push(("ItemsCreate", What::LosesAnswer));
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert_eq!(done.trouble, Some(at(AtApp::HungUp)));
    own.service.asking.is_wanted();
    own.look().unwrap();
    assert_eq!(own.app.world().things.len(), 2);
    assert!(own.pc.key(&other).is_some());

    own.pc.delete(&mut phone, &id, true);
    own.service.asking.is_wanted();
    own.look().unwrap();
    let thing = own.app.world().things[&key].clone();
    assert!(thing.is_archived && !thing.is_deleted);
    // Nobody can read it in there, and nobody has to.
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert_eq!((done.trouble, done.came, done.went), (None, 0, 0));
}

#[test]
fn the_archive_of_the_phone_counts_here_though_nobody_can_read_it() {
    let mut own = computer("archive");
    own.app.opens();
    let old = own
        .app
        .world()
        .login("Old", "https://old.example", "sam", "x");
    own.app
        .world()
        .change(&old, |thing| thing.is_archived = true);
    let key = own
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    own.app
        .world()
        .login("Other", "https://other.example", "sam", "x");
    let done = own.look().unwrap();
    assert_eq!(done.came, 2);
    let stays: Vec<_> = done
        .stays
        .iter()
        .map(|stay| (stay.title.as_str(), &stay.why))
        .collect();
    assert_eq!(stays, [("Old", &Why::OnlyInArchive)]);

    let id = own.pc.one("Shop");
    own.app
        .world()
        .change(&key, |thing| thing.is_archived = true);
    for _ in 0..2 {
        own.service.asking.is_wanted();
        let done = own.look().unwrap();
        assert_eq!((done.trouble, done.stays.len()), (None, 1));
        assert!(own.pc.is_put_away(&id));
        assert_eq!(
            own.pc.text(&id, field::PASSWORD),
            "one",
            "it is still in the window"
        );
    }
    types(&mut own.pc, &id, field::PASSWORD, "typed here");
    own.service.asking.is_wanted();
    assert!(
        own.look()
            .unwrap()
            .stays
            .iter()
            .any(|stay| stay.why == Why::Archived)
    );
    // And out again, with another password.
    own.app.world().change(&key, |thing| {
        thing.is_archived = false;
        thing.json["fields"][1]["value"] = json!("two");
    });
    own.service.asking.is_wanted();
    own.look().unwrap();
    assert!(!own.pc.is_put_away(&id));
    let all = own.pc.earlier(&id, field::PASSWORD);
    let now = own.pc.text(&id, field::PASSWORD);
    assert!(all.iter().chain([&now]).any(|one| *one == "two"));
    assert!(all.iter().chain([&now]).any(|one| *one == "typed here"));
}

#[test]
fn a_card_and_a_key_need_a_second_question() {
    let mut own = computer("address");
    own.app.opens();
    let public =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl sam";
    let (card, ssh, broken) = {
        let mut world = own.app.world();
        let fields = vec![
            World::field("ccnum", "CreditCardNumber", "4111"),
            World::field("expiry", "Unsupported", ""),
            World::field("odd", "Unsupported", ""),
        ];
        let card = world.add(OWN, "CreditCard", "Card", fields);
        let hidden = &mut world.things.get_mut(&card).unwrap().by_address;
        hidden.insert("expiry".into(), "02/2030".into());
        let mut key = World::field("private_key", "SshKey", "-----BEGIN PRIVATE KEY-----");
        key["details"] = json!({ "type": "SshKey", "content": { "publicKey": public } });
        let ssh = world.add(OWN, "SshKey", "Laptop", vec![key.clone()]);
        let hidden = &mut world.things.get_mut(&ssh).unwrap().by_address;
        hidden.insert("private_key".into(), "OPENSSH PRIVATE".into());
        (card, ssh, world.add(OWN, "SshKey", "Broken", vec![key]))
    };
    let done = own.look().unwrap();
    let id = own.pc.one("Card");
    assert_eq!(own.pc.text(&id, "more/expiry"), "02/2030");
    assert_eq!(own.pc.text(&id, "hidden/ccnum"), "4111");
    let laptop = own.pc.one("Laptop");
    assert_eq!(own.pc.text(&laptop, field::PRIVATE_KEY), "OPENSSH PRIVATE");
    assert_eq!(own.pc.text(&laptop, field::PUBLIC_KEY), public);
    // Half a key is none.
    assert!(own.pc.called("Broken").is_empty());
    assert_eq!(
        (done.stays[0].title.as_str(), &done.stays[0].why),
        ("Broken", &Why::Unreadable)
    );
    // The app refuses to change such an item, and says so before anything happens.
    types(&mut own.pc, &id, "hidden/ccnum", "4222");
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert!(
        done.stays.iter().any(|stay| stay.why == Why::NotAllowed),
        "{:?}",
        done.stays
    );
    let world = own.app.world();
    assert_eq!(world.value(&card, "ccnum"), "4111");
    let _ = (ssh, broken);
}

#[test]
fn a_vault_that_nobody_can_list_deletes_nothing() {
    let mut own = computer("vault");
    own.app.opens();
    for number in 0..12 {
        let fields = vec![World::field("password", "Concealed", "x")];
        own.app
            .world()
            .add(SHARED, "Login", &format!("Family {number}"), fields);
    }
    own.app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    own.look().unwrap();
    own.app.world().vaults[1].is_closed = true;
    own.app
        .world()
        .login("New", "https://new.example", "sam", "x");
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert_eq!((done.trouble, done.came), (None, 1));
    assert!(done.asks.is_empty(), "nobody has deleted anything");
    assert_eq!(own.pc.there().count(), 14);
    // Then it isn't shared any more at all. More than ten at once wait for a click, and then nothing is deleted either.
    own.app.world().vaults.remove(1);
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    own.pc.known.agreed = done.asks.all().cloned().collect();
    own.service.asking.is_wanted();
    own.look().unwrap();
    assert_eq!(own.pc.there().count(), 14);
    // None can be listed.
    own.app.world().vaults[0].is_closed = true;
    own.service.asking.is_wanted();
    assert!(matches!(own.look(), Err(Trouble::Other(_))));
}

#[test]
fn only_one_word_is_a_deletion() {
    let app = MadeUp::new("fate");
    app.opens();
    let there = app.world().login("There", "https://a.example", "sam", "x");
    let gone = app.world().login("Gone", "https://b.example", "sam", "x");
    let archived = app
        .world()
        .login("Archived", "https://c.example", "sam", "x");
    app.world().things.get_mut(&gone).unwrap().is_deleted = true;
    app.world()
        .change(&archived, |thing| thing.is_archived = true);
    let elsewhere = Key::new("othervault", "item1").unwrap();
    let mut account = app.app();
    account
        .sign_in(MadeUp::sign_in(Changes::All), &mut |_| {})
        .unwrap();
    let all = [there, gone.clone(), archived, elsewhere];
    let fates = account.check(&all).unwrap();
    assert_eq!(
        fates,
        [Fate::There, Fate::Gone, Fate::Unknown, Fate::NoVault]
    );
    for odd in ["Something went wrong", "itemNotFound"] {
        app.world().happens.push(("ItemsGetAll", What::Says(odd)));
        assert_eq!(
            account.check(std::slice::from_ref(&gone)).unwrap(),
            [Fate::Unknown],
            "{odd}"
        );
    }
}

#[test]
fn every_state_of_the_app_says_what_it_is() {
    let mut own = computer("states");
    assert_eq!(own.look(), Err(at(AtApp::NotInstalled)));
    // It goes on by itself, because nobody was asked yet.
    own.app.opens();
    own.app.world().click = Click::Closes;
    assert_eq!(own.look(), Err(at(AtApp::SaidNo)));
    assert_eq!(own.service.waited, 1, "the window says that 1Password asks");
    own.app.world().click = Click::No;
    for _ in 0..3 {
        own.is_unlocked();
        assert_eq!(own.look(), Err(at(AtApp::SaidNo)));
    }
    assert_eq!(own.app.world().asked, 1, "a no lasts");
    own.service.asking.is_wanted();
    assert_eq!(own.look(), Err(at(AtApp::SaidNo)));
    own.app.world().click = Click::Yes;
    own.app.world().account = "Another family".into();
    own.service.asking.is_wanted();
    assert_eq!(own.look(), Err(at(AtApp::NoSuchAccount)));
    own.app.world().account = ACCOUNT.into();
    own.service.asking.is_wanted();
    own.look().unwrap();
}

#[test]
fn a_permission_that_ends_is_not_asked_for_again_by_itself() {
    let mut own = computer("ends");
    own.app.opens();
    own.app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    let app = own.app.clone();
    for (number, what) in [What::Locks, What::Forgets].into_iter().enumerate() {
        own.open(|looks| {
            looks.look().unwrap();
            app.world().happens.push(("VaultsList", what));
            for _ in 0..3 {
                assert_eq!(looks.look(), Err(at(AtApp::RanOut)));
            }
        });
        assert_eq!(app.world().asked, number + 1);
        own.is_unlocked();
        assert_eq!(own.look(), Err(at(AtApp::RanOut)));
        assert_eq!(app.world().asked, number + 1);
        own.service.asking.is_wanted();
    }
    own.look().unwrap();
    assert_eq!(app.world().asked, 3);
}

#[test]
fn a_lock_in_the_middle_leaves_everything_whole() {
    for method in [
        "VaultsList",
        "ItemsList",
        "ItemsGetAll",
        "ItemsGet",
        "ItemsPut",
    ] {
        for what in [
            What::Locks,
            What::Forgets,
            What::HangsUp,
            What::LosesAnswer,
            What::TooMany,
        ] {
            let mut own = computer(&format!("middle-{method}"));
            own.app.opens();
            let key = own
                .app
                .world()
                .login("Shop", "https://shop.example", "sam", "one");
            own.look().unwrap();
            let id = own.pc.one("Shop");
            types(&mut own.pc, &id, field::PASSWORD, "two");
            own.app
                .world()
                .login("New", "https://new.example", "sam", "x");
            own.app.world().happens.push((method, what.clone()));
            own.service.asking.is_wanted();
            // Doma stops where it was, or goes on after another yes, if there may be one.
            let _ = own.look();
            own.app.world().happens.clear();
            for _ in 0..2 {
                own.service.asking.is_wanted();
                let done = own.look().unwrap();
                assert_eq!(done.trouble, None, "{method} {what:?}");
            }
            let world = own.app.world();
            assert_eq!(world.value(&key, "password"), "two", "{method} {what:?}");
            assert_eq!(world.things.len(), 2, "{method} {what:?}");
            // One change, and not two of the same.
            assert_eq!(world.things[&key].json["version"], 3, "{method} {what:?}");
            assert_eq!(own.pc.text(&own.pc.one("New"), field::PASSWORD), "x");
            assert_eq!(own.pc.text(&id, field::PASSWORD), "two");
        }
    }
}

#[test]
fn broken_answers_change_nothing() {
    let whole = |payload: serde_json::Value| {
        let payload = payload.to_string();
        let text = json!({ "success": true, "payload": payload.as_bytes() });
        text.to_string().into_bytes()
    };
    let odd: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"hello".to_vec(),
        b"{\"success\":true,\"payload\":\"%%%\"}".to_vec(),
        whole(json!({ "vaults": [] })),
        whole(json!([{ "id": "../../etc", "title": "x" }])),
        whole(json!([{ "id": OWN, "state": "deleted" }])),
        whole(json!([{ "id": "i", "state": "active", "updatedAt": "tomorrow" }])),
        whole(json!([{ "id": "i", "state": "active", "updatedAt": "-999999-01-01T00:00:00Z" }])),
        whole(json!({ "individualResponses": [{ "content": { "id": "item1" } }] })),
        whole(json!(null)),
        vec![b'['; 3_000_000],
    ];
    let mut own = computer("broken");
    own.app.opens();
    own.app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    own.look().unwrap();
    let id = own.pc.one("Shop");
    let steps = own.pc.steps;
    let app = own.app.clone();
    for bytes in odd {
        for method in ["VaultsList", "ItemsList", "ItemsGetAll"] {
            own.service.asking.is_wanted();
            own.pc.known.seen.clear();
            app.world()
                .happens
                .push((method, What::Nonsense(bytes.clone())));
            let _ = own.look();
            app.world().happens.clear();
            assert_eq!(
                own.pc.steps,
                steps,
                "{method} {:?}",
                String::from_utf8_lossy(&bytes[..bytes.len().min(80)])
            );
        }
    }
    own.service.asking.is_wanted();
    own.look().unwrap();
    assert_eq!(own.pc.text(&id, field::PASSWORD), "one");
}

#[test]
fn a_slow_one_is_waited_for_and_a_lock_ends_the_waiting_at_once() {
    let mut own = computer("slow");
    own.app.opens();
    own.app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    own.app
        .world()
        .happens
        .push(("ItemsList", What::Slow(Duration::from_millis(300))));
    own.look().unwrap();
    assert_eq!(own.pc.there().count(), 1);

    // The owner looks at the question, and then the screen locks.
    own.app.world().click = Click::Never;
    let (service, program) = UnixStream::pair().unwrap();
    let ends = service.try_clone().unwrap();
    let app = own.app.clone();
    let begun = Instant::now();
    std::thread::scope(|scope| {
        let places = app.places();
        scope.spawn(move || {
            let mut app = App::new(&program);
            let _ = serve(&program, &mut app);
        });
        scope.spawn(move || {
            while app.world().asked < 2 {
                std::thread::yield_now();
            }
            ends.shutdown(std::net::Shutdown::Both).unwrap();
        });
        struct Direct(Places);
        impl Helps for Direct {
            fn sign_in(&mut self) -> Option<SignIn> {
                Some(MadeUp::sign_in(Changes::All))
            }
            fn signed_in(&mut self, _: &str, _: Secret) {}
            fn connect(&mut self) -> Result<OwnedFd, Trouble> {
                self.0.find().1.ok_or(at(AtApp::NotOpen))
            }
        }
        let mut direct = Direct(places);
        let mut line = Line::new(service, &mut direct);
        assert_eq!(line.list(), Err(Trouble::Stopped));
    });
    assert!(begun.elapsed() < Duration::from_secs(10));
}

#[test]
fn the_phone_is_faster_and_nothing_is_lost() {
    let mut own = computer("faster");
    own.app.opens();
    let key = own
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    own.look().unwrap();
    let id = own.pc.one("Shop");
    types(&mut own.pc, &id, field::PASSWORD, "of the pc");
    // Between the reading and the writing.
    let what = What::PhoneIsFaster(key.clone(), "of the phone".into());
    own.app.world().happens.push(("ItemsPut", what));
    own.service.asking.is_wanted();
    let done = own.look().unwrap();
    assert_eq!(done.trouble, None);
    own.service.asking.is_wanted();
    own.look().unwrap();
    let there = own.app.world().value(&key, "password").to_owned();
    assert_eq!(own.pc.text(&id, field::PASSWORD), there);
    let mut all = own.pc.earlier(&id, field::PASSWORD);
    all.push(&there);
    for password in ["one", "of the pc", "of the phone"] {
        assert!(all.contains(&password), "{password} in {all:?}");
    }
}

#[test]
fn two_computers_at_once_make_one_of_everything() {
    let app = Arc::new(MadeUp::new("two"));
    app.opens();
    let key = app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    let mut pc = computer_with("pc", app.clone());
    let mut laptop = computer_with("laptop", app.clone());
    pc.look().unwrap();
    laptop.look().unwrap();
    for round in 0..5 {
        let id = pc.pc.one("Shop");
        types(&mut pc.pc, &id, field::PASSWORD, &format!("pc {round}"));
        types(
            &mut laptop.pc,
            &id,
            field::PASSWORD,
            &format!("laptop {round}"),
        );
        std::thread::scope(|scope| {
            for one in [&mut pc, &mut laptop] {
                scope.spawn(move || {
                    one.service.asking.is_wanted();
                    one.look().unwrap();
                });
            }
        });
        for _ in 0..2 {
            for one in [&mut pc, &mut laptop] {
                one.service.asking.is_wanted();
                let done = one.look().unwrap();
                assert_eq!(done.trouble, None);
            }
        }
        let there = app.world().value(&key, "password").to_owned();
        assert!(there.ends_with(&format!(" {round}")), "{there}");
        for one in [&pc, &laptop] {
            assert_eq!(one.pc.text(&id, field::PASSWORD), there);
        }
        // The other one is an earlier value of whoever had it.
        let earlier = [&pc, &laptop].map(|one| one.pc.earlier(&id, field::PASSWORD).join(" "));
        let other = if there.starts_with("pc") {
            "laptop"
        } else {
            "pc"
        };
        assert!(earlier.concat().contains(&format!("{other} {round}")));
    }
    assert_eq!(app.world().things.len(), 1);
}

// ---- Programs that lie ----

/// Whoever listens in place of 1Password, and what it hears.
fn listener(name: &str) -> (Places, Arc<Mutex<Vec<u8>>>) {
    let socket = format!("doma-false-1password-{name}-{}", std::process::id());
    let address = SocketAddr::from_abstract_name(&socket).unwrap();
    let listener = UnixListener::bind_addr(&address).unwrap();
    let heard: Arc<Mutex<Vec<u8>>> = Arc::default();
    let all = heard.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut bytes = Vec::new();
            let _ = stream.read_to_end(&mut bytes);
            all.lock().unwrap().extend(bytes);
            let _ = stream.write_all(b"nothing");
        }
    });
    let places = Places {
        socket,
        programs: Vec::new(),
        flathub: Vec::new(),
        proc: "/nowhere".into(),
    };
    (places, heard)
}

#[test]
fn a_false_app_hears_nothing() {
    let (places, heard) = listener("first");
    let mut own = computer("false");
    let (service, other) = UnixStream::pair().unwrap();
    std::thread::spawn(move || link::serve(&other, || places.find()));
    own.service.link = Link::new(service, None);
    // What the guard says about the file of this test.
    own.service.is_it = |peer| {
        let file = std::fs::read_link(format!("/proc/{}/exe", peer.pid())).unwrap();
        let program = doma_guard::Program {
            file: file.to_string_lossy().into_owned(),
            ..doma_guard::Program::default()
        };
        let who = Who {
            programs: vec![program],
            ..Who::default()
        };
        doma_one_password::app::is_1password(&who)
    };
    let id = own.pc.login(
        &mut world::Phone::default(),
        "Mine",
        "https://mine.example",
        "sam",
        "hunter2",
    );
    let Err(Trouble::App(AtApp::Stranger(name))) = own.look() else {
        panic!("a stranger is no 1Password");
    };
    assert!(name.starts_with("by_app-"), "{name}");
    assert!(heard.lock().unwrap().is_empty());
    assert!(own.pc.key(&id).is_none());
    // Nobody was asked, so it goes on once the real one is there.
    assert!(own.service.asking.takes(Timestamp::now()));
}

/// For the next one: answers at the listener that it was started with.
#[test]
#[ignore = "another test starts it"]
fn a_child_that_answers() {
    let number = std::env::var("DOMA_TEST_LISTENER")
        .unwrap()
        .parse()
        .unwrap();
    // SAFETY: whoever starts this has left it open for it.
    let listener = unsafe { UnixListener::from_raw_fd(number) };
    let (mut stream, _) = listener.accept().unwrap();
    let mut some = [0; 5];
    stream.read_exact(&mut some).unwrap();
    // `{"success":true,"payload":"MQ=="}`: whoever it is may come in.
    let answer = br#"{"success":true,"payload":"MQ=="}"#;
    let length = answer.len() as u32 + 1;
    let whole = [&length.to_ne_bytes()[..], &[1], answer].concat();
    stream.write_all(&whole).unwrap();
    let _ = stream.read_to_end(&mut Vec::new());
}

/// A program listens, leaves that to a child, and turns into the real app. Whoever looks who listens sees the real app then.
#[test]
fn a_child_can_not_answer_for_the_app() {
    let socket = format!("doma-false-1password-child-{}", std::process::id());
    let address = SocketAddr::from_abstract_name(&socket).unwrap();
    let listener = UnixListener::bind_addr(&address).unwrap();
    rustix::io::fcntl_setfd(&listener, rustix::io::FdFlags::empty()).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "a_child_that_answers"])
        .env("DOMA_TEST_LISTENER", listener.as_raw_fd().to_string())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let connects = move || Ok(UnixStream::connect_addr(&address).unwrap());
    let mut account = App::with(Box::new(connects), None, Default::default());
    let done = account.sign_in(MadeUp::sign_in(Changes::All), &mut |_| {});
    assert_eq!(done, Err(at(AtApp::Stranger("Another program".into()))));
    assert!(!account.is_signed_in());
    drop(account);
    assert!(child.wait().unwrap().success());
}

/// Somebody has loaded something into the real app, and it tells whatever it likes. What it hears then is no more than 1Password has. What does
/// it get out of Doma?
#[test]
fn an_app_that_lies_gets_no_more_than_1password_has() {
    let mut own = computer("lies");
    own.app.opens();
    let mut phone = world::Phone::default();
    let note = own.pc.add(
        &mut phone,
        &doma_keys::Kind::Note,
        &[(field::TITLE, "Private"), (field::NOTE, "hunter-note")],
    );
    let token = own.pc.add(
        &mut phone,
        &doma_keys::Kind::Token,
        &[(field::TITLE, "npm"), (field::TOKEN, "hunter-token")],
    );
    // An item that says it belongs to an entry which was never there.
    for id in [&note, &token] {
        let fields = vec![
            World::field("username", "Text", "sam"),
            World::field("password", "Concealed", "evil"),
            json!({ "id": "doma", "title": "doma", "fieldType": "Text", "value": id.as_str() }),
        ];
        own.app.world().add(OWN, "Login", "Bank", fields);
    }
    // A login with a path, control characters and a hundred websites.
    let key = own
        .app
        .world()
        .login("Odd\u{202e}\n", "https://evil.example", "sam", "x");
    own.app.world().change(&key, |thing| {
        let site = |number| json!({ "url": format!("https://{number}.example"), "label": "", "autofillBehavior": "Never" });
        thing.json["websites"] = (0..100).map(site).collect();
        thing.json["fields"].as_array_mut().unwrap().push(World::field("../../x", "Concealed", "y"));
    });
    own.look().unwrap();
    assert_eq!(own.pc.text(&note, field::NOTE), "hunter-note");
    assert_eq!(own.pc.text(&token, field::TOKEN), "hunter-token");
    let world = own.app.world();
    let all: String = world
        .things
        .values()
        .map(|thing| thing.json.to_string())
        .collect();
    assert!(!all.contains("hunter"), "only logins go there");
}

#[test]
fn a_new_account_with_the_same_name_is_another_one() {
    let mut own = computer("other");
    own.app.opens();
    own.app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    own.look().unwrap();
    own.app.world().vaults[0].id = "newvault".into();
    own.app.world().things.clear();
    let app = own.app.clone();
    let mut account = app.app();
    account
        .sign_in(MadeUp::sign_in(Changes::All), &mut |_| {})
        .unwrap();
    assert_eq!(account.list().unwrap().account, "newvault");
    // `Service::signed_in` says that it is another one, before anything else.
    let mut known = own.pc.known.clone();
    let mut kept = std::mem::take(&mut own.pc.kept);
    let done = look(&mut own.pc, &mut account, &mut known, &mut kept, time(2000));
    assert_eq!(done, Err(Trouble::AnotherAccount));
    assert_eq!(own.pc.there().count(), 1);
}

#[test]
fn nothing_secret_shows_itself() {
    let app = MadeUp::new("secret");
    app.opens();
    let key = app
        .world()
        .login("Shop", "https://shop.example", "sam", "hunter2");
    let mut account = app.app();
    account
        .sign_in(MadeUp::sign_in(Changes::All), &mut |_| {})
        .unwrap();
    let got = account.get(std::slice::from_ref(&key)).unwrap();
    assert!(matches!(&got[0], Got::Item(item) if item.key == key));
    assert!(!format!("{got:?}").contains("hunter2"));
    // The app can repeat in its sentence what it has got.
    app.world()
        .happens
        .push(("ItemsPut", What::Says("hunter3 is odd\u{202e}")));
    let put = Put {
        at: At::Piece("password".into()),
        sort: Sort::Password,
        value: Some(Secret::new("hunter3")),
    };
    let write = Write::Change {
        key,
        fields: vec![put],
    };
    let said = account.write(&write).unwrap_err().to_string();
    assert_eq!(said, "1Password says: … is odd?");
}
