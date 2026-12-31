//! The whole way from a look to `op`, as the service, this program and the made-up `op` have it. Its own processes and its own JSON, but no
//! systemd.

#[allow(dead_code)]
#[path = "../../../crates/one-password/tests/world/mod.rs"]
mod world;

use doma_keys::one_password::{Fate, Key, SignIn, Trouble, Why};
use doma_keys::{Id, Secret, field};
use doma_keys_1password::{Op, Program};
use doma_one_password::fake::{Account as Phone, FOLDER, Fail, PhoneFirst, Wish};
use doma_one_password::{Helps, Line, Outcome, SignedIn, There, look, serve};
use jiff::Timestamp;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use world::Pc;

const PASSWORD: &str = "amber";
const SECRET_KEY: &str = "A3-AAAAAA-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA";

fn op() -> PathBuf {
    env!("CARGO_BIN_EXE_doma-keys-fake-op").into()
}

#[derive(Default)]
struct Service {
    sign_in: Option<SignIn>,
    asked: usize,
}

impl Helps for Service {
    fn sign_in(&mut self) -> Option<SignIn> {
        self.asked += 1;
        self.sign_in.clone()
    }

    fn signed_in(&mut self, account: &str, device: Secret) {
        assert_eq!(account, "p".repeat(26), "the number of the own vault");
        if let Some(sign_in) = &mut self.sign_in {
            sign_in.device = Some(device);
        }
    }
}

struct Computer {
    folder: tempfile::TempDir,
    phone: Phone,
    service: Service,
    pc: Pc,
    patience: Duration,
}

fn sam(password: &str) -> SignIn {
    SignIn {
        address: "https://my.1password.com/".into(),
        email: "sam@example.invalid".into(),
        secret_key: Secret::new(SECRET_KEY),
        password: Secret::new(password),
        ..SignIn::default()
    }
}

fn computer() -> Computer {
    let folder = tempfile::tempdir().unwrap();
    Computer {
        phone: Phone::make(&folder.path().join("account")).unwrap(),
        folder,
        service: Service {
            sign_in: Some(sam(PASSWORD)),
            asked: 0,
        },
        pc: Pc::new("pc"),
        patience: Duration::from_secs(30),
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
        let done = look(pc, &mut self.line, &mut known, &mut kept, Timestamp::now());
        (pc.known, pc.kept) = (known, kept);
        done
    }
}

impl Computer {
    /// While Doma Keys stays open. Afterwards, systemd takes the folder away.
    fn open<T>(&mut self, does: impl FnOnce(&mut Looks) -> T) -> T {
        let (own, other) = UnixStream::pair().unwrap();
        let folder = self.folder.path().join("run");
        std::fs::create_dir(&folder).unwrap();
        let account = self.folder.path().join("account");
        let patience = self.patience;
        let done = std::thread::scope(|scope| {
            let run = folder.clone();
            scope.spawn(move || {
                let program = Program::Here(op());
                let op = Op::new(program, run, Some(&other)).with(FOLDER, account, patience);
                let mut op = op;
                serve(&other, &mut op)
            });
            let mut looks = Looks {
                line: Line::new(own, &mut self.service),
                pc: &mut self.pc,
            };
            does(&mut looks)
        });
        std::fs::remove_dir_all(folder).unwrap();
        done
    }

    fn look(&mut self) -> Outcome {
        self.open(|looks| looks.look()).unwrap()
    }

    /// What every program could have read in `/proc`.
    fn visible(&self) -> String {
        let calls = self.phone.calls().unwrap();
        let calls = calls.iter().map(|call| call.visible.join(" "));
        calls.collect::<Vec<_>>().join("\n")
    }

    fn password(&self, id: &str) -> String {
        let item = self.phone.item(id).unwrap();
        let own = item.details["fields"].as_array().unwrap().iter();
        let mut own = own.filter(|field| field["designation"] == "password");
        own.next().unwrap()["value"].as_str().unwrap().into()
    }

    fn fails(&self, fail: Fail, only: &str) {
        let wish = Wish {
            fail: Some(fail),
            only: Some(only.into()).filter(|only: &String| !only.is_empty()),
            times: Some(1),
            ..Wish::default()
        };
        self.phone.wish(&wish).unwrap();
    }
}

/// Somebody types something in the window of Doma Keys, right now.
fn types(pc: &mut Pc, id: &Id, name: &str, text: &str) {
    let own = pc.entries.get_mut(id).unwrap();
    let now = Timestamp::now().as_millisecond() as u64;
    let at = own.entry.next(now, "pc");
    own.entry.set(name, Some(text), at);
}

fn new_login(pc: &mut Pc, title: &str, password: &str) -> Id {
    let mut phone = world::Phone::default();
    let site = format!("https://{}.example", title.to_lowercase());
    pc.login(&mut phone, title, &site, "sam", password)
}

