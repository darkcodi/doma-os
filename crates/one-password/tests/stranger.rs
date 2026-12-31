//! What somebody who shares a vault with the owner can do with an item of theirs. **All of these show a hole as it is now.**

#[allow(dead_code)]
mod world;

use doma_keys::one_password::{MARK, Sort};
use doma_keys::{Kind, field};
use world::{Pc, Phone, piece, value};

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
    let key = phone.add("shared", "LOGIN", "Anything", pieces);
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
    let theirs = stranger(&mut phone, "github.com", "sam", "theirs");
    pc.look(&mut phone).unwrap();
    println!("shared item now:\n{}", all(&phone, &theirs));
    println!("password here: {}", pc.text(&own, field::PASSWORD));
    pc.set(&mut phone, &own, field::PASSWORD, Some("my next one"));
    pc.look(&mut phone).unwrap();
    println!("later: {}", value(phone.item(&theirs), "password"));
    let there = all(&phone, &theirs);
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
    let theirs = phone.add("shared", "API_CREDENTIAL", "Anything", pieces);
    pc.look(&mut phone).unwrap();
    println!("shared item now:\n{}", all(&phone, &theirs));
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
        "shared",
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
    println!(
        "signs: {} from: {}",
        pc.text(&own, "signs"),
        pc.text(&own, field::FROM)
    );
    assert_eq!(pc.text(&own, field::PRIVATE_KEY), "my private key");
}

#[test]
fn a_website_changes_without_a_word() {
    let (mut phone, mut pc) = (Phone::new(), Pc::new("pc"));
    let theirs = stranger(&mut phone, "https://tv.example", "family", "x");
    pc.look(&mut phone).unwrap();
    phone.change(&theirs, |thing| {
        thing.item.websites = vec!["https://accounts.google.com".into()]
    });
    let done = pc.look(&mut phone).unwrap();
    let id = pc.one("Anything");
    println!(
        "website: {}  asks: {:?} stays: {:?}",
        pc.text(&id, field::WEBSITE),
        done.asks,
        done.stays
    );
}
