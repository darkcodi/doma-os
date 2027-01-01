//! Doma Keys and 1Password, always the same: the real service with its files, the real connection, and a made-up app of 1Password. With `op`
//! in place of the app, see `services/keys-1password/tests/whole.rs`.

mod common;
#[path = "common/one_password.rs"]
mod sync;

use common::*;
use doma_keys::link::{self, Link};
use doma_keys::one_password::{
    AtApp, Changes, Now, OnePassword, Standing, TRIAL, Trouble, Why, Wish,
};
use doma_keys::*;
use doma_keys_service::service::Service;
use doma_one_password::app::App;
use doma_one_password::app::fake::{Click, MadeUp, OWN, What};
use jiff::SignedDuration;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sync::*;

/// 1Password has to be asked, and waits for a click.
const RAN_OUT: Now = Now::Trouble(Trouble::App(AtApp::RanOut));

/// A computer with Doma Keys, and 1Password beside it.
struct Computer {
    pc: Pc,
    app: Arc<MadeUp>,
    place: PathBuf,
    runs: Starts,
}

impl Computer {
    fn new(name: &'static str, app: Arc<MadeUp>) -> Computer {
        let mut pc = Pc::new();
        pc.name = name;
        pc.times.others = Duration::from_millis(300);
        let (place, runs) = socket(&pc, "1password", |stream, runs| {
            serves(stream, runs, App::new(stream))
        });
        Computer {
            pc,
            app,
            place,
            runs,
        }
    }

    /// The service has started and somebody has signed in. `doma-keys-link` comes with the session.
    fn starts(&self) -> (Arc<Service>, Arc<Feed>) {
        let service = self.pc.service();
        service.one_password.takes_for_app(|_| Ok(()));
        begins(&service, &self.place);
        let feed = core(&service).watch();
        sign_in(&service, "amber");
        self.links(&service);
        (service, feed)
    }

    /// Only the service, with what systemd has kept for it, or without that after another start of the computer. So many hours have passed.
    fn starts_again(&mut self, is_computer: bool, hours: i64) -> (Arc<Service>, Arc<Feed>) {
        let service = match is_computer {
            true => self.pc.restarts(),
            false => self.pc.service(),
        };
        service.one_password.takes_for_app(|_| Ok(()));
        service
            .one_password
            .is_ahead(SignedDuration::from_hours(hours));
        begins(&service, &self.place);
        let feed = core(&service).watch();
        if is_computer {
            sign_in(&service, "amber");
        }
        self.links(&service);
        (service, feed)
    }

    fn asked(&self) -> usize {
        self.app.world().asked
    }

    fn links(&self, service: &Arc<Service>) {
        let (own, other) = UnixStream::pair().unwrap();
        let places = self.app.places();
        std::thread::spawn(move || link::serve(&other, || places.find()));
        let peer = door::Peer::of(&own).unwrap();
        core(service).link(Link::new(own, Some(peer)));
    }
}

fn app(name: &str) -> Arc<MadeUp> {
    let app = MadeUp::new(name);
    app.opens();
    Arc::new(app)
}

/// Chooses the app, sees what would happen and says yes.
fn turns_on(service: &Service, feed: &Feed) {
    turns_on_with(service, feed, Changes::All);
}

fn turns_on_with(service: &Service, feed: &Feed, changes: Changes) {
    let sign_in = MadeUp::sign_in(changes);
    let now = wish(
        service,
        Wish::SignIn {
            sign_in,
            keeps: false,
        },
    )
    .unwrap();
    assert!(!matches!(now.now, Now::Off), "{now:?}");
    until(service, feed, "the first look", |now| {
        matches!(now.now, Now::First(_))
    });
    wish(service, Wish::Begin).unwrap();
    let now = until(service, feed, "the beginning", is_over);
    assert_eq!(now.now, Now::Same);
}

fn called(service: &Service, title: &str) -> Vec<Id> {
    let rows = core_rows(service).into_iter();
    let there = rows.filter(|row| row.title == title && row.deleted.is_none());
    there.map(|row| row.id).collect()
}

fn core_rows(service: &Service) -> Vec<Row> {
    Core::rows(service)
}

fn one(service: &Service, title: &str) -> Id {
    match &called(service, title)[..] {
        [one] => one.clone(),
        other => panic!("{title}: {other:?}"),
    }
}

fn password(service: &Service, title: &str) -> String {
    let id = one(service, title);
    let details = Core::details(service, &id).unwrap();
    assert!(
        details
            .fields
            .iter()
            .any(|field| field.name == field::PASSWORD)
    );
    let click = Use::Copy {
        field: field::PASSWORD.into(),
    };
    // The window shows only twenty a minute.
    let by = who(Role::Desk);
    let values = Core::click(service, &by, &id, &click, &[field::PASSWORD]).unwrap();
    values[0].1.reveal().into()
}

