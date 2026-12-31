//! Somebody else can write to the repository. docs/SECURITY.md, "What could go wrong".

mod common;

use common::*;
use doma_secrets::{Access, Error, For, Reason, Replace, What};
use std::os::unix::fs::symlink;
use toml::{Table, Value};

/// An attacker with a computer and a repository of their own, in which everything is signed by themselves.
fn evil(name: &str) -> Computer {
    Computer::first(name).0
}

fn table(files: &Files) -> Table {
    String::from_utf8(files[KEYS].clone())
        .unwrap()
        .parse()
        .unwrap()
}

/// Puts an entry of the attacker's list into the list of a computer.
fn plant(victim: &Computer, attacker: &Computer, section: &str, name: &str) {
    let theirs = table(&attacker.repository());
    let entry = if section == "recovery" {
        theirs["recovery"].clone()
    } else {
        let list = theirs["computers"].as_table().unwrap();
        list.values().next().unwrap().clone()
    };
    let mut keys = table(&victim.repository());
    if section == "recovery" {
        keys.insert(section.into(), entry);
    } else {
        let mut entry = entry;
        if section == "asking" {
            entry.as_table_mut().unwrap().remove("proofs");
        }
        keys.entry(section)
            .or_insert(Value::Table(Table::new()))
            .as_table_mut()
            .unwrap()
            .insert(name.into(), entry);
    }
    victim.put(KEYS, toml::to_string(&keys).unwrap().as_bytes());
}

fn can_open(computer: &Computer, files: &Files, path: &str) -> bool {
    computer.secrets.decrypt(path, &files[path]).is_ok()
}

/// Two computers that trust each other.
fn two(host: &mut Host) -> (Computer, Computer) {
    let (mut desktop, _) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("bank", b"first", &For::All)
        .unwrap();
    desktop.push(host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, host);
    (desktop, laptop)
}

#[test]
fn a_swapped_public_key_gets_nothing() {
    let mut host = Host::default();
    let (desktop, laptop) = two(&mut host);
    let attacker = evil("laptop");
    plant(&desktop, &attacker, "computers", "laptop");

    // Every way in which something is encrypted.
    let secrets = &desktop.secrets;
    secrets
        .encrypt_password("bank", b"second", &For::All)
        .unwrap();
    secrets
        .encrypt_password("vpn", b"x", &only("laptop"))
        .unwrap();
    assert!(secrets.refresh().unwrap().renewed.is_empty());
    let files = desktop.repository();
    for path in ["secrets/bank.age", "hosts/laptop/secrets/vpn.age"] {
        assert!(!can_open(&attacker, &files, path), "{path}");
        assert!(can_open(&laptop, &files, path), "the right one goes on");
    }

    // The owner is told, and the attacker's code isn't the one on the laptop.
    let request = desktop.request();
    assert_eq!(
        (request.computer.as_str(), request.reason),
        ("laptop", Reason::KeyChanged)
    );
    secrets.decline(&request).unwrap();
    assert!(secrets.asking().unwrap().is_empty());
    assert_eq!(secrets.computers().unwrap(), ["desktop", "laptop"]);
    let list = String::from_utf8(desktop.repository()[KEYS].clone()).unwrap();
    assert!(!list.contains(&request.public_key), "taken off the list");
    laptop.set_repository(&desktop.repository());
    assert!(matches!(
        laptop.secrets.access().unwrap(),
        Access::Allowed { .. }
    ));
}

#[test]
fn a_key_that_is_swapped_in_a_request_shows_another_code() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("bank", b"x", &For::All)
        .unwrap();
    desktop.push(&mut host);
    let mut nas = Computer::new("nas");
    nas.get_changes(&host);
    let on_the_nas = nas.secrets.ask("nas").unwrap().code;
    nas.push(&mut host);
    desktop.get_changes(&host);
    let seen = desktop.request();
    assert_eq!(seen.code, on_the_nas);

    // Swapped before the owner looks: another code. Swapped after the owner has compared: nothing happens.
    let attacker = evil("nas");
    plant(&desktop, &attacker, "asking", "nas");
    assert_ne!(desktop.request().code, on_the_nas);
    let error = desktop.secrets.allow(&seen).unwrap_err();
    assert!(matches!(error, Error::KeyChanged(_)), "{error}");
    assert!(!can_open(
        &attacker,
        &desktop.repository(),
        "secrets/bank.age"
    ));
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop"]);

    // A code that doesn't belong to the key is refused, wherever it comes from.
    let mut wrong = desktop.request();
    wrong.code = on_the_nas;
    assert!(desktop.secrets.allow(&wrong).is_err());
}

