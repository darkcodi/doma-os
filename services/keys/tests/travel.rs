//! Two computers with the real service each, and a repository between them that somebody else carries.

mod common;
use common::*;
use doma_guard::Answer;
use doma_keys::*;
use doma_keys_service::service::Service;
use std::sync::Arc;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

fn words() -> Secret {
    Secret::new(WORDS)
}

/// What the owner's repository has.
#[derive(Default)]
struct There {
    files: Files,
    sets: usize,
}

fn exchange(service: &Service, there: &Files) -> Option<Files> {
    let there = there.clone();
    match ask(service, Role::Carrier, Request::Exchange { there }) {
        Ok(Reply::Exchange { files, .. }) => files,
        other => panic!("{other:?}"),
    }
}

/// What the profile service does: it looks, sends what comes out, and looks again.
fn carry(service: &Service, there: &mut There) {
    for _ in 0..4 {
        let Some(files) = exchange(service, &there.files) else {
            return;
        };
        there.files = files.clone();
        there.sets += 1;
        ask(service, Role::Carrier, Request::Sent { files }).unwrap();
    }
    panic!("it never ends");
}

fn window(service: &Service, request: Request) -> Result<Reply, Refusal> {
    ask(service, Role::Window, request)
}

fn done(service: &Service, request: Request) {
    assert_eq!(window(service, request), Ok(Reply::Done));
}

fn hints(service: &Service) -> Vec<About> {
    match window(service, Request::ToLookAt) {
        Ok(Reply::Hints(hints)) => hints.into_iter().map(|hint| hint.about).collect(),
        other => panic!("{other:?}"),
    }
}

fn computers(service: &Service) -> (Vec<String>, Vec<Asking>) {
    match window(service, Request::Computers) {
        Ok(Reply::Computers { list, asking }) => {
            (list.into_iter().map(|one| one.name).collect(), asking)
        }
        other => panic!("{other:?}"),
    }
}

fn titles(service: &Arc<Service>) -> Vec<String> {
    let mut titles: Vec<String> = core(service)
        .rows()
        .into_iter()
        .filter(|row| row.deleted.is_none())
        .map(|row| row.title)
        .collect();
    titles.sort();
    titles
}

fn note(title: &str, text: &str) -> NewEntry {
    NewEntry::note(title, Secret::new(text))
}

/// The PC has set the words, and everything of it is in the repository.
fn first() -> (Pc, Arc<Service>, There) {
    let pc = Pc::new();
    let service = pc.service();
    sign_in(&service, "amber");
    put_in(&service, login(SECRET));
    let mut there = There::default();
    done(&service, Request::Words { words: words() });
    carry(&service, &mut there);
    (pc, service, there)
}

fn second() -> (Pc, Arc<Service>) {
    let mut laptop = Pc::new();
    laptop.name = "laptop";
    let service = laptop.service();
    sign_in(&service, "coral");
    (laptop, service)
}

