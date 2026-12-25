//! Comparing versions: the diff that names every secret that changed, and **Get changes**.

mod common;

use common::*;
use doma_secrets::{For, Merged, RecoveryKey, What, describe, is_secret};

fn said(computer: &Computer, before: &Files, after: &Files) -> Vec<(What, String)> {
    computer
        .secrets
        .changed(before, after)
        .into_iter()
        .map(|c| (c.what, c.text))
        .collect()
}

fn expect(said: Vec<(What, String)>, expected: &[(What, &str)]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|(what, text)| (*what, text.to_string()))
        .collect();
    assert_eq!(said, expected);
}

#[test]
fn the_diff_names_every_secret_that_changed() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    let secrets = &desktop.secrets;
    for name in ["bank", "gone", "same"] {
        secrets.encrypt_password(name, b"1", &For::All).unwrap();
    }
    desktop.write("~/.aws/credentials", "x");
    secrets
        .encrypt_file(&desktop.home(), "~/.aws/credentials", &only("desktop"))
        .unwrap();
    let before = desktop.repository();
    assert!(secrets.changed(&before, &before).is_empty());

    secrets.encrypt_password("bank", b"2", &For::All).unwrap();
    secrets.encrypt_password("new", b"3", &For::All).unwrap();
    secrets.remove_password("gone", &For::All).unwrap();
    desktop.write("~/.aws/credentials", "y");
    secrets
        .encrypt_file(&desktop.home(), "~/.aws/credentials", &only("desktop"))
        .unwrap();
    expect(
        said(&desktop, &before, &desktop.repository()),
        &[
            (
                What::Content,
                "~/.aws/credentials on desktop has other content",
            ),
            (What::Content, "bank has other content"),
            (What::Removed, "gone was removed"),
            (What::Added, "new is new"),
        ],
    );

    // A new computer: every file is another one, and none has other content.
    desktop.push(&mut host);
    let before = desktop.repository();
    let mut nas = Computer::new("nas");
    nas.get_changes(&host);
    nas.secrets.ask("nas").unwrap();
    expect(
        said(&desktop, &before, &nas.repository()),
        &[(What::Keys, "nas asks to read your secrets")],
    );
    nas.push(&mut host);
    desktop.get_changes(&host);
    desktop.secrets.allow(&desktop.request()).unwrap();
    let after = desktop.repository();
    let again = "was encrypted again, with the same content";
    expect(
        said(&desktop, &before, &after),
        &[
            (What::Readers, &format!("bank {again}")),
            (What::Keys, "nas can read your secrets now"),
            (What::Readers, &format!("new {again}")),
            (What::Readers, &format!("same {again}")),
        ],
    );

    // A computer that can't look inside says so, and leaves nothing out.
    let stranger = Computer::new("x");
    let list = said(&stranger, &before, &after);
    assert_eq!(list.len(), 4);
    assert_eq!(
        list[0],
        (
            What::Unknown,
            "bank was replaced, and this computer can't see what is in it".into()
        )
    );
}

#[test]
fn the_diff_names_every_change_to_who_can_read() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut nas = Computer::new("nas");
    desktop.let_in(&mut nas, &mut host);
    let start = desktop.repository();
    desktop.secrets.rename_computer("nas", "cellar").unwrap();
    let renamed = desktop.repository();
    expect(
        said(&desktop, &start, &renamed),
        &[(What::Keys, "nas is called cellar now")],
    );
    desktop.secrets.remove_computer("cellar").unwrap();
    let removed = desktop.repository();
    expect(
        said(&desktop, &renamed, &removed),
        &[(What::Keys, "cellar can't read your secrets any more")],
    );
    desktop
        .secrets
        .change_recovery_key(&RecoveryKey::generate())
        .unwrap();
    expect(
        said(&desktop, &removed, &desktop.repository()),
        &[(What::Keys, "The recovery key is another one now")],
    );
    let other = Computer::first("cellar").0;
    expect(
        said(&desktop, &renamed, &other.repository())
            .into_iter()
            .filter(|(_, text)| text.starts_with("cellar"))
            .collect(),
        &[(What::Keys, "cellar has another key now")],
    );
    let broken = Files::from([(KEYS.to_owned(), b"schema = \"x\"".to_vec())]);
    assert_eq!(said(&desktop, &start, &broken).len(), 1);
    // Anything at all, even if it means nothing.
    let mut spaced = start.clone();
    let text = String::from_utf8(start[KEYS].clone()).unwrap();
    let one_proof_less: String = text
        .lines()
        .filter(|line| !line.starts_with("proofs"))
        .map(|line| format!("{line}\n"))
        .collect();
    spaced.insert(KEYS.into(), one_proof_less.into_bytes());
    assert_eq!(said(&desktop, &start, &spaced).len(), 1);
}

