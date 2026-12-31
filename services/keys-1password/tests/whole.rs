//! Doma Keys with `op` in place of the app: the real service with its files, this program, and the made-up `op`. What both ways have in common
//! is in `services/keys/tests/one_password.rs`.

#[path = "../../keys/tests/common/mod.rs"]
mod common;
#[path = "../../keys/tests/common/one_password.rs"]
mod sync;

use common::*;
use doma_keys::one_password::{Now, SignIn, Standing, Trouble, Wish};
use doma_keys::*;
use doma_keys_1password::{Op, Program};
use doma_keys_service::service::{Service, Typer};
use doma_one_password::fake::{Account as Phone, FOLDER, Fail, Wish as Goes};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use sync::*;

const PASSWORD: &str = "ember-in-the-dark";

struct Computer {
    pc: Pc,
    phone: Phone,
    place: PathBuf,
    runs: Starts,
}

fn computer() -> Computer {
    let pc = Pc::new();
    let account = pc.folder.path().join("account");
    let phone = Phone::make(&account).unwrap();
    phone
        .change(|world| world.password = PASSWORD.into())
        .unwrap();
    let folder = pc.folder.path().join("run");
    let number = AtomicUsize::new(0);
    let (place, runs) = socket(&pc, "1password", move |stream, runs| {
        // systemd makes a new one for each start and takes it away afterwards.
        let own = folder.join(number.fetch_add(1, Ordering::SeqCst).to_string());
        std::fs::create_dir_all(&own).unwrap();
        let program = Program::Here(env!("CARGO_BIN_EXE_doma-keys-fake-op").into());
        let op = Op::new(program, own.clone(), Some(stream));
        serves(
            stream,
            runs,
            op.with(FOLDER, &account, Duration::from_secs(20)),
        );
        std::fs::remove_dir_all(own).unwrap();
    });
    Computer {
        pc,
        phone,
        place,
        runs,
    }
}

impl Computer {
    fn starts(&self) -> (Arc<Service>, Arc<Feed>) {
        let service = self.pc.service();
        begins(&service, &self.place);
        let feed = core(&service).watch();
        sign_in(&service, "amber");
        (service, feed)
    }

    /// The commands of `op` that ask the server.
    fn calls(&self) -> usize {
        self.phone.calls().unwrap().len()
    }
}

fn sam(password: &str) -> SignIn {
    SignIn {
        address: "my.1password.com".into(),
        email: "sam@example.invalid".into(),
        secret_key: Secret::new("A3-AAAAAA-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA"),
        password: Secret::new(password),
        ..SignIn::default()
    }
}

fn wrong(trouble: Trouble) -> Refusal {
    Refusal::Other(trouble.to_string())
}

fn begins_with(service: &Service, feed: &Feed, sign_in: SignIn, keeps: bool) {
    wish(service, Wish::SignIn { sign_in, keeps }).unwrap();
    until(service, feed, "first", |now| {
        matches!(now.now, Now::First(_))
    });
    wish(service, Wish::Begin).unwrap();
    let now = until(service, feed, "begins", is_over);
    assert_eq!(now.now, Now::Same);
}

fn has(service: &Service, title: &str) -> bool {
    Core::rows(service).iter().any(|row| row.title == title)
}

