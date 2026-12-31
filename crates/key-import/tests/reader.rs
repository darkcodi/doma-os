//! The program that reads a file, with usual and with hostile ones. This test program is its own reader, with the same rights as the real one,
//! which is in `apps/keys` and has only one line.

use doma_key_import::reader::{read, testing};
use doma_key_import::{Import, Question, Source, Trouble};
use doma_keys::{Kind, Secret, field};
use serde_json::json;
use std::fs::File;
use std::io::{Seek, Write};
use std::time::{Duration, Instant};

#[test]
fn itself() {
    testing::reader();
}

fn ask(content: &[u8], name: &str, passphrase: &str) -> Result<Import, Trouble> {
    testing::read_here("itself");
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(content).unwrap();
    file.rewind().unwrap();
    let question = Question {
        name: name.into(),
        folder: "/home/sam/shop".into(),
        path: format!("~/shop/{name}"),
        passphrase: (!passphrase.is_empty()).then(|| Secret::new(passphrase)),
    };
    read(&file, &question)
}

/// An export with this text as its data, and a large attached file.
fn packed(data: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("export.data", options).unwrap();
    zip.write_all(data).unwrap();
    zip.start_file("files/doc__film.mp4", options).unwrap();
    zip.write_all(&vec![0; 3 << 20]).unwrap();
    zip.finish().unwrap().into_inner()
}

fn export(count: usize) -> Vec<u8> {
    let items: Vec<_> = (0..count)
        .map(|number| {
            json!({
                "uuid": format!("u{number}"), "createdAt": 1_600_000_000, "updatedAt": 1_700_000_000,
                "categoryUuid": "001", "overview": {"title": format!("Site {number}"), "url": format!("https://s{number}.example")},
                "details": {"loginFields": [
                    {"value": "sam", "designation": "username"},
                    {"value": format!("secret {number} \"ü\""), "designation": "password"},
                ], "notesPlain": "x".repeat(200)},
            })
        })
        .collect();
    let data = json!({"accounts": [{"vaults": [{"attrs": {"name": "Personal"}, "items": items}]}]});
    packed(data.to_string().as_bytes())
}

#[test]
fn a_large_export_comes_out_whole_and_fast() {
    let export = export(3_000);
    let start = Instant::now();
    let read = ask(&export, "a.1pux", "").unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(
        (read.source, read.entries.len()),
        (Source::OnePassword, 3_000)
    );
    let last = &read.entries[2_999];
    assert_eq!(
        last.get(field::PASSWORD),
        Some(&Secret::new("secret 2999 \"ü\""))
    );
}

#[test]
fn a_key_with_a_passphrase_opens_once() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("id");
    let made = std::process::Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "words", "-C", "sam@pc", "-f"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    let text = std::fs::read(&path).unwrap();
    assert_eq!(ask(&text, "id", "").unwrap_err(), Trouble::Locked);
    assert_eq!(
        ask(&text, "id", "word").unwrap_err(),
        Trouble::WrongPassphrase
    );
    let read = ask(&text, "id", "words").unwrap();
    assert_eq!(read.entries[0].kind, Kind::SshKey);
    let public = std::fs::read_to_string(path.with_extension("pub")).unwrap();
    assert!(public.starts_with(read.entries[0].plain(field::PUBLIC_KEY)));
}

#[test]
fn a_hostile_file_gets_a_sentence_and_nothing_else() {
    // 600 MB of spaces in a few hundred kilobytes.
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("export.data", options).unwrap();
    let much = vec![b' '; 1 << 20];
    (0..600).for_each(|_| zip.write_all(&much).unwrap());
    let bomb = zip.finish().unwrap().into_inner();
    let deep = packed(format!("{{\"accounts\":{}", "[".repeat(1 << 20)).as_bytes());
    let odd = packed(br#"{"accounts": [{"vaults": [{"items": [7, null, {"uuid": "hunter2"}]}]}]}"#);
    let start = Instant::now();
    for (name, file) in [("bomb", bomb), ("deep", deep)] {
        let why = ask(&file, "a.1pux", "").unwrap_err();
        assert!(matches!(why, Trouble::Other(_)), "{name}: {why}");
    }
    assert!(start.elapsed() < Duration::from_secs(20));
    assert_eq!(ask(&odd, "a.1pux", "").unwrap().left_out.len(), 3);

    // Cut off and changed at every place of the archive's own words.
    let whole = export(3);
    let from = whole.len() - 400;
    for at in (0..200).chain(from..whole.len()).step_by(3) {
        let mut changed = whole.clone();
        changed[at] ^= 0xff;
        let _ = ask(&changed, "a.1pux", "");
        if at % 60 == 0 {
            let _ = ask(&whole[..at], "a.1pux", "");
        }
    }
}

#[test]
fn a_file_that_nobody_can_read_is_a_sentence() {
    testing::read_here("itself");
    let folder = File::open("/").unwrap();
    let why = read(&folder, &Question::default()).unwrap_err();
    assert_eq!(why, Trouble::Other("This file can't be read.".into()));
}