#[test]
fn both_computers_have_the_same_from_the_first_words_on() {
    let pc = Pc::new();
    let service = pc.service();
    sign_in(&service, "amber");
    let mut there = There::default();
    // Nothing leaves before the words are typed.
    put_in(&service, login(SECRET));
    carry(&service, &mut there);
    assert_eq!((there.sets, service.status().travel), (0, Travel::NoWords));
    assert!(hints(&service).contains(&About::NoWords));
    assert!(!service.status().files_may_go());

    let wrong = Request::Words {
        words: Secret::new("abandon abandon"),
    };
    let Err(Refusal::Other(why)) = window(&service, wrong) else {
        panic!("these are two words");
    };
    assert_eq!(why, "A recovery key has 24 words. These are 2.");
    // Whoever chooses the words can open everything from then on, so the guard asks.
    pc.guard.will_say(Answer::No);
    let refused = window(&service, Request::Words { words: words() });
    assert_eq!(refused, Err(Refusal::No));
    assert_eq!(service.status().travel, Travel::NoWords);
    done(&service, Request::Words { words: words() });
    let waits = Travel::Together {
        last: None,
        waits: true,
    };
    assert_eq!(service.status().travel, waits);
    assert!(service.status().files_may_go());
    // It counts as arrived once it comes back, and not because somebody says so.
    let files = exchange(&service, &there.files).unwrap();
    ask(
        &service,
        Role::Carrier,
        Request::Sent {
            files: files.clone(),
        },
    )
    .unwrap();
    assert_eq!(service.status().travel, waits);
    there.files = files;
    assert_eq!(exchange(&service, &there.files), None);
    let is_together = |service: &Service| {
        matches!(
            service.status().travel,
            Travel::Together {
                last: Some(_),
                waits: false
            }
        )
    };
    assert!(is_together(&service));
    assert!(!hints(&service).contains(&About::NoWords));

    let (laptop, other) = second();
    put_in(&other, note("Router", "r"));
    carry(&other, &mut there);
    let Travel::Found {
        computers: found, ..
    } = other.status().travel
    else {
        panic!("{:?}", other.status().travel);
    };
    assert_eq!(found, ["pc"]);
    assert!(!other.status().files_may_go());
    let look = Request::LookInside { words: words() };
    let Ok(Reply::Inside(Some(inside))) = window(&other, look) else {
        panic!("there is a set");
    };
    assert_eq!((inside.by.as_str(), inside.entries), ("pc", 1));
    assert!(inside.is_vouched && !inside.takes_a_place && inside.at.is_some());
    // Looking has taken nothing.
    assert_eq!(titles(&other), ["Router"]);
    let others = "legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth useful \
                  legal winner thank year wave sausage worth title";
    let words_of_others = Request::Words {
        words: Secret::new(others),
    };
    assert_eq!(window(&other, words_of_others), Err(Refusal::WrongWords));
    done(&other, Request::Words { words: words() });
    assert_eq!(titles(&other), ["Router", "Shop"]);
    carry(&other, &mut there);
    carry(&service, &mut there);
    carry(&other, &mut there);
    assert_eq!(titles(&service), ["Router", "Shop"]);
    assert_eq!(computers(&service).0, ["laptop", "pc"]);
    assert!(is_together(&service) && is_together(&other));

    let shop = core(&other)
        .rows()
        .into_iter()
        .find(|row| row.title == "Shop");
    let shop = shop.unwrap().id;
    assert_eq!(show(&other, &shop, field::PASSWORD).unwrap(), SECRET);
    // Quiet from now on.
    let sets = there.sets;
    carry(&service, &mut there);
    carry(&other, &mut there);
    assert_eq!(there.sets, sets);
    for computer in [&pc, &laptop] {
        computer.never_shows(SECRET);
        computer.never_shows("abandon");
        computer.is_never_on_the_disk("Shop");
    }
    let all: Vec<u8> = there
        .files
        .0
        .values()
        .flat_map(|file| file.0.clone())
        .collect();
    for word in [SECRET, "Shop", "Router", "abandon"] {
        assert!(!all.windows(word.len()).any(|part| part == word.as_bytes()));
    }
}

/// What was changed right before the screen was locked still gets out.
#[test]
fn a_locked_computer_hands_over_what_was_ready_and_nothing_else() {
    let (pc, service, mut there) = first();
    put_in(&service, note("New", "x"));
    service.lock();
    let files = exchange(&service, &there.files).expect("it was sealed for the way");
    // Somebody else was faster. It can't take anything in without its key.
    let other = Files::default();
    let answer = ask(&service, Role::Carrier, Request::Exchange { there: other });
    assert_eq!(answer, Err(Refusal::Locked));
    let sent = Request::Sent {
        files: files.clone(),
    };
    assert_eq!(ask(&service, Role::Carrier, sent), Ok(Reply::Done));
    let again = Request::Exchange {
        there: there.files.clone(),
    };
    assert_eq!(ask(&service, Role::Carrier, again), Err(Refusal::Locked));
    there.files = files;
    sign_in(&service, "amber");
    let sets = there.sets;
    carry(&service, &mut there);
    assert_eq!(there.sets, sets);
    let (_laptop, laptop) = second();
    exchange(&laptop, &there.files);
    done(&laptop, Request::Words { words: words() });
    assert_eq!(titles(&laptop), ["New", "Shop"]);
    pc.never_shows(SECRET);
}