#[test]
fn a_computer_that_somebody_adds_to_the_list_gets_nothing() {
    let mut host = Host::default();
    let (desktop, laptop) = two(&mut host);
    let attacker = evil("printer");
    for computer in [&desktop, &laptop] {
        plant(computer, &attacker, "computers", "printer");
        assert_eq!(computer.request().reason, Reason::NobodyVouches);
        computer
            .secrets
            .encrypt_password("bank", b"second", &For::All)
            .unwrap();
        assert!(computer.secrets.unfinished().unwrap().is_empty());
        assert!(!can_open(
            &attacker,
            &computer.repository(),
            "secrets/bank.age"
        ));
        let error = computer
            .secrets
            .encrypt_password("x", b"x", &only("printer"))
            .unwrap_err();
        assert!(matches!(error, Error::NoKey(_)));
    }
}

#[test]
fn a_new_computer_doesnt_trust_what_its_sponsor_doesnt() {
    let mut host = Host::default();
    let (mut desktop, _laptop) = two(&mut host);
    let attacker = evil("printer");
    plant(&desktop, &attacker, "computers", "printer");
    desktop.push(&mut host);
    let mut nas = Computer::new("nas");
    nas.get_changes(&host);
    nas.secrets.ask("nas").unwrap();
    nas.push(&mut host);
    desktop.get_changes(&host);
    let asking = desktop.secrets.asking().unwrap();
    let request = asking.iter().find(|a| a.computer == "nas").unwrap();
    desktop.secrets.allow(request).unwrap();
    desktop.push(&mut host);
    nas.get_changes(&host);
    assert_eq!(
        nas.secrets.computers().unwrap(),
        ["desktop", "laptop", "nas"]
    );
    assert_eq!(nas.request().computer, "printer");
}

#[test]
fn a_swapped_recovery_key_gets_nothing_and_the_right_one_comes_back() {
    let mut host = Host::default();
    let (mut desktop, recovery) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("bank", b"first", &For::All)
        .unwrap();
    let (attacker, evil_key) = Computer::first("x");
    let id = desktop
        .secrets
        .notices_and_recovery_id()
        .unwrap()
        .1
        .unwrap();
    plant(&desktop, &attacker, "recovery", "");
    let (notices, trusted) = desktop.secrets.notices_and_recovery_id().unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(trusted.unwrap(), id);
    desktop.push(&mut host);

    // Whoever starts from this repository with the right words is told what is wrong, and not that the words are.
    let mut new = Computer::new("new");
    new.get_changes(&host);
    let error = new.secrets.recover("new", &recovery).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("secrets/keys.toml names another one"),
        "{error}"
    );

    desktop
        .secrets
        .encrypt_password("bank", b"second", &For::All)
        .unwrap();
    desktop.secrets.refresh().unwrap();
    assert!(desktop.secrets.notices().unwrap().is_empty());
    desktop.push(&mut host);
    let mut thief = Computer::new("thief");
    thief.get_changes(&host);
    assert!(matches!(
        thief.secrets.recover("thief", &evil_key),
        Err(Error::WrongRecoveryKey)
    ));
    new.get_changes(&host);
    new.secrets.recover("new", &recovery).unwrap();
    assert_eq!(new.password("bank").unwrap(), b"second");
}