fn types(service: &Service, id: &Id, name: &str, text: &str) {
    let change = Request::Change {
        id: id.clone(),
        fields: vec![(name.into(), Some(Secret::new(text)))],
    };
    ask(service, Role::Window, change).unwrap();
}

fn login_at(title: &str, password: &str) -> NewEntry {
    let site = format!("https://{}.example", title.to_lowercase().replace(' ', "-"));
    NewEntry::login(title, &site, "sam", Secret::new(password))
}

#[test]
fn both_sides_are_the_same_from_the_first_yes_on() {
    let pc = Computer::new("pc", app("service-same"));
    let (service, feed) = pc.starts();
    let mine = put_in(&service, login_at("Mine", SECRET));
    let shop = pc
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    // Off: nobody connects, and nothing is asked.
    assert_eq!(
        (state(&service).now, service.status().one_password),
        (Now::Off, Standing::Off)
    );
    assert_eq!(pc.runs.started(), 0);

    let sign_in = MadeUp::sign_in(Changes::All);
    wish(
        &service,
        Wish::SignIn {
            sign_in,
            keeps: false,
        },
    )
    .unwrap();
    let first = until(&service, &feed, "first", |now| {
        matches!(now.now, Now::First(_))
    });
    let Now::First(first_time) = &first.now else {
        unreachable!()
    };
    assert_eq!((first_time.come, first_time.go), (1, 1));
    assert!(!first.has_begun);
    assert!(
        first
            .vaults
            .iter()
            .any(|vault| vault.takes_new && vault.is_own && vault.id == OWN)
    );
    // Nothing has happened on either side.
    assert_eq!(called(&service, "Shop"), []);
    assert_eq!(pc.app.world().things.len(), 1);
    assert_eq!(service.status().one_password, Standing::WantsYou);

    wish(&service, Wish::Begin).unwrap();
    let now = until(&service, &feed, "begins", is_over);
    assert_eq!((now.now, now.same, now.waits), (Now::Same, 2, 0));
    assert!(now.last.is_some() && now.has_begun);
    assert_eq!(password(&service, "Shop"), "one");
    let row = core_rows(&service)
        .into_iter()
        .find(|row| row.id == mine)
        .unwrap();
    assert_eq!(row.vault, "Personal");
    let keys: Vec<_> = pc.app.world().things.keys().cloned().collect();
    let there = keys.iter().find(|key| **key != shop).unwrap();
    assert_eq!(pc.app.world().value(there, "password"), SECRET);

    // Somebody types here, and nobody clicks on anything. That is in 1Password five seconds later.
    types(&service, &mine, field::PASSWORD, "typed here");
    let begun = Instant::now();
    while pc.app.world().value(there, "password") != "typed here" {
        assert!(begun.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(20));
    }
    // A new login of the phone, and somebody is at its site.
    pc.app
        .world()
        .login("New", "https://new.example", "sam", "from the phone");
    std::thread::sleep(Duration::from_secs(3));
    assert!(Core::looks_elsewhere(&*service, "new.example"));
    assert_eq!(service.status().one_password, Standing::Looks);
    waits_for(&feed, |event| {
        *event == Event::Changed && !called(&service, "New").is_empty()
    });
    assert_eq!(password(&service, "New"), "from the phone");

    // Deleted here is in the archive there, and never further.
    ask(&service, Role::Window, Request::Delete { ids: vec![mine] }).unwrap();
    assert_eq!(looks(&service, &feed).now, Now::Same);
    let world = pc.app.world();
    assert!(world.things[there].is_archived && !world.things[there].is_deleted);
    drop(world);
    pc.pc.never_shows(SECRET);
    pc.pc.is_never_on_the_disk("from the phone");
    pc.pc.is_never_on_the_disk("Sam’s family");
}