/// Another computer that this one doesn't know puts its own set there again and again. The same answer to it is worth one commit, also when the
/// screen locks.
#[test]
fn what_was_said_already_isnt_sent_again_and_again() {
    let (_pc, service, mut there) = first();
    let other = there.files.clone();
    put_in(&service, note("New", "x"));
    carry(&service, &mut there);
    let sets = there.sets;
    for _ in 0..5 {
        there.files = other.clone();
        carry(&service, &mut there);
    }
    assert_eq!(there.sets, sets + 1);
    service.lock();
    let exchange = Request::Exchange {
        there: there.files.clone(),
    };
    let answer = ask(&service, Role::Carrier, exchange);
    assert_eq!(
        answer,
        Err(Refusal::Locked),
        "nothing was sealed for the way"
    );
    // Something new gets out over whatever is there.
    sign_in(&service, "amber");
    put_in(&service, note("Newer", "y"));
    carry(&service, &mut there);
    assert_eq!(there.sets, sets + 2);
}

#[test]
fn a_code_on_both_screens_lets_a_computer_in() {
    let (pc, service, mut there) = first();
    let (_laptop, laptop) = second();
    let early = window(&laptop, Request::AskToEnter);
    assert!(matches!(early, Err(Refusal::Other(_))), "{early:?}");
    exchange(&laptop, &there.files);
    let Ok(Reply::Text(code)) = window(&laptop, Request::AskToEnter) else {
        panic!("it has a code");
    };
    carry(&laptop, &mut there);
    // The window can show it again later.
    assert_eq!(computers(&laptop).1[0].code, code);
    assert!(matches!(laptop.status().travel, Travel::Found { .. }));

    carry(&service, &mut there);
    let (list, asking) = computers(&service);
    assert_eq!((list.len(), asking.len()), (1, 1));
    assert_eq!(
        (&asking[0].name, &asking[0].code),
        (&"laptop".to_owned(), &code)
    );
    let let_in = |code: &str| Request::LetIn {
        name: "laptop".into(),
        code: code.into(),
    };
    let wrong = window(&service, let_in("0000 0000 0000"));
    assert!(matches!(wrong, Err(Refusal::Other(_))), "{wrong:?}");
    // The other computer gets everything, so the guard asks.
    pc.guard.will_say(Answer::No);
    assert_eq!(window(&service, let_in(&code)), Err(Refusal::No));
    assert_eq!(computers(&service).0, ["pc"]);
    done(&service, let_in(&code));
    carry(&service, &mut there);
    // Whoever has the repository could have answered, so nothing comes in before the owner says here that the number is the same.
    carry(&laptop, &mut there);
    assert!(titles(&laptop).is_empty());
    assert_eq!(computers(&laptop).1[0].code, code);
    let same = |code: &str| Request::SameCode { code: code.into() };
    let wrong = window(&laptop, same("0000 0000 0000"));
    assert!(matches!(wrong, Err(Refusal::Other(_))), "{wrong:?}");
    done(&laptop, same(&code));
    carry(&laptop, &mut there);
    assert_eq!(titles(&laptop), ["Shop"]);
    assert!(matches!(
        window(&laptop, same(&code)),
        Err(Refusal::Other(_))
    ));
    assert!(laptop.status().files_may_go());
    carry(&service, &mut there);
    assert_eq!(
        computers(&service),
        (vec!["laptop".into(), "pc".into()], vec![])
    );

    // Without the words, but with the same paper as the others.
    assert!(!hints(&laptop).contains(&About::NoWords));
}

#[test]
fn a_computer_that_was_turned_away_stays_outside() {
    let (_pc, service, mut there) = first();
    let (_laptop, laptop) = second();
    exchange(&laptop, &there.files);
    let Ok(Reply::Text(code)) = window(&laptop, Request::AskToEnter) else {
        panic!("it has a code");
    };
    carry(&laptop, &mut there);
    carry(&service, &mut there);
    done(
        &service,
        Request::SendAway {
            name: "laptop".into(),
            code,
        },
    );
    carry(&service, &mut there);
    let sets = there.sets;
    for _ in 0..3 {
        carry(&laptop, &mut there);
        carry(&service, &mut there);
    }
    assert_eq!(there.sets, sets, "it doesn't ask again by itself");
    assert!(titles(&laptop).is_empty());
    assert!(!laptop.status().files_may_go());
    assert!(computers(&service).1.is_empty());
}

