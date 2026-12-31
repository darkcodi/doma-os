//! What somebody who shares a vault with the owner can do with an item of theirs: change that item, and nothing else. **A new trick that
//! somebody finds goes here.**

#[allow(dead_code)]
mod world;

use doma_keys::one_password::{MARK, Sort, Why};
use doma_keys::{Kind, field};
use world::{OWN, Pc, Phone, SECOND, SHARED, piece};

const CODE: &str = "otpauth://totp/GitHub:sam?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";

fn stranger(
    phone: &mut Phone,
    site: &str,
    user: &str,
    password: &str,
) -> doma_keys::one_password::Key {
    let pieces = vec![
        piece("username", Sort::User, user),
        piece("password", Sort::Password, password),
    ];
    let key = phone.add(SHARED, "LOGIN", "Anything", pieces);
    phone.change(&key, |thing| thing.item.websites = vec![site.into()]);
    key
}

fn all(phone: &Phone, key: &doma_keys::one_password::Key) -> String {
    let pieces = phone.item(key).pieces.iter();
    let all = pieces.map(|piece| {
        let value = piece.value.as_ref().map(|value| value.reveal().to_owned());
        format!("{}={}", piece.label, value.unwrap_or_default())
    });
    all.collect::<Vec<_>>().join("\n")
}

#[test]
fn a_look_alike_in_a_shared_vault_gets_the_code_and_the_next_password() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let own = pc.login(&mut phone, "GitHub", "https://github.com", "sam", "mine");
    pc.set(&mut phone, &own, field::CODE, Some(CODE));
    pc.set(&mut phone, &own, field::NOTE, Some("recovery 1234-5678"));
    pc.set(&mut phone, &own, "hidden/PIN", Some("9876"));
    // Also one who knows the password of today.
    let same = stranger(&mut phone, "github.com", "sam", "mine");
    let theirs = stranger(&mut phone, "github.com", "sam", "theirs");
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&own, field::PASSWORD), "mine");
    pc.set(&mut phone, &own, field::PASSWORD, Some("my next one"));
    pc.look(&mut phone).unwrap();
    // It is in the owner's own vault.
    let key = pc.key(&own).unwrap();
    assert_eq!((key.vault(), phone.password(&key)), (OWN, "my next one"));
    let there = all(&phone, &theirs) + &all(&phone, &same);
    assert!(
        !there.contains("JBSWY3DP"),
        "the code went to the shared vault"
    );
    assert!(
        !there.contains("recovery"),
        "the note went to the shared vault"
    );
    assert!(
        !there.contains("my next one"),
        "the password went to the shared vault"
    );
}

#[test]
fn a_mark_pulls_a_token_out() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let own = pc.add(
        &mut phone,
        &Kind::Token,
        &[
            (field::TITLE, "crates.io"),
            (field::TOKEN, "cio-secret"),
            (field::FROM, "cargo:crates-io"),
        ],
    );
    let pieces = vec![piece(MARK, Sort::Text, own.as_str())];
    let theirs = phone.add(SHARED, "API_CREDENTIAL", "Anything", pieces);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.key(&own), None);
    assert!(
        !all(&phone, &theirs).contains("cio-secret"),
        "the token went to the shared vault"
    );
}

#[test]
fn an_ssh_key_is_swapped() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let public = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
    let own = pc.add(
        &mut phone,
        &Kind::SshKey,
        &[
            (field::TITLE, "PC"),
            (field::PUBLIC_KEY, public),
            (field::PRIVATE_KEY, "my private key"),
            ("signs", "yes"),
            (
                field::FROM,
                "ssh:SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU",
            ),
        ],
    );
    let theirs = phone.add(
        SHARED,
        "SSH_KEY",
        "PC",
        vec![
            piece("private_key", Sort::PrivateKey, "nothing"),
            piece("public_key", Sort::PublicKey, public),
        ],
    );
    pc.look(&mut phone).unwrap();
    phone.change(&theirs, |thing| {
        thing.item.pieces[0] = piece("private_key", Sort::PrivateKey, "their private key");
        thing.item.pieces[1] = piece(
            "public_key",
            Sort::PublicKey,
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        );
    });
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&own, field::PRIVATE_KEY), "my private key");
    assert_eq!(pc.text(&own, field::PUBLIC_KEY), public);
    // Theirs has the number of its item and not that of the key, or both would become one in the vault.
    let other = pc.called("PC").into_iter().find(|id| *id != own).unwrap();
    assert_eq!(pc.text(&other, field::FROM), theirs.origin());
    assert_eq!(pc.text(&other, "shared"), SHARED);
}

/// Somebody waits until the owner deletes or moves their own login, and has one that looks like it.
#[test]
fn a_look_alike_never_takes_over_from_one_that_is_gone() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    phone.login("Other", "https://other.example", "sam", "x");
    let key = phone.login("Anything", "github.com", "sam", "mine");
    pc.look(&mut phone).unwrap();
    let own = pc.one("Anything");
    let theirs = stranger(&mut phone, "github.com", "sam", "mine");
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    let new = pc.one("Anything");
    assert_ne!(new, own);
    assert_eq!(pc.key(&new), Some(theirs));
    assert!(pc.earlier(&new, field::PASSWORD).is_empty());
}