/// The app lets nobody read what is in its archive. What somebody brings back here is made anew there all the same.
#[test]
fn what_the_phone_had_archived_is_everywhere_again_once_it_is_brought_back() {
    let pc = Computer::new("pc", app("service-back"));
    let old = pc
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    let (service, feed) = pc.starts();
    turns_on(&service, &feed);
    let id = one(&service, "Shop");
    let row = || {
        let mut rows = core_rows(&service).into_iter();
        rows.find(|row| row.id == id).unwrap()
    };
    pc.app
        .world()
        .change(&old, |thing| thing.is_archived = true);
    looks(&service, &feed);
    assert!(row().is_put_away());

    let ids = vec![id.clone()];
    ask(&service, Role::Window, Request::Delete { ids: ids.clone() }).unwrap();
    looks(&service, &feed);
    ask(&service, Role::Window, Request::BringBack { ids }).unwrap();
    assert!(!row().is_put_away(), "Firefox offers it at once");
    looks(&service, &feed);
    // Once more, for whoever would make a second one.
    looks(&service, &feed);
    assert_eq!(
        (one(&service, "Shop"), row().vault),
        (id.clone(), "Personal".into())
    );
    assert_eq!(password(&service, "Shop"), "one");
    let world = pc.app.world();
    let there: Vec<_> = world
        .things
        .iter()
        .filter(|(_, thing)| !thing.is_archived)
        .collect();
    assert_eq!((world.things.len(), there.len()), (2, 1));
    assert_eq!(world.value(there[0].0, "password"), "one");
}