#[test]
fn a_lost_laptop_gets_nothing_new_and_the_list_says_what_it_knew() {
    let (_pc, service, mut there) = first();
    let (_laptop, laptop) = second();
    exchange(&laptop, &there.files);
    done(&laptop, Request::Words { words: words() });
    let line = "ssh-ed25519 AAAAlaptop doma";
    let key = Request::OwnKey { line: line.into() };
    ask(&laptop, Role::Carrier, key).unwrap();
    carry(&laptop, &mut there);
    carry(&service, &mut there);

    let remove = Request::RemoveComputer {
        name: "laptop".into(),
        words: None,
    };
    done(&service, remove);
    put_in(&service, note("New", "x"));
    carry(&service, &mut there);
    let now = hints(&service);
    assert!(now.contains(&About::KnownTo("laptop".into())));
    assert!(now.contains(&About::StillAtHost("laptop".into())));
    // The words have let in the PC itself, so nobody has to look for the paper.
    assert!(!now.contains(&About::NoWords));
    let Ok(Reply::AtHost(host)) = window(&service, Request::AtHost) else {
        panic!("there is something at the host");
    };
    assert_eq!(host.removed[0].line.as_deref(), Some(line));
    assert_eq!(host.paper.unwrap().is_at_host, None);
    done(
        &service,
        Request::IsAtHost {
            key: HostKey::Computer("laptop".into()),
            yes: false,
        },
    );
    assert!(!hints(&service).contains(&About::StillAtHost("laptop".into())));

    // The laptop goes on writing.
    put_in(&laptop, note("Of the thief", "x"));
    carry(&laptop, &mut there);
    let removed = Travel::OnlyHere { why: Why::Removed };
    assert_eq!(laptop.status().travel, removed);
    assert_eq!(titles(&laptop), ["Of the thief", "Shop"]);
    carry(&service, &mut there);
    assert_eq!(titles(&service), ["New", "Shop"]);

    // A change of the password ends the hint about it, on this computer and on every other one.
    let shop = core(&service)
        .rows()
        .into_iter()
        .find(|row| row.title == "Shop");
    let change = Request::Change {
        id: shop.unwrap().id,
        fields: vec![(field::PASSWORD.into(), Some(Secret::new("another")))],
    };
    done(&service, change);
    assert!(!hints(&service).contains(&About::KnownTo("laptop".into())));
}

/// The owner buys another laptop and gives it the name of the stolen one.
#[test]
fn a_new_laptop_takes_the_place_of_the_stolen_one() {
    let (_pc, service, mut there) = first();
    let (_stolen, stolen) = second();
    exchange(&stolen, &there.files);
    let own_key = |service: &Service, line: &str| {
        let line = line.into();
        ask(service, Role::Carrier, Request::OwnKey { line })
    };
    // Nobody knows whose it would be yet, so the carrier has to say it again.
    assert!(own_key(&stolen, "ssh-ed25519 AAAAstolen").is_err());
    done(&stolen, Request::Words { words: words() });
    own_key(&stolen, "ssh-ed25519 AAAAstolen").unwrap();
    carry(&stolen, &mut there);
    carry(&service, &mut there);

    let (_new, new) = second();
    exchange(&new, &there.files);
    let look = Request::LookInside { words: words() };
    let Ok(Reply::Inside(Some(inside))) = window(&new, look) else {
        panic!("there is a set");
    };
    assert!(inside.takes_a_place);
    let took_a_place = About::TookAPlace("laptop".into());
    assert!(!hints(&new).contains(&took_a_place));
    done(&new, Request::Words { words: words() });
    // The carrier is faster than the owner.
    own_key(&new, "ssh-ed25519 AAAAnew").unwrap();
    assert!(hints(&new).contains(&took_a_place));
    let lost = |name: &str| Request::WasLost { name: name.into() };
    assert_eq!(window(&new, lost("pc")), Err(Refusal::NoSuchEntry));
    done(&new, lost("laptop"));
    assert!(hints(&new).contains(&About::KnownTo("laptop".into())));
    assert!(!hints(&new).contains(&took_a_place));
    assert_eq!(window(&new, lost("laptop")), Err(Refusal::NoSuchEntry));
    let Ok(Reply::AtHost(host)) = window(&new, Request::AtHost) else {
        panic!("there is something at the host");
    };
    let line = host.removed[0].line.as_deref();
    assert_eq!(line, Some("ssh-ed25519 AAAAstolen"), "and not its own");
    put_in(&new, note("New", "x"));
    carry(&new, &mut there);
    carry(&service, &mut there);
    assert_eq!(titles(&service), ["New", "Shop"]);
    carry(&stolen, &mut there);
    assert_eq!(titles(&stolen), ["Shop"]);
}

