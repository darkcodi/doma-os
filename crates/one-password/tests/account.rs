//! What the made-up `op` does that nobody has recorded: the sign-in, a phone at the same time, and what goes wrong.

mod common;

use common::{Computer, said, with_input};
use doma_one_password::fake::{Account, Fail, PhoneFirst, Wish};
use doma_one_password::hidden::field;
use serde_json::json;
use std::fs::{File, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime};

const SIGN_IN: [&str; 2] = ["signin", "--raw"];
const VAULTS: [&str; 4] = ["vault", "list", "--format", "json"];

fn fails(computer: &Computer, fail: Fail) {
    let wish = Wish {
        fail: Some(fail),
        ..Wish::default()
    };
    computer.account.wish(&wish).unwrap();
}

#[test]
fn the_password_comes_from_a_pipe() {
    let mut computer = Computer::new();
    let wrong = computer.op(&SIGN_IN, Some("beryl\n"));
    assert_eq!(wrong.status.code(), Some(7));
    // Nobody to ask.
    let nobody = computer.op(&SIGN_IN, None);
    assert!(said(&nobody).contains("inappropriate ioctl"), "{nobody:?}");
    let right = computer.op(&SIGN_IN, Some("amber\n"));
    let second = String::from_utf8(right.stdout).unwrap().trim().to_owned();
    assert_eq!(second.len(), 43);
    assert_ne!(second, computer.token);
    computer.token = second;
    assert_eq!(computer.json(&["whoami"])["email"], "sam@example.invalid");
    assert!(computer.op(&["signout"], None).status.success());
    assert_eq!(computer.op(&VAULTS, None).status.code(), Some(1));
}

#[test]
fn a_session_ends_after_half_an_hour_without_a_word() {
    let computer = Computer::new();
    let folder = std::fs::read_dir(computer.sessions())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let sessions = std::fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().path());
    let session = sessions
        .into_iter()
        .find(|path| path.file_name().unwrap().to_str().unwrap().starts_with('.'));
    let session = File::options().write(true).open(session.unwrap()).unwrap();
    let ago = |minutes: u64| SystemTime::now() - Duration::from_secs(60 * minutes);
    session.set_modified(ago(29)).unwrap();
    assert!(computer.op(&VAULTS, None).status.success());
    // That was a word.
    assert!(session.metadata().unwrap().modified().unwrap() > ago(1));
    session.set_modified(ago(31)).unwrap();
    let late = computer.op(&VAULTS, None);
    assert_eq!(late.status.code(), Some(1));
    assert!(said(&late).contains("not currently signed in"));
}

#[test]
fn somebody_answers_at_a_terminal() {
    let folder = tempfile::tempdir().unwrap();
    let account = Account::make(&folder.path().join("account")).unwrap();
    let computer = Computer::signed_in(folder, account);
    computer
        .account
        .change(|world| world.code = Some("123456".into()))
        .unwrap();
    let main =
        rustix::pty::openpt(rustix::pty::OpenptFlags::RDWR | rustix::pty::OpenptFlags::NOCTTY)
            .unwrap();
    rustix::pty::grantpt(&main).unwrap();
    rustix::pty::unlockpt(&main).unwrap();
    let name = rustix::pty::ptsname(&main, Vec::new()).unwrap();
    let other = File::options()
        .read(true)
        .write(true)
        .open(name.to_str().unwrap())
        .unwrap();
    let mut add = computer.command();
    add.args([
        "account",
        "add",
        "--address",
        "my.1password.com",
        "--email",
        "sam@example.invalid",
    ]);
    add.stdin(other.try_clone().unwrap())
        .stdout(other.try_clone().unwrap())
        .stderr(other);
    let mut child = add.spawn().unwrap();
    drop(add);
    let (mut main, mut seen) = (File::from(main), String::new());
    let answers = [
        ("Secret Key", "A3-AAAAAA-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA"),
        ("password", "amber"),
        ("authentication code", "123456"),
    ];
    for (question, answer) in answers {
        let mut bytes = [0; 512];
        while !seen.contains(&format!("{question} for")) && !seen.contains(&format!("{question}: "))
        {
            let read = main.read(&mut bytes).unwrap();
            seen += &String::from_utf8_lossy(&bytes[..read]);
        }
        main.write_all(format!("{answer}\n").as_bytes()).unwrap();
    }
    assert!(child.wait().unwrap().success(), "{seen}");
    let mut bytes = [0; 512];
    let rest = main.read(&mut bytes).unwrap_or_default();
    seen += &String::from_utf8_lossy(&bytes[..rest]);
    assert!(!seen.contains("amber"), "{seen}");
}