#[test]
fn both_sides_are_the_same_and_no_secret_is_ever_visible() {
    let mut own = computer();
    let shop = own
        .phone
        .add_login("Shop", "https://shop.example", "sam", "secret-one")
        .unwrap();
    own.phone.add_passkey(&shop, "shop.example").unwrap();
    let mine = new_login(&mut own.pc, "Mine", "secret-mine");
    let phone = Phone::open(&own.folder.path().join("account"));
    let id = own.open(|looks| {
        let done = looks.look().unwrap();
        assert_eq!((done.trouble, done.came, done.went), (None, 1, 1));
        let id = looks.pc.one("Shop");
        assert_eq!(looks.pc.text(&id, field::PASSWORD), "secret-one");
        // What has gone there is read once more. After that nothing is new, and that is one command.
        looks.look().unwrap();
        let before = phone.calls().unwrap().len();
        assert_eq!(looks.look().unwrap().came, 0);
        assert_eq!(phone.calls().unwrap().len(), before + 1);

        types(looks.pc, &id, field::PASSWORD, "secret-two");
        types(looks.pc, &id, field::NOTE, "secret note");
        types(looks.pc, &id, "hidden/PIN", "secret-pin");
        let done = looks.look().unwrap();
        assert_eq!((done.trouble, done.went), (None, 1));
        phone.set_password(&shop, "secret-three").unwrap();
        assert_eq!(looks.look().unwrap().came, 1);
        assert_eq!(looks.pc.text(&id, field::PASSWORD), "secret-three");
        assert_eq!(looks.pc.text(&id, field::NOTE), "secret note");
        id
    });
    let item = own.phone.item(&shop).unwrap();
    assert!(item.details.to_string().contains("secret-pin"));
    assert_eq!(item.details["passkey"]["rpId"], "shop.example");
    let key = own.pc.key(&mine).unwrap();
    assert_eq!(own.password(key.item()), "secret-mine");
    assert_eq!(key.vault(), "p".repeat(26));

    // The next day, this computer is known, and nobody types anything.
    own.pc.delete_now(&id, true);
    let done = own.look();
    assert_eq!((done.trouble, done.went), (None, 1));
    assert_eq!(own.phone.item(&shop).unwrap().trashed, "Y");
    assert_eq!(
        own.phone.item(&shop).unwrap().details["passkey"]["rpId"],
        "shop.example"
    );
    assert_eq!(own.look().went, 0);

    let visible = own.visible();
    assert!(visible.contains("signin --raw") && visible.contains("item edit"));
    for secret in [
        "secret",
        PASSWORD,
        "A3-AAAAAA",
        "sam@",
        "1password.com",
        "shop",
    ] {
        assert!(
            !visible.to_lowercase().contains(&secret.to_lowercase()),
            "{secret}: {visible}"
        );
    }
}

#[test]
fn a_new_computer_needs_the_code_once_and_a_wrong_one_changes_nothing() {
    let mut own = computer();
    own.phone
        .change(|world| world.code = Some("123456".into()))
        .unwrap();
    own.open(|looks| {
        let wrong = looks.line.sign_in(sam("beryl"));
        assert_eq!(wrong, Err(Trouble::WrongSignIn));
        // Nobody waits for a code.
        let early = looks.line.code(Secret::new("123456"));
        assert_eq!(early, Err(Trouble::WrongCode));
        assert_eq!(looks.line.sign_in(sam(PASSWORD)), Ok(SignedIn::WantsCode));
        let wrong = looks.line.code(Secret::new("000000"));
        assert_eq!(wrong, Err(Trouble::WrongCode));
        assert_eq!(looks.line.sign_in(sam(PASSWORD)), Ok(SignedIn::WantsCode));
        assert_eq!(looks.line.code(Secret::new("123456")), Ok(SignedIn::Yes));
        assert!(looks.look().is_ok());
    });
    // The settings from last time say which computer this is.
    let device = own.service.sign_in.clone().unwrap().device.unwrap();
    assert!(device.reveal().contains("userUUID"));
    assert_eq!(own.look().trouble, None);
    // The password was changed on the phone.
    own.phone
        .change(|world| world.password = "beryl".into())
        .unwrap();
    assert_eq!(own.open(|looks| looks.look()), Err(Trouble::WrongSignIn));
}