/// The setup of the PC has come to the laptop, which had the entries already. So both computers are called `pc` after the next start.
#[test]
fn a_computer_with_the_name_of_another_one_can_take_that_one_off_the_list() {
    let (_pc, service, mut there) = first();
    let (mut laptop, before) = second();
    exchange(&before, &there.files);
    done(&before, Request::Words { words: words() });
    carry(&before, &mut there);
    drop(before);
    laptop.name = "pc";
    let after = laptop.service();
    sign_in(&after, "coral");
    assert_eq!(after.status().computer, "laptop");
    let remove = |name: &str| Request::RemoveComputer {
        name: name.into(),
        words: None,
    };
    assert!(window(&after, remove("laptop")).is_err());
    done(&after, remove("pc"));
    carry(&after, &mut there);
    exchange(&service, &there.files);
    let is_off = Travel::OnlyHere { why: Why::Removed };
    assert_eq!(service.status().travel, is_off);
}

/// Everything that a program can do that carries the files, or that has the repository.
#[test]
fn a_carrier_that_lies_changes_nothing() {
    let (_pc, service, mut there) = first();
    let id = put_in(&service, note("Note", "one"));
    let old = there.files.clone();
    carry(&service, &mut there);
    let good = there.files.clone();
    let mut lies: Vec<Files> = vec![Files::default(), old];
    for path in good.0.keys() {
        let mut broken = good.clone();
        broken.0.insert(path.clone(), Bytes(b"nonsense".to_vec()));
        lies.push(broken);
        let mut less = good.clone();
        less.0.remove(path);
        lies.push(less);
    }
    let mut more = good.clone();
    let odd = ["../../x", "entries/0/x", "mark/x", "/etc/passwd"];
    more.0
        .extend(odd.map(|path| (path.to_owned(), Bytes(b"x".to_vec()))));
    lies.push(more);
    for lie in &lies {
        // Whatever comes, it says again what the set should be.
        let files = exchange(&service, lie).expect("that isn't the set");
        assert!(files.0.keys().all(|path| good.0.contains_key(path)));
        assert_eq!(titles(&service), ["Note", "Shop"]);
        assert_eq!(show(&service, &id, field::NOTE).unwrap(), "one");
        assert_eq!(computers(&service).0, ["pc"]);
    }
    assert!(hints(&service).contains(&About::WentBack));
    // It says that everything has arrived, with a set of somebody else.
    let sent = Request::Sent {
        files: Files::default(),
    };
    assert!(ask(&service, Role::Carrier, sent).is_err());
    for request in [
        Request::Sent {
            files: good.clone(),
        },
        Request::Stays {
            why: Why::NotPrivate,
        },
    ] {
        ask(&service, Role::Carrier, request).unwrap();
    }
    carry(&service, &mut there);
    let there_now = service.status().travel;
    assert!(
        matches!(there_now, Travel::Together { waits: false, .. }),
        "{there_now:?}"
    );
    let huge = Files([("entries/0/x".to_owned(), Bytes(vec![0; 2 << 20]))].into());
    let huge = ask(&service, Role::Carrier, Request::Exchange { there: huge });
    assert!(matches!(huge, Err(Refusal::Other(_))));
}