#[test]
fn its_settings_belong_to_nobody_else() {
    let computer = Computer::new();
    let config = computer.home().join(".config/op/config");
    // The real one has it there as it is, too.
    assert!(
        std::fs::read_to_string(&config)
            .unwrap()
            .contains("A3-AAAAAA")
    );
    std::fs::set_permissions(&config, Permissions::from_mode(0o644)).unwrap();
    let open = computer.op(&VAULTS, None);
    assert!(
        said(&open).contains("permissions are too broad"),
        "{open:?}"
    );
}

#[test]
fn a_phone_changes_things_at_the_same_time() {
    let computer = Computer::new();
    let phone = &computer.account;
    let shop = phone
        .add_login("Shop", "https://shop.example", "sam", "first")
        .unwrap();
    let films = phone
        .add_login("Films", "https://films.example", "sam", "films")
        .unwrap();
    let get = |id: &str| computer.json(&["item", "get", id]);
    assert_eq!(get(&shop)["fields"][1]["value"], "first");
    phone.set_password(&shop, "second").unwrap();
    let now = get(&shop);
    assert_eq!(
        (&now["fields"][1]["value"], &now["version"]),
        (&json!("second"), &json!(2))
    );
    assert_eq!(
        now["fields"][1]["password_details"]["history"],
        json!(["first"])
    );

    let other = phone.world().unwrap().vaults[1].id.clone();
    let moved = phone.move_to(&shop, &other).unwrap();
    assert_ne!(moved, shop);
    assert_eq!(
        computer
            .op(&["item", "get", &shop, "--format", "json"], None)
            .status
            .code(),
        Some(1)
    );
    assert_eq!(get(&moved)["vault"]["name"], "Shared");
    phone.archive(&films).unwrap();
    assert_eq!(
        computer.json(&["item", "list"]).as_array().unwrap().len(),
        1
    );
    let all = computer.json(&["item", "list", "--include-archive"]);
    assert_eq!(all[0]["state"], "ARCHIVED");
}

#[test]
fn json_loses_a_passkey_and_an_argument_does_not() {
    let computer = Computer::new();
    let shop = computer
        .account
        .add_login("Shop", "https://shop.example", "sam", "first")
        .unwrap();
    computer.account.add_passkey(&shop, "shop.example").unwrap();
    let seen = computer.json(&["item", "get", &shop]);
    assert!(!seen.to_string().contains("passkey"), "{seen}");
    computer.json(&[
        "item",
        "edit",
        &shop,
        "password=second",
        "--title",
        "The shop",
    ]);
    let there = computer.account.item(&shop).unwrap();
    assert_eq!(there.details["passkey"]["rpId"], "shop.example");
    let done = computer.op(
        &["item", "edit", &shop, "--format", "json"],
        Some(&seen.to_string()),
    );
    assert!(done.status.success(), "{done:?}");
    let there = computer.account.item(&shop).unwrap();
    assert!(there.details["passkey"].is_null());
    // The phone still believes that there is one.
    assert_eq!(there.overview["passkey"]["rpId"], "shop.example");
}

#[test]
fn a_change_goes_on_top_of_what_the_phone_did_right_before() {
    let computer = Computer::new();
    let shop = computer
        .account
        .add_login("Shop", "https://shop.example", "sam", "first")
        .unwrap();
    let first = PhoneFirst {
        item: shop.clone(),
        password: "phone".into(),
    };
    let wish = Wish {
        phone_first: Some(first),
        times: Some(1),
        only: Some("item edit".into()),
        ..Wish::default()
    };
    computer.account.wish(&wish).unwrap();
    let answer = computer.json(&["item", "edit", &shop, "notesPlain=x"]);
    // One more than whoever has started it can expect.
    assert_eq!(answer["version"], 3);
    assert_eq!(answer["fields"][1]["value"], "phone");
    assert_eq!(
        computer.json(&["item", "edit", &shop, "notesPlain=y"])["version"],
        4
    );
}

#[test]
fn one_change_makes_everything_in_its_vault_old() {
    let computer = Computer::new();
    for number in 0..20 {
        let site = format!("https://{number}.example");
        computer
            .account
            .add_login(&format!("Site {number}"), &site, "sam", "x")
            .unwrap();
    }
    let list = computer.json(&["item", "list"]);
    let asked = |input: &str| {
        let before = computer.account.requests().unwrap();
        let done = computer.op(&["item", "get", "-", "--format", "json"], Some(input));
        assert!(done.status.success(), "{done:?}");
        computer.account.requests().unwrap() - before
    };
    assert_eq!(asked(&list.to_string()), 22);
    assert_eq!(asked(&list.to_string()), 2);
    let one = &list[7];
    computer
        .account
        .set_password(one["id"].as_str().unwrap(), "y")
        .unwrap();
    assert_eq!(asked(&json!([one]).to_string()), 3);
    assert_eq!(asked(&list.to_string()), 21);
}