#[test]
fn a_replaced_file_is_named_in_the_diff() {
    let mut host = Host::default();
    let (desktop, _laptop) = two(&mut host);
    let before = desktop.repository();

    // The public keys are in the repository, so anybody can encrypt something for all of them.
    let keys = table(&before);
    let recipients: Vec<age::pq::Recipient> = keys["computers"]
        .as_table()
        .unwrap()
        .values()
        .map(|e| e["key"].as_str().unwrap().parse().unwrap())
        .collect();
    let mut forged = Vec::new();
    let recipients = recipients.iter().map(|r| r as &dyn age::Recipient);
    let mut writer = age::Encryptor::with_recipients(recipients)
        .unwrap()
        .wrap_output(&mut forged)
        .unwrap();
    std::io::Write::write_all(&mut writer, b"password of the attacker").unwrap();
    writer.finish().unwrap();
    desktop.put("secrets/bank.age", &forged);
    // And something nobody can open.
    desktop.put("secrets/other.age", b"nonsense");

    let changed = desktop.secrets.changed(&before, &desktop.repository());
    let said: Vec<_> = changed.iter().map(|c| (c.what, c.text.as_str())).collect();
    assert_eq!(
        said,
        [
            (What::Content, "bank has other content"),
            (What::Added, "other is new")
        ]
    );
}

#[test]
fn links_in_the_repository_lead_nowhere() {
    let mut host = Host::default();
    let (desktop, _laptop) = two(&mut host);
    let outside = tempfile::tempdir().unwrap();
    let encrypted = desktop.repository()["secrets/bank.age"].clone();
    std::fs::write(outside.path().join("x.age"), &encrypted).unwrap();
    let state = files(outside.path());
    let repo = desktop.repo();
    symlink(outside.path(), repo.join("secrets/home")).unwrap();
    symlink(
        outside.path().join("x.age"),
        repo.join("secrets/linked.age"),
    )
    .unwrap();
    std::fs::create_dir_all(repo.join("hosts")).unwrap();
    symlink(outside.path(), repo.join("hosts/nas")).unwrap();
    symlink("/dev/zero", repo.join("secrets/endless.age")).unwrap();

    let secrets = &desktop.secrets;
    let names: Vec<_> = secrets
        .list()
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["bank"]);
    desktop.write("~/x", "content");
    let error = secrets
        .encrypt_file(&desktop.home(), "~/x", &For::All)
        .unwrap_err();
    assert!(error.to_string().contains("symbolic link"), "{error}");
    assert!(secrets.remove_file("~/x", &For::All).is_err());
    secrets.refresh().unwrap();
    assert_eq!(files(outside.path()), state);
}

#[test]
fn nothing_is_written_through_a_link_in_the_home_folder() {
    let mut host = Host::default();
    let (desktop, laptop) = two(&mut host);
    desktop.write("~/.config/app/key", "secret");
    desktop
        .secrets
        .encrypt_file(&desktop.home(), "~/.config/app/key", &For::All)
        .unwrap();
    laptop.set_repository(&desktop.repository());
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), laptop.home().join(".config")).unwrap();
    for replace in [Replace::Never, Replace::Always] {
        let error = laptop
            .secrets
            .open_file(&laptop.home(), "~/.config/app/key", replace)
            .unwrap_err();
        assert!(error.to_string().contains("symbolic link"), "{error}");
    }
    assert!(files(outside.path()).is_empty());
}

#[test]
fn paths_that_leave_the_home_folder_are_refused() {
    let (computer, _) = Computer::first("desktop");
    for path in ["~/../x", "/etc/passwd", "~/a/../../x", "x", "~/", "~//x"] {
        let secrets = &computer.secrets;
        assert!(
            secrets
                .encrypt_file(&computer.home(), path, &For::All)
                .is_err()
        );
        assert!(
            secrets
                .open_file(&computer.home(), path, Replace::Always)
                .is_err()
        );
        assert!(secrets.remove_file(path, &For::All).is_err());
        assert!(secrets.read_file(path).is_err());
    }
    for name in ["../x", "a/b", "$(reboot)", "", "a\nb", "-rf"] {
        let secrets = &computer.secrets;
        assert!(secrets.encrypt_password(name, b"x", &For::All).is_err());
        assert!(secrets.remove_password(name, &For::All).is_err());
        assert!(
            secrets
                .encrypt_password("a", b"x", &For::Computer(name.into()))
                .is_err()
        );
    }
}