#[test]
fn it_stays_signed_in_and_keeps_everything_sealed() {
    let mut own = computer();
    let shop = own
        .phone
        .add_login("Shop", "https://shop.example", "sam", SECRET)
        .unwrap();
    let (service, feed) = own.starts();
    // Something wrong stays on its page, and nothing of it is kept.
    let mistyped = Wish::SignIn {
        sign_in: sam("ember"),
        keeps: true,
    };
    assert_eq!(wish(&service, mistyped), Err(wrong(Trouble::WrongSignIn)));
    assert_eq!(state(&service).now, Now::Off);
    assert!(!own.pc.path("one-password.sealed").exists());

    begins_with(&service, &feed, sam(PASSWORD), true);
    let now = state(&service);
    assert_eq!(
        (now.email.as_str(), now.keeps_password),
        ("sam@example.invalid", true)
    );
    assert!(has(&service, "Shop"));
    put_in(
        &service,
        NewEntry::login(
            "Mine",
            "https://mine.example",
            "sam",
            Secret::new("mine-secret"),
        ),
    );
    looks(&service, &feed);
    assert_eq!(own.phone.world().unwrap().items.len(), 2);

    // Locked: `op` and its folder are gone at once. Unlocked: it goes on, and this computer is no new one.
    own.phone
        .change(|world| world.code = Some("123456".into()))
        .unwrap();
    for _ in 0..2 {
        service.lock();
        while own.runs.runs() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            std::fs::read_dir(own.pc.folder.path().join("run"))
                .unwrap()
                .count(),
            0
        );
        own.phone.set_password(&shop, "from the phone").unwrap();
        service.unlock(Typer::Screen, b"amber");
        until(&service, &feed, "unlocked", |now| {
            now.now == Now::Same && now.last.is_some()
        });
    }
    drop(service);
    let service = own.pc.restarts();
    begins(&service, &own.place);
    let feed = core(&service).watch();
    sign_in(&service, "amber");
    until(&service, &feed, "restarted", |now| {
        now.now == Now::Same && now.last.is_some()
    });

    // The password was changed on the phone. It is tried once, and then nobody asks 1Password any more.
    service.lock();
    own.phone
        .change(|world| world.password = "another-one".into())
        .unwrap();
    service.unlock(Typer::Screen, b"amber");
    until(&service, &feed, "changed", |now| {
        now.now == Now::WantsPassword
    });
    assert_eq!(service.status().one_password, Standing::WantsYou);
    let calls = own.calls();
    put_in(
        &service,
        NewEntry::login("Later", "https://later.example", "sam", Secret::new("x")),
    );
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(own.calls(), calls);
    let mistyped = Wish::Password {
        password: Secret::new("ember"),
    };
    assert_eq!(wish(&service, mistyped), Err(wrong(Trouble::WrongSignIn)));
    assert_eq!(state(&service).now, Now::WantsPassword);
    let password = Secret::new("another-one");
    wish(&service, Wish::Password { password }).unwrap();
    until(&service, &feed, "again", |now| now.now == Now::Same);
    assert_eq!(own.phone.world().unwrap().items.len(), 3);

    for secret in [PASSWORD, "another-one", "A3-AAAAAA", "mine-secret"] {
        let visible = own.phone.calls().unwrap();
        assert!(
            !visible
                .iter()
                .any(|call| call.visible.join(" ").contains(secret))
        );
        let kept = std::fs::read_dir(own.pc.path("")).unwrap();
        for file in kept
            .map(|file| file.unwrap().path())
            .filter(|path| path.is_file())
        {
            let bytes = std::fs::read(&file).unwrap();
            assert!(
                !bytes
                    .windows(secret.len())
                    .any(|part| part == secret.as_bytes()),
                "{file:?}"
            );
        }
    }
}

#[test]
fn without_the_box_the_password_never_stays() {
    let own = computer();
    let (service, feed) = own.starts();
    begins_with(&service, &feed, sam(PASSWORD), false);
    assert!(!state(&service).keeps_password);
    // The session goes on without it, for half an hour.
    assert_eq!(looks(&service, &feed).now, Now::Same);
    service.lock();
    service.unlock(Typer::Screen, b"amber");
    until(&service, &feed, "locked", |now| {
        now.now == Now::WantsPassword
    });
    let password = Secret::new(PASSWORD);
    wish(&service, Wish::Password { password }).unwrap();
    until(&service, &feed, "typed", |now| now.now == Now::Same);
}

#[test]
fn a_code_is_asked_for_and_a_wrong_one_can_be_typed_again() {
    let own = computer();
    own.phone
        .change(|world| world.code = Some("123456".into()))
        .unwrap();
    let (service, feed) = own.starts();
    let now = wish(
        &service,
        Wish::SignIn {
            sign_in: sam(PASSWORD),
            keeps: true,
        },
    );
    assert_eq!(now.unwrap().now, Now::WantsCode);
    let code = |code: &str| Wish::Code {
        code: Secret::new(code),
    };
    for _ in 0..2 {
        assert_eq!(
            wish(&service, code("000000")),
            Err(wrong(Trouble::WrongCode))
        );
        assert_eq!(state(&service).now, Now::WantsCode);
    }
    wish(&service, code("123456")).unwrap();
    until(&service, &feed, "in", |now| {
        matches!(now.now, Now::First(_))
    });
}

#[test]
fn it_goes_on_after_everything_that_can_go_wrong() {
    let own = computer();
    let (service, feed) = own.starts();
    begins_with(&service, &feed, sam(PASSWORD), true);
    let fails = |fail, only: &str| {
        let goes = Goes {
            fail: Some(fail),
            only: Some(only.into()),
            times: Some(1),
            ..Goes::default()
        };
        own.phone.wish(&goes).unwrap();
    };
    for (fail, trouble, standing) in [
        (Fail::Offline, Trouble::NoNetwork, Standing::Waits),
        (Fail::Down, Trouble::NoNetwork, Standing::Waits),
        (Fail::Busy, Trouble::TooMany, Standing::Waits),
    ] {
        fails(fail, "item list");
        wish(&service, Wish::Look).unwrap();
        let now = until(&service, &feed, "fails", |now| {
            matches!(now.now, Now::Trouble(_))
        });
        assert_eq!(now.now, Now::Trouble(trouble), "{fail:?}");
        assert_eq!(service.status().one_password, standing);
        assert!(!Core::looks_elsewhere(&*service, "shop.example"));
    }
    // What is typed meanwhile waits.
    let waits = state(&service).waits;
    put_in(
        &service,
        NewEntry::login("Mine", "https://mine.example", "sam", Secret::new("x")),
    );
    assert_eq!((waits, state(&service).waits), (0, 1));
    // After too many requests, only a click asks again so soon.
    wish(&service, Wish::Look).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        own.phone.world().unwrap().items.len(),
        0,
        "1Password wants a break"
    );
}