#[test]
fn whatever_goes_wrong_the_next_look_goes_on() {
    let mut own = computer();
    own.phone
        .add_login("Shop", "https://shop.example", "sam", "one")
        .unwrap();
    let phone = Phone::open(&own.folder.path().join("account"));
    let fails = |fail, only: &str| {
        let wish = Wish {
            fail: Some(fail),
            only: Some(only.into()),
            times: Some(1),
            ..Wish::default()
        };
        phone.wish(&wish).unwrap();
    };
    own.open(|looks| {
        looks.look().unwrap();
        for (fail, trouble) in [
            (Fail::Offline, Trouble::NoNetwork),
            (Fail::Down, Trouble::NoNetwork),
            (Fail::Busy, Trouble::TooMany),
        ] {
            fails(fail, "item list");
            assert_eq!(looks.look(), Err(trouble), "{fail:?}");
        }
        // 1Password has ended the session, and Doma signs in again without a word.
        fails(Fail::SignedOut, "item list");
        assert!(looks.look().is_ok());

        // It is there, and `op` was killed before it could say so. The next look finds it by its mark.
        let id = new_login(looks.pc, "Mine", "x");
        fails(Fail::DiesAfterwards, "item create");
        let done = looks.look().unwrap();
        assert!(matches!(done.trouble, Some(Trouble::Other(_))), "{done:?}");
        let done = looks.look().unwrap();
        assert_eq!((done.trouble, done.went), (None, 0));
        assert!(looks.pc.key(&id).is_some());
        assert_eq!(phone.world().unwrap().items.len(), 2);

        // Somebody else was faster, and with a change that they never see.
        let key = looks.pc.key(&id).unwrap();
        types(looks.pc, &id, field::PASSWORD, "y");
        fails(Fail::Conflict, "item edit");
        assert_eq!(looks.look().unwrap().trouble, None);
        types(looks.pc, &id, field::NOTE, "quiet");
        let first = PhoneFirst {
            item: key.item().into(),
            password: "phone".into(),
        };
        let wish = Wish {
            phone_first: Some(first),
            times: Some(1),
            only: Some("item edit".into()),
            ..Wish::default()
        };
        phone.wish(&wish).unwrap();
        let done = looks.look().unwrap();
        assert!(done.stays.iter().any(|stay| stay.why == Why::SameMoment));
        looks.look().unwrap();
        assert_eq!(looks.pc.text(&id, field::PASSWORD), "phone");
        assert_eq!(looks.pc.text(&id, field::NOTE), "quiet");
    });
    assert_eq!(own.service.asked, 2);
}