#[test]
fn one_damaged_file_doesnt_stop_the_others() {
    let mut host = Host::default();
    let (desktop, _laptop) = two(&mut host);
    let secrets = &desktop.secrets;
    secrets.encrypt_password("wifi", b"y", &For::All).unwrap();
    let half = desktop.repository()["secrets/bank.age"].clone();
    desktop.put("secrets/bank.age", &half[..half.len() - 5]);
    desktop.put("secrets/junk.age", b"");
    // The end of a file is only looked at when somebody opens it.
    let renewed = secrets.remove_computer("laptop").unwrap();
    assert_eq!(renewed.renewed, ["secrets/wifi.age"]);
    assert_eq!(renewed.damaged, ["secrets/bank.age", "secrets/junk.age"]);
    assert_eq!(
        secrets.read_password("bank").unwrap_err().to_string(),
        "bank is damaged and can't be opened. Bring back an earlier version of it."
    );
    assert_eq!(desktop.password("wifi").unwrap(), b"y");
    assert_eq!(
        desktop.repository()["secrets/bank.age"],
        half[..half.len() - 5],
        "left as it was, for whoever wants to repair it"
    );
}

#[test]
fn a_list_that_cant_be_read_is_never_overwritten() {
    let mut host = Host::default();
    let (desktop, _laptop) = two(&mut host);
    for list in [
        "schema = 2\n[something.new]\nx = 1\n",
        "schema = 1\n[computers.x]\nkey = 5\n",
        "<<<<<<< ours\nschema = 1\n",
        "",
    ] {
        desktop.put(KEYS, list.as_bytes());
        let files = desktop.repository();
        let secrets = &desktop.secrets;
        assert!(secrets.encrypt_password("a", b"x", &For::All).is_err());
        assert!(secrets.refresh().is_err());
        assert!(secrets.remove_computer("laptop").is_err());
        assert_eq!(desktop.repository(), files);
    }
}

#[test]
fn being_locked_out_by_mistake_can_be_undone() {
    let mut host = Host::default();
    let (desktop, laptop) = two(&mut host);
    let before = desktop.repository();
    laptop.secrets.remove_computer("desktop").unwrap();
    desktop.set_repository(&laptop.repository());
    assert_eq!(desktop.secrets.access().unwrap(), Access::Removed);
    assert!(desktop.password("bank").is_none());

    // Somebody goes back to the commit before. The computer doesn't hold it against itself.
    desktop.set_repository(&before);
    assert_eq!(desktop.password("bank").unwrap(), b"first");
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop", "laptop"]);
}

#[test]
fn a_computer_that_forgot_whom_to_trust_trusts_nobody() {
    let mut host = Host::default();
    let (mut desktop, recovery) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("bank", b"first", &For::All)
        .unwrap();
    desktop.push(&mut host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, &mut host);

    let memory = desktop.key().with_file_name("key.trusted");
    let content = std::fs::read(&memory).unwrap();
    for damaged in ["garbage = [", ""] {
        std::fs::write(&memory, damaged).unwrap();
        let error = desktop.secrets.access().unwrap_err().to_string();
        assert!(error.contains("Move it away, and then type in"), "{error}");
    }

    // Somebody else lets the desktop in, in a list of their own.
    let printer = evil("printer");
    plant(&printer, &desktop, "asking", "desktop");
    printer.secrets.allow(&printer.request()).unwrap();
    let hostile = printer.repository()[KEYS].clone();

    // The owner does as told.
    std::fs::remove_file(&memory).unwrap();
    let good = desktop.repository();
    desktop.put(KEYS, &hostile);
    assert_eq!(desktop.secrets.access().unwrap(), Access::Removed);
    assert!(desktop.secrets.computers().unwrap().is_empty());
    assert!(desktop.secrets.refresh().is_err());
    let notices = desktop.secrets.notices().unwrap();
    assert!(notices[0].contains("key.trusted is missing"), "{notices:?}");
    assert!(!can_open(
        &printer,
        &desktop.repository(),
        "secrets/bank.age"
    ));

    // The way back with the recovery key. It has nothing to do with the attacker's list.
    let error = desktop.secrets.recover("desktop", &recovery).unwrap_err();
    assert!(error.to_string().contains("names another one"), "{error}");
    desktop.set_repository(&good);
    desktop.secrets.recover("desktop", &recovery).unwrap();
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop", "laptop"]);
    assert_eq!(desktop.password("bank").unwrap(), b"first");
    assert!(desktop.secrets.notices().unwrap().is_empty());
    assert_ne!(std::fs::read(&memory).unwrap(), b"");
    assert!(content.starts_with(b"# The computers"));

    // And the one through another computer.
    std::fs::remove_file(&memory).unwrap();
    let old_key = std::fs::read(desktop.key()).unwrap();
    let code = desktop.secrets.ask("desktop").unwrap().code;
    assert_ne!(std::fs::read(desktop.key()).unwrap(), old_key);
    desktop.push(&mut host);
    laptop.get_changes(&host);
    let request = laptop.request();
    assert_eq!((&request.code, request.reason), (&code, Reason::SameName));
    laptop.secrets.allow(&request).unwrap();
    laptop.push(&mut host);
    desktop.get_changes(&host);
    assert_eq!(desktop.password("bank").unwrap(), b"first");
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop", "laptop"]);
}