#[test]
fn everything_can_go_wrong() {
    let computer = Computer::new();
    for (fail, code) in [
        (Fail::Offline, 1),
        (Fail::Down, 9),
        (Fail::Busy, 1),
        (Fail::SignedOut, 7),
        (Fail::Forbidden, 6),
    ] {
        fails(&computer, fail);
        assert_eq!(
            computer.op(&VAULTS, None).status.code(),
            Some(code),
            "{fail:?}"
        );
    }
    fails(&computer, Fail::Offline);
    assert_eq!(
        computer.op(&SIGN_IN, Some("amber\n")).status.code(),
        Some(4)
    );

    let requests = computer.account.requests().unwrap();
    computer
        .account
        .wish(&Wish {
            limit: Some(requests + 3),
            ..Wish::default()
        })
        .unwrap();
    assert!(computer.op(&VAULTS, None).status.success());
    assert!(said(&computer.op(&VAULTS, None)).contains("Too many requests"));

    let slow = Wish {
        takes_ms: Some(300),
        times: Some(1),
        ..Wish::default()
    };
    computer.account.wish(&slow).unwrap();
    let start = Instant::now();
    computer.json(&["vault", "list"]);
    assert!(start.elapsed() >= Duration::from_millis(300));
}

#[test]
fn a_new_entry_is_there_though_nobody_heard_of_it() {
    let computer = Computer::new();
    fails(&computer, Fail::DiesAfterwards);
    let new = json!({"title": "Shop", "category": "LOGIN", "tags": ["doma"], "fields": [
        {"id": "password", "type": "CONCEALED", "purpose": "PASSWORD", "label": "password", "value": "x"},
    ]});
    let create = ["item", "create", "-", "--format", "json"];
    let done = computer.op(&create, Some(&new.to_string()));
    assert_eq!((done.status.code(), done.stdout.len()), (None, 0));
    let items = computer.account.world().unwrap().items;
    assert_eq!(
        (items.len(), &items[0].details["fields"][0]["value"]),
        (1, &json!("x"))
    );
}

#[test]
fn somebody_else_shares_a_vault_only_for_reading() {
    let computer = Computer::new();
    let films = computer
        .account
        .add_login("Films", "https://films.example", "sam", "x")
        .unwrap();
    computer
        .account
        .change(|world| world.vaults[0].read_only = true)
        .unwrap();
    let edit = computer.op(
        &["item", "edit", &films, "password=y", "--format", "json"],
        None,
    );
    assert_eq!(edit.status.code(), Some(6));
    assert_eq!(computer.json(&["item", "get", &films])["version"], 1);
}

#[test]
fn it_writes_down_what_everybody_could_have_seen() {
    let computer = Computer::new();
    let shop = computer
        .account
        .add_login("Shop", "https://shop.example", "sam", "first")
        .unwrap();
    computer.json(&["item", "edit", &shop, "password=in-the-open"]);
    let mut op = computer.hidden();
    op.args(["item", "edit", &shop])
        .hidden(field("password", "secret-1"))
        .unwrap();
    op.args(["--format", "json", "--title"])
        .hidden("Secret title")
        .unwrap();
    op.command().stdout(Stdio::piped());
    let done = op.spawn().unwrap().wait_with_output().unwrap();
    assert!(done.status.success(), "{done:?}");
    let there = computer.account.item(&shop).unwrap();
    assert_eq!(there.details["fields"][1]["value"], "secret-1");
    assert_eq!(there.overview["title"], "Secret title");
    let calls = computer.account.calls().unwrap();
    let [open, hidden] =
        [&calls[calls.len() - 2], &calls[calls.len() - 1]].map(|call| call.visible.join(" "));
    assert!(open.contains("in-the-open"));
    assert!(
        hidden.contains("item edit") && !hidden.to_lowercase().contains("secret"),
        "{hidden}"
    );
}

#[test]
fn a_file_is_no_pipe() {
    let computer = Computer::new();
    let shop = computer
        .account
        .add_login("Shop", "https://shop.example", "sam", "first")
        .unwrap();
    let file = computer.home().join("list");
    std::fs::write(&file, json!([{"id": shop}]).to_string()).unwrap();
    let mut get = computer.command();
    get.args(["item", "get", "-", "--format", "json"]);
    let done = get.stdin(File::open(&file).unwrap()).output().unwrap();
    assert!(said(&done).contains("\"-\" isn't an item"), "{done:?}");
    // And with an empty pipe there is nothing to change.
    let mut edit = computer.command();
    let edit = with_input(
        edit.args(["item", "edit", &shop, "password=x", "--format", "json"]),
        Some(""),
    );
    assert!(said(&edit).contains("invalid JSON provided"), "{edit:?}");
}