/// The same, and the owner has a new password that isn't there yet. The one that looks alike knows the old one, and never gets the next.
#[test]
fn a_look_alike_never_gets_the_next_password_of_one_that_is_gone() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    phone.login("Other", "https://other.example", "sam", "x");
    let key = phone.login("Mine", "github.com", "sam", "mine");
    let theirs = stranger(&mut phone, "github.com", "sam", "mine");
    pc.look(&mut phone).unwrap();
    let own = pc.one("Mine");
    pc.set(&mut phone, &own, field::PASSWORD, Some("my next one"));
    phone.delete(&key, true);
    pc.look(&mut phone).unwrap();
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.password(&theirs), "mine");
    let new = pc.key(&pc.one("Mine")).unwrap();
    assert_eq!((new.vault(), phone.password(&new)), (OWN, "my next one"));
}

/// The login of the family. A new password is for all of them, and a code that the owner puts in may be only for this computer.
#[test]
fn what_is_only_here_stays_out_of_a_shared_vault() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let key = stranger(&mut phone, "https://tv.example", "family", "x");
    pc.look(&mut phone).unwrap();
    let id = pc.one("Anything");
    assert_eq!(pc.text(&id, "shared"), SHARED);
    pc.set(&mut phone, &id, field::PASSWORD, Some("y"));
    pc.set(&mut phone, &id, field::CODE, Some(CODE));
    let done = pc.look(&mut phone).unwrap();
    assert_eq!(phone.password(&key), "y");
    assert!(!all(&phone, &key).contains("JBSWY3DP"));
    assert_eq!(done.stays[0].why, Why::Shared(field::CODE.into()));

    // The owner takes it into a vault of their own. It is the same entry, and everything of it goes there.
    let new = phone.move_to(&key, SECOND);
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.key(&pc.one("Anything")), Some(new.clone()));
    assert_eq!(pc.one("Anything"), id);
    assert_eq!(pc.text(&id, "shared"), "");
    assert!(all(&phone, &new).contains("JBSWY3DP"));
}

/// The owner gives a login to the family. The item there gets an entry of its own, and what is only in Doma stays with the one from before.
#[test]
fn what_moves_into_a_shared_vault_leaves_the_rest_behind() {
    for has_passkey in [false, true] {
        let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
        phone.login("Other", "https://other.example", "sam", "x");
        let key = phone.login("TV", "https://tv.example", "sam", "x");
        pc.look(&mut phone).unwrap();
        let own = pc.one("TV");
        if has_passkey {
            pc.set(&mut phone, &own, "passkey/x", Some("made here"));
        }
        let new = phone.move_to(&key, SHARED);
        let done = pc.look(&mut phone).unwrap();
        let there = pc.called("TV");
        assert_eq!(there.len(), 1 + usize::from(has_passkey));
        assert_eq!(there.contains(&own), has_passkey);
        assert!(there.iter().any(|id| pc.key(id) == Some(new.clone())));
        let why = done.stays.into_iter().map(|stay| stay.why);
        assert_eq!(
            why.collect::<Vec<_>>(),
            vec![Why::OnlyHere; usize::from(has_passkey)]
        );
    }
}

/// `op` or the app doesn't say it for any vault. Then every one counts as shared, and what stands in the entries stays.
#[test]
fn a_vault_of_which_nobody_knows_anything_is_a_shared_one() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let key = stranger(&mut phone, "https://tv.example", "family", "x");
    pc.look(&mut phone).unwrap();
    let id = pc.one("Anything");
    phone.own.clear();
    phone.set(&key, "password", "y");
    let own = pc.login(&mut phone, "Mine", "https://mine.example", "sam", "mine");
    let mine = phone.login("Mine", "https://mine.example", "sam", "mine");
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&id, "shared"), SHARED);
    assert_eq!(pc.called("Mine").len(), 2);
    assert_ne!(pc.key(&own), Some(mine));

    // What came meanwhile gets its mark as soon as somebody knows it, though nothing has happened to the item.
    let radio = phone.add(SHARED, "LOGIN", "Radio", Vec::new());
    pc.look(&mut phone).unwrap();
    let radio = pc
        .entries
        .keys()
        .find(|id| pc.key(id) == Some(radio.clone()));
    let radio = radio.unwrap().clone();
    assert_eq!(pc.text(&radio, "shared"), "");
    phone.own = vec![OWN.into(), SECOND.into()];
    pc.look(&mut phone).unwrap();
    assert_eq!(pc.text(&radio, "shared"), SHARED);
    let requests = phone.requests;
    pc.look(&mut phone).unwrap();
    assert_eq!(phone.requests, requests + 1);
}