#[test]
fn only_the_carrier_carries_and_only_the_window_decides() {
    let (_pc, service, there) = first();
    let requests = |words: Secret| {
        [
            Request::Exchange {
                there: there.files.clone(),
            },
            Request::Sent {
                files: there.files.clone(),
            },
            Request::OwnKey { line: "x".into() },
            Request::LookInside {
                words: words.clone(),
            },
            Request::Words {
                words: words.clone(),
            },
            Request::NewWords { words },
            Request::SameCode { code: "x".into() },
            Request::WasLost { name: "pc".into() },
            Request::AtHost,
            Request::IsAtHost {
                key: HostKey::Paper,
                yes: true,
            },
            Request::RemoveComputer {
                name: "pc".into(),
                words: None,
            },
        ]
    };
    for role in [
        Role::Program,
        Role::Typed,
        Role::Search,
        Role::Desk,
        Role::Finder,
    ] {
        for request in requests(words()) {
            let said = format!("{role:?}: {request:?}");
            assert_eq!(
                ask(&service, role, request),
                Err(Refusal::NotForYou),
                "{said}"
            );
        }
    }
    let as_window = ask(
        &service,
        Role::Window,
        Request::Exchange {
            there: there.files.clone(),
        },
    );
    assert_eq!(as_window, Err(Refusal::NotForYou));
    let as_carrier = ask(&service, Role::Carrier, Request::Words { words: words() });
    assert_eq!(as_carrier, Err(Refusal::NotForYou));
}

/// Another paper, because somebody has seen the old one. It opens this computer, too, if nobody knows the password any more.
#[test]
fn a_new_paper_opens_everything_and_the_old_one_nothing() {
    let (mut pc, service, mut there) = first();
    let new = "legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth useful \
               legal winner thank year wave sausage worth title";
    let change = || Request::NewWords {
        words: Secret::new(new),
    };
    pc.guard.will_say(Answer::No);
    assert_eq!(window(&service, change()), Err(Refusal::No));
    done(&service, change());
    carry(&service, &mut there);
    drop(service);
    let service = pc.restarts();
    assert_eq!(sign_in(&service, "forgotten"), State::OtherPassword);
    let old = window(&service, Request::Words { words: words() });
    assert_eq!(old, Err(Refusal::WrongWords));
    let typed = Request::Words {
        words: Secret::new(new),
    };
    done(&service, typed);
    assert_eq!(titles(&service), ["Shop"]);

    let (_laptop, laptop) = second();
    exchange(&laptop, &there.files);
    let old = Request::LookInside { words: words() };
    assert_eq!(window(&laptop, old), Err(Refusal::WrongWords));
    let look = Request::LookInside {
        words: Secret::new(new),
    };
    assert!(matches!(window(&laptop, look), Ok(Reply::Inside(Some(_)))));
}

#[test]
fn why_nothing_leaves_is_there_until_something_does() {
    let (_pc, service, mut there) = first();
    let stays = |why| ask(&service, Role::Carrier, Request::Stays { why }).unwrap();
    stays(Why::NotPrivate);
    let only_here = |why| Travel::OnlyHere { why };
    assert_eq!(service.status().travel, only_here(Why::NotPrivate));
    assert!(
        service.status().files_may_go(),
        "the words bring it back all the same"
    );
    assert!(hints(&service).contains(&About::OnlyHere(Why::NotPrivate)));
    put_in(&service, note("New", "x"));
    // It could read, and still not write.
    let files = exchange(&service, &there.files).unwrap();
    assert_eq!(service.status().travel, only_here(Why::NotPrivate));
    stays(Why::MayNotSend);
    assert_eq!(service.status().travel, only_here(Why::MayNotSend));
    ask(
        &service,
        Role::Carrier,
        Request::Sent {
            files: files.clone(),
        },
    )
    .unwrap();
    there.files = files;
    carry(&service, &mut there);
    assert!(matches!(
        service.status().travel,
        Travel::Together {
            last: Some(_),
            waits: false
        }
    ));
    done(&service, Request::OnlyIReadIt { yes: true });
    let there = there.files;
    let answer = ask(&service, Role::Carrier, Request::Exchange { there });
    assert!(matches!(
        answer,
        Ok(Reply::Exchange {
            only_i_read_it: true,
            files: None
        })
    ));
}