#[test]
fn a_locked_screen_hangs_up_and_the_next_opening_goes_on() {
    let mut pc = Computer::new("pc", app("service-lock"));
    let (service, feed) = pc.starts();
    turns_on(&service, &feed);
    assert!(pc.runs.runs());
    let asked = pc.app.world().asked;
    // In the middle of a request that takes for ever.
    pc.app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    pc.app
        .world()
        .happens
        .push(("ItemsGetAll", What::Slow(Duration::from_secs(20))));
    wish(&service, Wish::Look).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let begun = Instant::now();
    service.lock();
    while pc.runs.runs() {
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "it is still connected"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(service.status().one_password, Standing::Off);
    assert_eq!(wish(&service, Wish::State), Err(Refusal::Locked));
    let started = pc.runs.started();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(pc.runs.started(), started, "nothing begins behind the lock");
    pc.app.world().happens.clear();

    service.unlock(doma_keys_service::service::Typer::Window, b"amber");
    until(&service, &feed, "unlocked", |now| now.now == RAN_OUT);
    assert_eq!(pc.asked(), asked, "nobody is asked after a lock");
    assert_eq!(looks(&service, &feed).now, Now::Same);
    assert_eq!(password(&service, "Shop"), "one");
    assert_eq!(pc.asked(), asked + 1);

    // Another start of the computer on the next day. The desktop comes later than the password.
    service.lock();
    drop(service);
    let service = pc.pc.restarts();
    service.one_password.takes_for_app(|_| Ok(()));
    service
        .one_password
        .is_ahead(SignedDuration::from_hours(25));
    begins(&service, &pc.place);
    let feed = core(&service).watch();
    sign_in(&service, "amber");
    let not_yet = Now::Trouble(Trouble::App(AtApp::NotYet));
    until(&service, &feed, "no desktop", |now| now.now == not_yet);
    pc.app
        .world()
        .login("Later", "https://later.example", "sam", "x");
    pc.links(&service);
    until(&service, &feed, "the link", |now| now.now == Now::Same);
    assert_eq!(called(&service, "Later").len(), 1);

    // **Sign out…**: nothing of it stays, but for the entries.
    let now = wish(&service, Wish::SignOut).unwrap();
    assert_eq!(now.now, Now::Off);
    let begun = Instant::now();
    while pc.runs.runs()
        || pc.pc.path("one-password.sealed").exists()
        || pc.pc.path("one-password-known.sealed").exists()
    {
        assert!(begun.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(called(&service, "Shop").len(), 1);
    let started = pc.runs.started();
    put_in(&service, login_at("Alone", "x"));
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(pc.runs.started(), started);
}

#[test]
fn the_app_says_no_or_isnt_there_and_nobody_is_asked_twice() {
    let pc = Computer::new("pc", Arc::new(MadeUp::new("service-no")));
    let (service, feed) = pc.starts();
    let sign_in = MadeUp::sign_in(Changes::Trial);
    let now = wish(
        &service,
        Wish::SignIn {
            sign_in,
            keeps: false,
        },
    )
    .unwrap();
    // The way is chosen all the same, and it goes on once the app is there.
    assert!(now.app.is_some());
    let at = |at| Now::Trouble(Trouble::App(at));
    until(&service, &feed, "no app", |now| {
        now.now == at(AtApp::NotInstalled)
    });
    assert_eq!(service.status().one_password, Standing::Waits);

    pc.app.opens();
    pc.app.world().click = Click::No;
    assert_eq!(looks(&service, &feed).now, at(AtApp::SaidNo));
    let asked = pc.app.world().asked;
    // Something changes, and somebody is away for a moment. Neither brings the question up again.
    put_in(&service, login_at("Mine", "x"));
    service.one_password.somebody_is_there(false);
    service.one_password.somebody_is_there(true);
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(pc.app.world().asked, asked);
    assert!(!Core::looks_elsewhere(&*service, "mine.example"));

    pc.app.world().click = Click::Yes;
    wish(&service, Wish::Look).unwrap();
    until(&service, &feed, "yes", |now| {
        matches!(now.now, Now::First(_))
    });
    wish(&service, Wish::Begin).unwrap();
    until(&service, &feed, "begins", |now| now.now == Now::Same);
    assert_eq!(pc.app.world().asked, asked + 1);

    // A login that is there changes only once the owner has said so.
    let id = one(&service, "Mine");
    types(&service, &id, field::PASSWORD, "two");
    let now = looks(&service, &feed);
    assert!(
        now.stays.iter().any(|stay| stay.why == Why::ChangeThere),
        "{now:?}"
    );
    assert!(!"Mine".starts_with(TRIAL));
    wish(
        &service,
        Wish::Changes {
            changes: Changes::All,
        },
    )
    .unwrap();
    let now = until(&service, &feed, "all", |now| {
        now.now == Now::Same && now.stays.is_empty()
    });
    assert_eq!(now.app.unwrap().changes, Changes::All);
    let world = pc.app.world();
    let there = world.things.keys().next().unwrap();
    assert_eq!(world.value(there, "password"), "two");
    drop(world);

    // A name that the app doesn't know, though another one is open.
    let mut sign_in = MadeUp::sign_in(Changes::All);
    sign_in.app.as_mut().unwrap().account = "Somebody".into();
    wish(
        &service,
        Wish::SignIn {
            sign_in,
            keeps: false,
        },
    )
    .unwrap();
    let nobody = at(AtApp::NoSuchAccount);
    until(&service, &feed, "somebody", |now| now.now == nobody);
    assert_eq!(service.status().one_password, Standing::WantsYou);
}

#[test]
fn what_is_too_large_or_too_much_waits_and_everything_else_goes_on() {
    let pc = Computer::new("pc", app("service-many"));
    let (service, feed) = pc.starts();
    turns_on(&service, &feed);
    {
        let mut world = pc.app.world();
        let large = world.login("Large", "https://large.example", "sam", "x");
        world.change(&large, |thing| {
            thing.json["notes"] = "n".repeat(2_000_000).into()
        });
    }
    let mut keys = Vec::new();
    for at in 0..30 {
        let (title, site) = (format!("Site {at}"), format!("https://{at}.example"));
        keys.push(pc.app.world().login(&title, &site, "sam", "one"));
    }
    let now = looks(&service, &feed);
    assert_eq!((now.now, now.same), (Now::Same, 30));
    assert!(
        matches!(&now.stays[..], [stay] if stay.title == "Large" && matches!(stay.why, Why::Refused(_))),
        "{:?}",
        now.stays
    );
    // Somebody has another password for all of them in one hour.
    for key in &keys {
        pc.app.world().set(key, "password", "two");
    }
    pc.app
        .world()
        .login("New", "https://new.example", "sam", "x");
    let now = looks(&service, &feed);
    let Now::Asks(many) = &now.now else {
        panic!("{now:?}")
    };
    assert_eq!(many.passwords_there.len(), 30);
    assert_eq!(called(&service, "New").len(), 1);
    assert_eq!(password(&service, "Site 7"), "one");
    wish(&service, Wish::GoOn).unwrap();
    until(&service, &feed, "the yes", |now| now.now == Now::Same);
    assert_eq!(password(&service, "Site 7"), "two");
}

/// More than twenty passwords in a day are a question.
fn looks_and_agrees(service: &Service, feed: &Feed) {
    if let Now::Asks(_) = looks(service, feed).now {
        wish(service, Wish::GoOn).unwrap();
        until(service, feed, "goes on", is_over);
    }
}

type There = doma_keys::Files;

/// The profile service brings the set as it is there, and sends what comes back.
fn carry(service: &Service, there: &mut There) {
    let exchange = |there: &There| {
        let there = there.clone();
        match ask(service, Role::Carrier, Request::Exchange { there }) {
            Ok(Reply::Exchange { files, .. }) => files,
            other => panic!("{other:?}"),
        }
    };
    if let Some(files) = exchange(there) {
        *there = files;
        let sent = Request::Sent {
            files: there.clone(),
        };
        ask(service, Role::Carrier, sent).unwrap();
        exchange(there);
    }
}

fn words(service: &Service) {
    let words = Secret::new(format!("{}art", "abandon ".repeat(23)));
    ask(service, Role::Window, Request::Words { words }).unwrap();
}

/// PC and laptop with the same repository and the same 1Password, for a day with a hundred changes. In the end all three are the same, nothing is
/// there twice, and nobody has anything left to send.
#[test]
fn a_day_with_a_hundred_changes_on_all_sides() {
    let app = app("service-day");
    let pc = Computer::new("pc", app.clone());
    let laptop = Computer::new("laptop", app.clone());
    let (on_pc, pc_feed) = pc.starts();
    let (on_laptop, laptop_feed) = laptop.starts();
    let mut there = There::default();
    words(&on_pc);
    carry(&on_pc, &mut there);
    turns_on(&on_pc, &pc_feed);
    carry(&on_pc, &mut there);
    carry(&on_laptop, &mut there);
    words(&on_laptop);
    carry(&on_laptop, &mut there);
    turns_on(&on_laptop, &laptop_feed);

    let sides = [(&on_pc, &pc_feed), (&on_laptop, &laptop_feed)];
    let mut keys = Vec::new();
    let mut last = std::collections::BTreeMap::new();
    for step in 0..100_usize {
        let title = format!("Site {}", step % 34);
        let text = format!("password {step}");
        let (service, _) = sides[step % 2];
        match step % 3 {
            // New on the phone, or changed there.
            0 if step < 34 => {
                let site = format!("https://site-{}.example", step % 34);
                keys.push((
                    title.clone(),
                    app.world().login(&title, &site, "sam", &text),
                ));
                last.insert(title, text);
            }
            0 => {
                let (title, key) = &keys[step % keys.len()];
                app.world().set(key, "password", &text);
                last.insert(title.clone(), text);
            }
            // The same here, on one of the two.
            _ => {
                let there = called(service, &title);
                match there.first() {
                    Some(id) => types(service, id, field::PASSWORD, &text),
                    None if last.contains_key(&title) => continue,
                    None => drop(put_in(service, login_at(&title, &text))),
                }
                last.insert(title, text);
            }
        }
        // Each of the three hears of it at some time, and never of two changes of one at once.
        for (service, feed) in sides {
            looks_and_agrees(service, feed);
            // The repository hears of it less often.
            if step % 5 == 0 {
                carry(service, &mut there);
            }
        }
    }
    for _ in 0..3 {
        for (service, feed) in sides {
            looks_and_agrees(service, feed);
            carry(service, &mut there);
        }
    }
    let before = there.clone();
    app.world().calls.clear();
    for (service, feed) in sides {
        assert_eq!(looks(service, feed).now, Now::Same);
        carry(service, &mut there);
        for (title, text) in &last {
            assert_eq!(password(service, title), *text, "{title}");
        }
        assert_eq!(core_rows(service).len(), last.len());
    }
    assert_eq!(before, there, "nobody has anything to send");
    let world = app.world();
    assert_eq!(world.things.len(), last.len());
    assert!(
        !world
            .calls
            .iter()
            .any(|call| ["ItemsPut", "ItemsCreate", "ItemsArchive"].contains(&call.as_str())),
        "{:?}",
        world.calls
    );
}

/// The power fails, or the program does, after each single step of a look that brings, sends, changes and archives.
#[test]
fn a_stop_at_every_step_loses_and_doubles_nothing() {
    for cut in 0..14 {
        let mut pc = Computer::new("pc", app(&format!("service-cut-{cut}")));
        let (service, feed) = pc.starts();
        let (old, changes) = (
            put_in(&service, login_at("Old", "x")),
            put_in(&service, login_at("Changes", "one")),
        );
        turns_on(&service, &feed);
        put_in(&service, login_at("Mine", "mine"));
        put_in(&service, login_at("Second", "second"));
        types(&service, &changes, field::PASSWORD, "two");
        ask(&service, Role::Window, Request::Delete { ids: vec![old] }).unwrap();
        pc.app
            .world()
            .login("Phone", "https://phone.example", "sam", "phone");
        pc.app
            .world()
            .login("Other", "https://other.example", "sam", "other");
        pc.runs.is_cut_after(cut);
        wish(&service, Wish::Look).unwrap();
        until(&service, &feed, "cut", is_over);
        // And now the power of the computer, too, in half of them.
        let (service, feed) = match cut % 2 {
            0 => (service, feed),
            _ => {
                service.lock();
                drop(service);
                let service = pc.pc.restarts();
                service.one_password.takes_for_app(|_| Ok(()));
                begins(&service, &pc.place);
                let feed = core(&service).watch();
                sign_in(&service, "amber");
                pc.links(&service);
                (service, feed)
            }
        };
        pc.runs.is_cut_after(-1);
        for _ in 0..2 {
            assert_eq!(looks(&service, &feed).now, Now::Same, "{cut}");
        }
        let mut titles: Vec<String> = core_rows(&service)
            .into_iter()
            .filter(|row| row.deleted.is_none())
            .map(|row| row.title)
            .collect();
        titles.sort();
        assert_eq!(
            titles,
            ["Changes", "Mine", "Other", "Phone", "Second"],
            "{cut}"
        );
        assert_eq!(password(&service, "Changes"), "two");
        let world = pc.app.world();
        let mut there: Vec<String> = world
            .things
            .values()
            .filter(|thing| !thing.is_archived)
            .map(|thing| thing.json["title"].as_str().unwrap().to_owned())
            .collect();
        there.sort();
        assert_eq!(there, titles, "{cut}");
        assert_eq!(world.things.len(), 6, "{cut}: one in the archive");
    }
}

#[test]
fn a_new_laptop_waits_for_the_other_computers_with_what_is_old() {
    let app = app("service-laptop");
    let pc = Computer::new("pc", app.clone());
    let laptop = Computer::new("laptop", app.clone());
    let (on_pc, pc_feed) = pc.starts();
    let shop = app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    app.world().change(&shop, |thing| {
        thing.json["createdAt"] = "2025-01-01T10:00:00Z".into()
    });
    let mut there = There::default();
    words(&on_pc);
    carry(&on_pc, &mut there);
    turns_on(&on_pc, &pc_feed);
    // Only Doma has this, because 1Password can't be reached.
    app.closes();
    types(&on_pc, &one(&on_pc, "Shop"), field::NOTE, "only in Doma");
    carry(&on_pc, &mut there);
    app.opens();

    let (on_laptop, feed) = laptop.starts();
    // It has found the others, and nobody has typed the words yet.
    carry(&on_laptop, &mut there);
    let sign_in = MadeUp::sign_in(Changes::All);
    wish(
        &on_laptop,
        Wish::SignIn {
            sign_in,
            keeps: false,
        },
    )
    .unwrap();
    until(&on_laptop, &feed, "first", |now| {
        matches!(now.now, Now::First(_))
    });
    wish(&on_laptop, Wish::Begin).unwrap();
    let new = app.world().login("New", "https://new.example", "sam", "x");
    assert!(new.item().len() > 1);
    let now = until(&on_laptop, &feed, "begins", |now| {
        is_over(now) && now.holds == 1
    });
    assert_eq!(now.now, Now::Same);
    looks(&on_laptop, &feed);
    assert_eq!(
        (
            called(&on_laptop, "Shop").len(),
            called(&on_laptop, "New").len()
        ),
        (0, 1)
    );
    // Now the words, and everything comes by itself.
    words(&on_laptop);
    carry(&on_laptop, &mut there);
    until(&on_laptop, &feed, "the others", |now| {
        now.now == Now::Same && now.holds == 0
    });
    let id = one(&on_laptop, "Shop");
    let details = Core::details(&*on_laptop, &id).unwrap();
    let note = details
        .fields
        .iter()
        .find(|field| field.name == field::NOTE)
        .unwrap();
    assert!(
        note.value
            .as_ref()
            .is_some_and(|text| text.contains("only in Doma"))
            || !note.is_gone
    );
    carry(&on_laptop, &mut there);
    carry(&on_pc, &mut there);
    assert_eq!(called(&on_pc, "Shop").len(), 1);
}

/// Somebody clicks into a field while a look goes on that nobody waited for. It has its list already, without the login of a moment ago. So it
/// isn't over for them before the next one is.
#[test]
fn a_look_that_has_begun_too_early_isnt_the_one_that_somebody_waits_for() {
    let pc = Computer::new("pc", app("service-early"));
    let shop = pc
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    let (service, feed) = pc.starts();
    turns_on(&service, &feed);
    pc.app.world().set(&shop, "password", "two");
    pc.app
        .world()
        .happens
        .push(("ItemsGetAll", What::Slow(Duration::from_secs(1))));
    service.one_password.wakes_up();
    let begun = Instant::now();
    while !pc.app.world().happens.is_empty() {
        assert!(begun.elapsed() < Duration::from_secs(20), "nobody looks");
        std::thread::sleep(Duration::from_millis(5));
    }
    pc.app
        .world()
        .login("New", "https://new.example", "sam", "from the phone");
    let news = core(&service).watch();
    assert!(Core::looks_elsewhere(&*service, "new.example"));
    waits_for(
        &news,
        |event| matches!(event, Event::Status(status) if status.one_password != Standing::Looks),
    );
    assert_eq!(password(&service, "New"), "from the phone");
    assert_eq!(password(&service, "Shop"), "two");
}

/// The box **Change passwords in 1Password, too** is off, as it is at first. So the phone keeps the old one, and nobody may think otherwise.
#[test]
fn a_password_that_only_changed_here_is_different_right_away() {
    let pc = Computer::new("pc", app("service-different"));
    let world = || pc.app.world();
    let there = world().login("Shop", "https://shop.example", "sam", "one");
    let (service, feed) = pc.starts();
    turns_on_with(&service, &feed, Changes::Trial);
    assert_eq!(state(&service).differ(), 0);

    // **New password...** on the page where somebody signs up, and nothing else yet.
    let new = NewEntry::new(Kind::Login, "New")
        .with(field::WEBSITE, "https://new.example")
        .with_secret(field::NEW_PASSWORD, Secret::new("made here"));
    let new = put_in(&service, new);
    let id = one(&service, "Shop");
    types(&service, &id, field::PASSWORD, "typed here");
    let now = until(&service, &feed, "it says so by itself", |now| {
        now.differ() > 0
    });
    let whys: Vec<_> = now.stays.iter().map(|stay| &stay.why).collect();
    assert_eq!(whys, [&Why::ChangeThere]);
    assert_eq!(world().value(&there, "password"), "one");
    assert_eq!(world().things.len(), 1, "an item without a password");

    // They click **Save**, and it is on the phone with everything in it.
    let fields = [
        (field::USER, Some("sam")),
        (field::PASSWORD, Some("made here")),
        (field::NEW_PASSWORD, None),
    ];
    let change = Request::Change {
        id: new,
        fields: fields
            .map(|(name, text)| (name.into(), text.map(Secret::new)))
            .into(),
    };
    ask(&service, Role::Window, change).unwrap();
    let begun = Instant::now();
    while world().things.len() < 2 {
        assert!(begun.elapsed() < Duration::from_secs(30), "it never goes");
        std::thread::sleep(Duration::from_millis(20));
    }
    let keys: Vec<_> = world().things.keys().cloned().collect();
    let made = keys.iter().find(|key| **key != there).unwrap();
    assert_eq!(world().value(made, "password"), "made here");
    assert_eq!(world().value(made, "username"), "sam");
}

/// Somebody changes a password on the phone and signs in here right after it. The last look was a few seconds ago, and it isn't good enough.
#[test]
fn a_click_into_a_field_gets_what_has_changed_a_moment_ago() {
    let pc = Computer::new("pc", app("service-field"));
    let (service, feed) = pc.starts();
    let shop = pc
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    turns_on(&service, &feed);
    looks(&service, &feed);
    pc.app.world().set(&shop, "password", "two");
    std::thread::sleep(Duration::from_secs(1));
    // Nobody shows it here, and nobody has to: the click is what counts.
    let choice = doma_keys::firefox::Choice::of(doma_keys::firefox::What::Login, "sam");
    let offer = doma_keys::firefox::Offer::new(
        doma_keys::firefox::Place::Pointer,
        0,
        "shop.example",
        vec![choice],
    );
    let begun = Instant::now();
    core(&service).offer(offer);
    while password(&service, "Shop") != "two" {
        assert!(begun.elapsed() < Duration::from_secs(10), "it never comes");
        waits_for(&feed, |event| *event == Event::Changed);
    }
}

/// And not only as it opens.
fn is_same(now: &OnePassword) -> bool {
    now.now == Now::Same && now.last.is_some()
}

fn unlocks(service: &Arc<Service>) {
    let state = service.unlock(doma_keys_service::service::Typer::Screen, b"amber");
    assert_eq!(state, State::Open);
}

/// Locks for days, restarts of the service and new sign-ins: only the last ones ask, and each day once.
#[test]
fn only_a_sign_in_to_the_computer_lets_1password_ask_by_itself() {
    let mut pc = Computer::new("pc", app("service-asks"));
    let (service, feed) = pc.starts();
    turns_on(&service, &feed);
    assert_eq!(pc.asked(), 1);
    let shop = pc
        .app
        .world()
        .login("Shop", "https://shop.example", "sam", "one");
    looks(&service, &feed);

    for hours in [1, 2, 30, 31, 100] {
        service
            .one_password
            .is_ahead(SignedDuration::from_hours(hours));
        service.lock();
        unlocks(&service);
        until(&service, &feed, "unlocked", |now| now.now == RAN_OUT);
        // A quiet line, and no balloon.
        assert_eq!(service.status().one_password, Standing::Waits);
        service.one_password.somebody_is_there(false);
        service.one_password.somebody_is_there(true);
    }
    // What changes meanwhile waits on both sides, and everything can be used.
    pc.app.world().set(&shop, "password", "two");
    put_in(&service, login_at("Mine", "x"));
    assert_eq!(password(&service, "Shop"), "one");
    assert_eq!((state(&service).now, state(&service).waits), (RAN_OUT, 1));

    // An update: systemd has kept what was open.
    let (service, feed) = pc.starts_again(false, 200);
    until(&service, &feed, "another service", |now| now.now == RAN_OUT);
    assert_eq!(pc.asked(), 1);

    service.lock();
    let (service, feed) = pc.starts_again(true, 201);
    until(&service, &feed, "a sign-in", is_same);
    assert_eq!(pc.asked(), 2);
    assert_eq!(password(&service, "Shop"), "two");
    assert_eq!(pc.app.world().things.len(), 2);

    // On the same day, and with a clock that was set back by a week.
    service.lock();
    for hours in [210, 42, 43] {
        let (service, feed) = pc.starts_again(true, hours);
        until(&service, &feed, "the same day", |now| now.now == RAN_OUT);
        service.lock();
    }
    assert_eq!(pc.asked(), 2);
    let (service, feed) = pc.starts_again(true, 67);
    until(&service, &feed, "a day later", is_same);
    assert_eq!(pc.asked(), 3);
}

#[test]
fn a_field_where_nothing_fits_asks_once_for_each_unlock_and_not_after_a_no() {
    let pc = Computer::new("pc", app("service-asks-field"));
    let (service, feed) = pc.starts();
    turns_on(&service, &feed);
    let locks = || {
        service.lock();
        unlocks(&service);
        until(&service, &feed, "unlocked", |now| now.now == RAN_OUT);
    };
    locks();
    // Something fits.
    let choice = doma_keys::firefox::Choice::of(doma_keys::firefox::What::Login, "sam");
    let place = doma_keys::firefox::Place::Pointer;
    core(&service).offer(doma_keys::firefox::Offer::new(
        place,
        0,
        "shop.example",
        vec![choice],
    ));
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(pc.asked(), 1);

    pc.app
        .world()
        .login("New", "https://new.example", "sam", "from the phone");
    assert!(Core::looks_elsewhere(&*service, "new.example"));
    assert_eq!(service.status().one_password, Standing::Looks);
    until(&service, &feed, "a field", |now| now.now == Now::Same);
    assert_eq!((pc.asked(), called(&service, "New").len()), (2, 1));
    // 1Password locks, and the owner has said yes once already.
    pc.app.world().happens.push(("VaultsList", What::Locks));
    std::thread::sleep(Duration::from_secs(3));
    Core::looks_elsewhere(&*service, "other.example");
    until(&service, &feed, "locked", |now| now.now == RAN_OUT);
    assert!(!Core::looks_elsewhere(&*service, "other.example"));
    assert_eq!(pc.asked(), 2);

    locks();
    pc.app.world().click = Click::No;
    assert!(Core::looks_elsewhere(&*service, "other.example"));
    let no = Now::Trouble(Trouble::App(AtApp::SaidNo));
    until(&service, &feed, "no", |now| now.now == no);
    service.lock();
    unlocks(&service);
    until(&service, &feed, "still no", |now| now.now == no);
    assert!(!Core::looks_elsewhere(&*service, "other.example"));
    assert_eq!(pc.asked(), 3);
    pc.app.world().click = Click::Yes;
    assert_eq!(looks(&service, &feed).now, Now::Same);
    assert_eq!(pc.asked(), 4);
}

/// Here, only the owner can say how it goes on. They hear of that once, and not with each unlock or each service.
#[test]
fn a_balloon_doesnt_take_over_what_1password_did() {
    let mut pc = Computer::new("pc", app("service-asks-balloon"));
    pc.pc.times.desk = Duration::from_secs(60);
    let (service, feed) = pc.starts();
    turns_on(&service, &feed);
    let waits = |feed: &Feed| {
        let mut balloons = 0;
        // Everything was sent before this.
        while let Some(event) = feed.next() {
            match event {
                Event::Status(status) if status.one_password == Standing::WantsYou => balloons += 1,
                Event::Look => break,
                _ => {}
            }
        }
        balloons
    };
    let desk = core(&service).desk(Vec::new());
    pc.app.world().account = "Somebody".into();
    service.lock();
    unlocks(&service);
    let nobody = Now::Trouble(Trouble::App(AtApp::NoSuchAccount));
    until(&service, &feed, "unlocked", |now| now.now == RAN_OUT);
    assert_eq!(looks(&service, &feed).now, nobody);
    for _ in 0..3 {
        service.lock();
        unlocks(&service);
        until(&service, &feed, "unlocked", |now| now.now == nobody);
    }
    desk.send(Event::Look);
    assert_eq!(waits(&desk), 1);

    let (service, feed) = pc.starts_again(false, 2);
    let desk = core(&service).desk(Vec::new());
    until(&service, &feed, "another service", |now| now.now == RAN_OUT);
    assert_eq!(looks(&service, &feed).now, nobody);
    desk.send(Event::Look);
    assert_eq!(waits(&desk), 0);
}