#[test]
fn a_server_that_says_nothing_holds_up_nobody() {
    let mut own = computer();
    own.patience = Duration::from_secs(2);
    own.look();
    own.fails(Fail::Silent, "item list");
    let begun = std::time::Instant::now();
    assert_eq!(own.open(|looks| looks.look()), Err(Trouble::NoNetwork));
    assert!(begun.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_vault_is_only_the_owners_if_1password_says_so() {
    let mut own = computer();
    let film = own
        .phone
        .add_login("Film", "https://film.example", "sam", "one")
        .unwrap();
    let kinds = [
        ("PERSONAL", vec![], true),
        ("USER_CREATED", vec![], true),
        ("USER_CREATED", vec![("user", "allow_viewing")], true),
        ("USER_CREATED", vec![("user", "allow_editing")], false),
        ("USER_CREATED", vec![("group", "allow_viewing")], true),
        ("USER_CREATED", vec![("group", "create_items")], false),
        ("EVERYONE", vec![], false),
        ("SOMETHING_NEW", vec![], false),
        ("", vec![], false),
    ];
    let own_vault = own.phone.world().unwrap().vaults[0].id.clone();
    let other = own.phone.world().unwrap().vaults[1].id.clone();
    let key = Key::new(&other, &own.phone.move_to(&film, &other).unwrap()).unwrap();
    for (kind, others, is_own) in kinds {
        own.phone
            .change(|world| {
                world.vaults[1].kind = kind.into();
                let others = others
                    .iter()
                    .map(|(who, right)| ((*who).into(), (*right).into()));
                world.vaults[1].others = others.collect();
            })
            .unwrap();
        let list = own.open(|looks| looks.line.list()).unwrap();
        assert_eq!(list.account, own_vault);
        assert_eq!(list.own.contains(&other), is_own, "{kind} {others:?}");
    }
    own.open(|looks| {
        let gone = Key::new(&own_vault, &film).unwrap();
        let nowhere = Key::new("nowhere", "x").unwrap();
        let keys = [key.clone(), gone.clone(), nowhere];
        let fates = [Fate::There, Fate::Gone, Fate::NoVault];
        assert_eq!(looks.line.check(&keys).unwrap(), fates);
        // Many at once are looked up in the list.
        let many: Vec<Key> = std::iter::repeat_n(gone, 20).chain([key]).collect();
        let fates = looks.line.check(&many).unwrap();
        assert_eq!(fates.iter().filter(|fate| **fate == Fate::Gone).count(), 20);
        assert_eq!(fates.last(), Some(&Fate::There));
    });
}

const CODE: &str = "otpauth://totp/GitHub:sam?secret=JBSWY3DP";

/// Each as `op` finds it at 1Password, and as 1Password writes it into a file.
fn items() -> [(&'static str, &'static str, Value, Value); 4] {
    let login = json!([
        {"value": "sam", "name": "username", "fieldType": "T", "designation": "username"},
        {"value": "pw 1", "name": "password", "fieldType": "P", "designation": "password"},
    ]);
    let section =
        |fields: Value, name: &str| json!([{"title": name, "name": "s", "fields": fields}]);
    [
        (
            "001",
            "GitHub",
            json!({ "fields": login, "notesPlain": "This is a *note*.", "sections": section(json!([
                {"k": "concealed", "n": "TOTP_1", "t": "one-time password", "v": CODE},
                {"k": "concealed", "n": "X", "t": "PIN", "v": "12345"},
            ]), "Security") }),
            json!({ "loginFields": login, "notesPlain": "This is a *note*.", "sections": section(json!([
                {"title": "one-time password", "id": "TOTP_1", "value": {"totp": CODE}},
                {"title": "PIN", "id": "X", "value": {"concealed": "12345"}},
            ]), "Security") }),
        ),
        (
            "002",
            "Visa",
            json!({ "sections": section(json!([
                {"k": "string", "n": "ccnum", "t": "number", "v": "4111111111111111"},
                {"k": "monthYear", "n": "expiry", "t": "expiry date", "v": 202_912},
            ]), "") }),
            json!({ "sections": section(json!([
                {"title": "number", "id": "ccnum", "value": {"creditCardNumber": "4111111111111111"}},
                {"title": "expiry date", "id": "expiry", "value": {"monthYear": 202_912}},
            ]), "") }),
        ),
        (
            "112",
            "npm",
            json!({ "sections": section(json!([
                {"k": "concealed", "n": "credential", "t": "credential", "v": "npm_x"},
                {"k": "date", "n": "expires", "t": "expires", "v": 1_799_625_600},
            ]), "") }),
            json!({ "sections": section(json!([
                {"title": "credential", "id": "credential", "value": {"concealed": "npm_x"}},
                {"title": "expires", "id": "expires", "value": {"date": 1_799_625_600}},
            ]), "") }),
        ),
        (
            "003",
            "Wi-Fi",
            json!({ "notesPlain": "behind the door" }),
            json!({ "notesPlain": "behind the door" }),
        ),
    ]
}

/// The names of all fields come from two crates and three ways, and have to be the same, or everything is there twice.
#[test]
fn a_file_of_1password_and_op_give_the_same_entries() {
    let mut own = computer();
    let mut in_file = Vec::new();
    for (category, title, details, exported) in items() {
        let overview = json!({ "title": title, "url": "https://github.com/login", "tags": ["work"],
            "URLs": [{ "l": "website", "u": "https://github.com/login" }] });
        let id = own.phone.add(category, overview, details).unwrap();
        in_file.push(json!({
            "uuid": id, "favIndex": 0, "categoryUuid": category, "createdAt": 1_700_000_000, "updatedAt": 1_700_000_000,
            "state": "active", "details": exported,
            "overview": { "title": title, "url": "https://github.com/login", "tags": ["work"],
                          "urls": [{ "label": "website", "url": "https://github.com/login" }] },
        }));
    }
    let vault = own.phone.world().unwrap().vaults[0].clone();
    let vault = json!({ "attrs": { "uuid": vault.id, "name": vault.name }, "items": in_file });
    let data = json!({ "accounts": [{ "vaults": [vault] }] });
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("export.data", options).unwrap();
    zip.write_all(data.to_string().as_bytes()).unwrap();
    let file = std::io::Cursor::new(zip.finish().unwrap().into_inner());
    let read = doma_key_import::read_here(file, &Default::default()).unwrap();

    let folder = tempfile::tempdir().unwrap();
    let drawer = Arc::new(doma_vault::InMemory::default());
    let mut vault = doma_vault::Vault::new(&folder.path().join("set"), drawer, "pc").unwrap();
    let now = Timestamp::now().as_millisecond() as u64;
    vault.import(&read.entries, now).unwrap();
    let what = |entries: Vec<doma_vault::Entry>| -> BTreeMap<String, Vec<String>> {
        let entries = entries.into_iter().map(|entry| {
            let texts = entry
                .names()
                .map(|name| format!("{name}={}", entry.get(name).unwrap()));
            (entry.get(field::TITLE).unwrap().to_owned(), texts.collect())
        });
        entries.collect()
    };
    let from_file = what(vault.entries().map(|(_, entry)| entry.clone()).collect());
    own.look();
    let from_op = own.pc.entries.values().map(|own| own.entry.clone());
    assert_eq!(what(from_op.collect()), from_file);
}