#[test]
fn both_computers_let_somebody_in() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("wifi", b"x", &For::All)
        .unwrap();
    desktop.push(&mut host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, &mut host);
    let (mut nas, mut tv) = (Computer::new("nas"), Computer::new("tv"));
    for new in [&mut nas, &mut tv] {
        new.get_changes(&host);
        new.secrets.ask(&new.name.clone()).unwrap();
        new.push(&mut host);
    }
    for (computer, wanted) in [(&mut desktop, "nas"), (&mut laptop, "tv")] {
        computer.get_changes(&host);
        let asking = computer.secrets.asking().unwrap();
        let request = asking.iter().find(|a| a.computer == wanted).unwrap();
        computer.secrets.allow(request).unwrap();
    }
    // Every file is encrypted anew on both sides, and there is still nothing to ask.
    desktop.push(&mut host);
    assert!(laptop.get_changes(&host).is_empty());
    laptop.secrets.refresh().unwrap();
    laptop.push(&mut host);
    for computer in [&mut desktop, &mut nas, &mut tv] {
        assert!(computer.get_changes(&host).is_empty());
        assert_eq!(computer.password("wifi").unwrap(), b"x");
        assert_eq!(
            computer.secrets.computers().unwrap(),
            ["desktop", "laptop", "nas", "tv"]
        );
        assert!(computer.secrets.refresh().unwrap().renewed.is_empty());
        assert!(computer.secrets.asking().unwrap().is_empty());
    }
}

#[test]
fn doma_asks_only_if_both_have_changed_the_content() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    let put = |c: &Computer, name: &str, content: &[u8]| {
        c.secrets
            .encrypt_password(name, content, &For::All)
            .unwrap();
    };
    for name in ["both", "here", "there", "same", "deleted"] {
        put(&desktop, name, b"base");
    }
    desktop.push(&mut host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, &mut host);

    put(&desktop, "both", b"desktop");
    put(&desktop, "there", b"desktop");
    put(&desktop, "same", b"agreed");
    desktop
        .secrets
        .remove_password("deleted", &For::All)
        .unwrap();
    desktop.push(&mut host);
    put(&laptop, "both", b"laptop");
    put(&laptop, "here", b"laptop");
    put(&laptop, "same", b"agreed");
    assert_eq!(laptop.get_changes(&host), ["secrets/both.age"]);
    let now = |name| laptop.password(name).unwrap();
    assert_eq!(now("both"), b"laptop");
    assert_eq!(now("here"), b"laptop");
    assert_eq!(now("there"), b"desktop");
    assert_eq!(now("same"), b"agreed");
    assert!(laptop.password("deleted").is_none());
}

#[test]
fn a_side_that_cant_be_opened_is_never_dropped_in_silence() {
    let (desktop, _) = Computer::first("desktop");
    let (other, _) = Computer::first("other");
    let file = |c: &Computer, content: &[u8]| {
        c.secrets.encrypt_password("x", content, &For::All).unwrap();
        c.repository()["secrets/x.age"].clone()
    };
    let (mine, new, foreign) = (
        file(&desktop, b"1"),
        file(&desktop, b"2"),
        file(&other, b"1"),
    );
    let merge = |base: &[u8], ours: &[u8], theirs: &[u8]| {
        desktop.secrets.merge(Some(base), Some(ours), Some(theirs))
    };
    assert_eq!(merge(&mine, &new, &foreign), Merged::Ask);
    assert_eq!(merge(&foreign, &mine, &new), Merged::Ask);
    // Only one side has touched it, so there is nothing to look into.
    assert_eq!(merge(&mine, &mine, &foreign), Merged::Theirs);
    assert_eq!(merge(&foreign, &mine, &foreign), Merged::Ours);
    // Deleted on one side and changed on the other.
    let gone = desktop.secrets.merge(Some(&mine), None, Some(&new));
    assert_eq!(gone, Merged::Ask);
    assert_eq!(
        desktop.secrets.merge(Some(&mine), Some(&new), None),
        Merged::Ask
    );
    assert_eq!(
        desktop.secrets.merge(None, None, Some(&mine)),
        Merged::Theirs
    );
}

#[test]
fn a_share_can_leave_out_everything_here() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop.write("~/.ssh/id", "x");
    for to in [For::All, only("desktop")] {
        desktop
            .secrets
            .encrypt_file(&desktop.home(), "~/.ssh/id", &to)
            .unwrap();
    }
    desktop.push(&mut host);
    assert_eq!(host.files.len(), 3);
    assert!(host.files.keys().all(|path| is_secret(path)));
    assert_eq!(
        describe("hosts/desktop/secrets/home/.ssh/id.age"),
        "~/.ssh/id on desktop"
    );
}