/// Whatever is on the list as removed stays in the memory of a computer for good. Everybody with the repository can write there, so with a new
/// list each day that memory would grow until nobody can read it any more, also after an earlier list is back.
#[test]
fn nobody_with_the_repository_can_fill_what_a_computer_remembers() {
    let mut host = Host::default();
    let (mut desktop, laptop) = two(&mut host);
    let good = desktop.repository();
    let mut nas = Computer::new("nas");
    desktop.let_in(&mut nas, &mut host);
    let with_nas = desktop.repository();
    for round in 0..8 {
        let mut keys = table(&with_nas);
        let junk = (0..4_500).map(|at| format!("{:032x}", round * 10_000 + at).into());
        keys.insert("removed".into(), Value::Array(junk.collect()));
        desktop.put(KEYS, toml::to_string(&keys).unwrap().as_bytes());
        assert_eq!(desktop.password("bank").unwrap(), b"first");
    }
    // A key that this computer knew is remembered all the same.
    desktop.set_repository(&with_nas);
    laptop.set_repository(&with_nas);
    laptop.secrets.remove_computer("nas").unwrap();
    desktop.set_repository(&laptop.repository());
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop", "laptop"]);
    desktop.set_repository(&with_nas);
    desktop.restart();
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop", "laptop"]);
    assert_eq!(desktop.password("bank").unwrap(), b"first");

    desktop.set_repository(&good);
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop", "laptop"]);
}

/// Each signature is compared with each name that a computer had, and with each key. A list below a megabyte could keep the profile service busy for
/// hours.
#[test]
fn a_list_with_far_too_many_signatures_doesnt_take_long() {
    let mut host = Host::default();
    let (desktop, _laptop) = two(&mut host);
    let good = desktop.repository();
    let mut keys = table(&good);
    let entry = keys["computers"]["laptop"].as_table_mut().unwrap();
    let signature = entry["proofs"][0].as_str().unwrap()[..64].to_owned();
    let proofs = (0..4_000).map(|at| format!("{signature}{at:060x}0000").into());
    entry.insert("proofs".into(), Value::Array(proofs.collect()));
    let names = (0..4_000).map(|at| format!("n{at}").into());
    entry.insert("formerly".into(), Value::Array(names.collect()));
    // Not the key that this computer knows, or it wouldn't have to look at any signature.
    let other = evil("laptop").repository();
    entry.insert(
        "key".into(),
        table(&other)["computers"]["laptop"]["key"].clone(),
    );
    let list = toml::to_string(&keys).unwrap();
    assert!(list.len() < 1 << 20);
    desktop.put(KEYS, list.as_bytes());

    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send((desktop.secrets.access(), desktop));
    });
    let answer = answer.recv_timeout(std::time::Duration::from_secs(30));
    let (access, desktop) = answer.expect("it is still looking at the signatures");
    let error = access.unwrap_err().to_string();
    assert!(error.contains("far too much"), "{error}");
    assert_eq!(desktop.repository()[KEYS], list.as_bytes());
    desktop.set_repository(&good);
    assert_eq!(desktop.password("bank").unwrap(), b"first");
}