#[test]
fn another_account_begins_anew_and_a_service_account_needs_no_password() {
    let own = computer();
    let (service, feed) = own.starts();
    begins_with(&service, &feed, sam(PASSWORD), true);
    let film = own
        .phone
        .add_login("Film", "https://film.example", "sam", "one")
        .unwrap();
    looks(&service, &feed);
    let team = own.phone.world().unwrap().vaults[1].id.clone();
    own.phone.move_to(&film, &team).unwrap();
    own.phone
        .change(|world| {
            world.token = Some("ops_right".into());
            world.vaults[1].others.clear();
        })
        .unwrap();
    let token = |token: &str| SignIn {
        token: Some(Secret::new(token)),
        ..SignIn::default()
    };
    let sign_in = token("ops_wrong");
    let refused = wish(
        &service,
        Wish::SignIn {
            sign_in,
            keeps: true,
        },
    );
    assert_eq!(refused, Err(wrong(Trouble::WrongSignIn)));
    // The way from before goes on.
    assert_eq!(looks(&service, &feed).now, Now::Same);
    let sign_in = token("ops_right");
    wish(
        &service,
        Wish::SignIn {
            sign_in,
            keeps: true,
        },
    )
    .unwrap();
    let another = Now::Trouble(Trouble::AnotherAccount);
    until(&service, &feed, "another", |now| now.now == another);
    wish(&service, Wish::GoOn).unwrap();
    let now = until(&service, &feed, "anew", |now| {
        matches!(now.now, Now::First(_))
    });
    assert!(
        matches!(&now.vaults[..], [vault] if vault.takes_new && vault.is_own),
        "{now:?}"
    );
    wish(&service, Wish::Begin).unwrap();
    until(&service, &feed, "begins", |now| now.now == Now::Same);
    let films = Core::rows(&*service);
    assert_eq!(
        films
            .iter()
            .filter(|row| row.title == "Film" && row.deleted.is_none())
            .count(),
        1
    );
}

/// Out of 1Password, a key is as good as one that has moved in here, and `ssh` can sign in with it.
#[test]
fn an_ssh_key_comes_here_whole_and_never_goes_back() {
    let own = computer();
    let private = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIIGfKzSz7uHyXDUE6EsGXDIvzW4/tFm68+GlRbHlIeiu\n-----END PRIVATE KEY-----\n";
    let public = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAkj5YN8OM3bxZj+cwq5/77gVc9LYVUtaBIBAtny537+";
    let about = serde_json::json!({ "privateKey": private, "publicKey": public, "keyType": { "t": "ed25519", "c": 0 },
        "fingerprint": "SHA256:rwqDlovhVm3/k5FJD6xg6npDkomxkYqSeiI2difxh30" });
    let field = serde_json::json!({ "k": "sshKey", "n": "private_key", "t": "private key", "v": private,
        "a": { "guarded": "yes", "sshKeyAttributes": about } });
    let sections = serde_json::json!([{ "name": "", "title": "", "fields": [field] }]);
    let details =
        serde_json::json!({ "notesPlain": "", "passwordHistory": [], "sections": sections });
    let overview = serde_json::json!({ "title": "PC" });
    own.phone.add("114", overview, details).unwrap();
    let (service, feed) = own.starts();
    begins_with(&service, &feed, sam(PASSWORD), true);
    let rows = Core::rows(&*service);
    let [row] = &rows[..] else { panic!("{rows:?}") };
    assert_eq!((row.kind.clone(), row.title.as_str()), (Kind::SshKey, "PC"));
    assert!(row.public_key.starts_with(public), "{}", row.public_key);
    let copy = Use::Copy {
        field: field::PRIVATE_KEY.into(),
    };
    let by = who(Role::Desk);
    let values = Core::click(&*service, &by, &row.id, &copy, &[field::PRIVATE_KEY]).unwrap();
    let key = doma_key_programs::keys::Key::from_file(values[0].1.reveal());
    assert!(key.is_some(), "the agent can't use it");
    // The same key out of a file of the owner is no second one.
    let file = Secret::new(values[0].1.reveal());
    let compared = Core::compare(&*service, &NewEntry::ssh_key("~/.ssh/id_ed25519", file)).unwrap();
    assert_eq!(compared.id.as_ref(), Some(&row.id));
    let writes = |own: &Computer| {
        let calls = own.phone.calls().unwrap().into_iter();
        calls
            .filter(|call| call.visible.join(" ").contains("item edit"))
            .count()
    };
    let rename = Request::Change {
        id: row.id.clone(),
        fields: vec![(field::TITLE.into(), Some(Secret::new("Another name")))],
    };
    ask(&service, Role::Window, rename).unwrap();
    let now = looks(&service, &feed);
    assert_eq!((now.now, now.stays.len(), writes(&own)), (Now::Same, 1, 0));
}
