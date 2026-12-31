//! Tries the real `op` as far as that goes without an account.
//!
//! ```text
//! try_op fetch FOLDER ADDRESS HASH           gets it from 1Password as doma-keys-1password does
//! try_op ask FOLDER PROGRAM [CERTIFICATE]    a sign-in of somebody who doesn't exist, with a password of two lines: it ends as soon as
//!                                            op asks for it. Only in a sandbox without a network
//! try_op look FOLDER PROGRAM CERTIFICATE USER WORD    everything after a sign-in, at a made-up server that has made a session
//! try_op line SOCKET SECONDS                  in place of the service, at the real unit without a network: the same nobody, and then
//!                                             it stays for a while
//! ```

use doma_keys::one_password::{At, Draft, Got, Key, Piece, Put, SignIn, Sort, Write};
use doma_keys::{Id, Secret};
use doma_keys_1password::program::Wanted;
use doma_keys_1password::{Op, Program};
use doma_one_password::{Account, Helps, Line, There};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(30);

fn op(folder: &str, program: &str, certificate: &str) -> Op<'static> {
    let op = Op::new(Program::Here(program.into()), folder.into(), None);
    op.with("SSL_CERT_FILE", certificate, LONG)
}

struct Says;

impl Helps for Says {
    fn sign_in(&mut self) -> Option<SignIn> {
        None
    }

    fn signed_in(&mut self, account: &str, _: Secret) {
        println!("signed in at {account}");
    }

    fn fetches(&mut self, done: u64, all: u64) {
        println!("fetches {done} of {all}");
    }
}

fn nobody(password: &str) -> SignIn {
    SignIn {
        address: "my.1password.com".into(),
        email: "sam@example.invalid".into(),
        secret_key: Secret::new("A3-HUNTER-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA"),
        password: Secret::new(password),
        ..SignIn::default()
    }
}

fn look(mut op: Op<'_>) {
    let list = op.list();
    println!("{list:?}");
    let keys: Vec<Key> = list.map_or(Vec::new(), |list| {
        list.lines.into_iter().map(|line| line.key).collect()
    });
    for got in op.get(&keys).into_iter().flatten() {
        match got {
            Got::Item(item) => {
                println!(
                    "{} {} {}, {:?}",
                    item.category, item.title, item.version, item.websites
                );
                for piece in &item.pieces {
                    let value = piece.value.as_ref().map(Secret::reveal);
                    println!("    {} {:?} {:?}", piece.id, piece.sort, value);
                }
            }
            got => println!("{got:?}"),
        }
    }
    let piece = |label: &str, sort, value: &str| Piece {
        id: String::new(),
        section: String::new(),
        label: label.into(),
        sort,
        value: Some(Secret::new(value)),
    };
    let new = Write::New {
        mark: Id::parse("0123456789abcdef0123456789abcdef").expect("it is one"),
        item: Draft {
            title: "From Doma".into(),
            websites: vec!["https://a.example".into(), "https://b.example".into()],
            tags: vec!["one".into()],
            pieces: vec![
                piece("user", Sort::User, "sam"),
                piece("password", Sort::Password, "s3cret"),
                piece(
                    "one-time password",
                    Sort::Code,
                    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP",
                ),
                piece("Card/PIN", Sort::Hidden, "1234"),
                piece("Card/until", Sort::Month, "12/2029"),
                piece("born", Sort::Day, "2027-01-02"),
            ],
        },
    };
    let made = op.write(&new);
    println!("{made:#?}");
    let Ok(made) = made else { return };
    let put = |at, sort, value: &str| Put {
        at,
        sort,
        value: Some(Secret::new(value)).filter(|value| !value.is_empty()),
    };
    let own = |label: &str| {
        let piece = made.pieces.iter().find(|piece| piece.label == label);
        At::Piece(piece.map(|piece| piece.id.clone()).unwrap_or_default())
    };
    let change = Write::Change {
        key: made.key.clone(),
        fields: vec![
            put(At::Title, Sort::Text, "Changed"),
            put(At::Tags, Sort::Text, "one\ntwo"),
            put(At::Website, Sort::Text, "https://c.example"),
            put(At::Piece("password".into()), Sort::Password, "a=b.c"),
            put(own("until"), Sort::Month, "01/2031"),
            put(own("born"), Sort::Day, ""),
            put(At::New("Card/Name.1".into()), Sort::Text, "Sam"),
        ],
    };
    println!("{:#?}", op.write(&change));
    let archive = Write::Archive {
        key: made.key.clone(),
    };
    let done = op
        .write(&archive)
        .map(|item| (item.version, item.is_archived));
    println!("{done:?}, {:?}", op.check(&[made.key]));
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words[..] {
        ["fetch", folder, address, hash] => {
            let program = Program::Fetched {
                folder: folder.into(),
                wanted: Wanted {
                    address: address.into(),
                    hash: hash.into(),
                },
            };
            for _ in 0..2 {
                let begun = Instant::now();
                let got = program.get(None, &mut |_, _| {});
                println!("{got:?} after {} ms", begun.elapsed().as_millis());
            }
        }
        ["ask", folder, program, ref certificate @ ..] => {
            let certificate = certificate
                .first()
                .unwrap_or(&"/etc/ssl/certs/ca-bundle.crt");
            let nobody = SignIn {
                secret_key: Secret::new("A3-AAAAAA-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA"),
                ..nobody("a\nb")
            };
            let mut op = op(folder, program, certificate);
            println!("{:?}", op.sign_in(nobody, &mut |_| {}));
        }
        ["line", socket, seconds] => {
            let stream = UnixStream::connect(socket).expect("the socket is there");
            let mut says = Says;
            let mut line = Line::new(stream, &mut says);
            println!("said: {:?}", line.sign_in(nobody("hunter2")));
            let seconds = seconds.parse().expect("a number");
            std::thread::sleep(Duration::from_secs(seconds));
        }
        ["look", folder, program, certificate, user, word] => {
            look(op(folder, program, certificate).with_session(user, Secret::new(word)));
        }
        _ => eprintln!("See the beginning of this file."),
    }
}