/// Somebody with the repository can write as many questions as they like. A computer that comes back under its old name still shows up among them.
#[test]
fn false_questions_dont_hide_a_computer_that_was_installed_again() {
    let mut host = Host::default();
    let (mut desktop, _laptop) = two(&mut host);
    let mut again = Computer::new("laptop");
    again.get_changes(&host);
    let code = again.secrets.ask("laptop").unwrap().code;
    again.push(&mut host);
    desktop.get_changes(&host);
    for at in 0..12 {
        plant(&desktop, &evil("x"), "asking", &format!("a{at}"));
    }
    let shown = desktop.secrets.asking().unwrap();
    assert_eq!(shown.len(), 8);
    assert_eq!((&*shown[0].computer, &shown[0].code), ("laptop", &code));
    // Whoever asks for one by its name gets it, whatever else is there.
    let last = desktop.secrets.asking_as("a9").unwrap();
    assert_eq!((last.len(), &*last[0].computer), (1, "a9"));
    let notices = desktop.secrets.notices().unwrap();
    assert!(notices[0].contains("13 computers"), "{notices:?}");
}

/// One line about them, and not thousands.
#[test]
fn entries_that_cant_be_read_are_one_notice() {
    let mut host = Host::default();
    let (desktop, _laptop) = two(&mut host);
    let mut list = String::from_utf8(desktop.repository()[KEYS].clone()).unwrap();
    for at in 0..50 {
        list += &format!("\n[asking.n{at}]\nkey = \"x\"\nsigner = \"y\"\n");
    }
    desktop.put(KEYS, list.as_bytes());
    let notices = desktop.secrets.notices().unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("49 more"), "{notices:?}");
}

/// Whatever somebody takes off the list or calls removed, an earlier version of it opens everything again.
#[test]
fn a_list_that_somebody_has_cut_down_loses_nothing() {
    let mut host = Host::default();
    let (desktop, laptop) = two(&mut host);
    let good = desktop.repository();
    for (cut, removed) in [
        ("computers", vec![]),
        ("recovery", vec![]),
        ("asking", vec!["desktop", "laptop"]),
        ("asking", vec!["laptop"]),
    ] {
        let mut keys = table(&good);
        keys.remove(cut);
        let removed = removed.into_iter().map(|name| fingerprint(&good, name));
        keys.insert("removed".into(), Value::Array(removed.collect()));
        let list = toml::to_string(&keys).unwrap();
        for one in [&desktop, &laptop] {
            one.put(KEYS, list.as_bytes());
            let _ = one.secrets.refresh();
            one.set_repository(&good);
            assert_eq!(one.password("bank").unwrap(), b"first", "{cut}");
        }
    }
    // Whether the owner or somebody else has removed the laptop, the list doesn't say. So they are asked once more.
    let request = desktop.request();
    assert_eq!(
        (&*request.computer, request.reason),
        ("laptop", Reason::RemovedBefore)
    );
    desktop.secrets.allow(&request).unwrap();
    let secrets = &desktop.secrets;
    secrets.encrypt_password("bank", b"new", &For::All).unwrap();
    laptop.set_repository(&desktop.repository());
    assert_eq!(laptop.password("bank").unwrap(), b"new");
}

/// As the list writes it, taken from what removing a computer does.
fn fingerprint(files: &Files, name: &str) -> Value {
    let entry = table(files)["computers"][name].clone();
    let other = Computer::first("other").0;
    let mut keys = table(&other.repository());
    let list = keys["computers"].as_table_mut().unwrap();
    list.insert(name.into(), entry);
    other.put(KEYS, toml::to_string(&keys).unwrap().as_bytes());
    other.secrets.remove_computer(name).unwrap();
    table(&other.repository())["removed"][0].clone()
}
