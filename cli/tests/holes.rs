//! `doma holes`, with a made-up list and made-up projects.

mod common;

use common::Computer;
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::fs;

fn with_list() -> Computer {
    let mut computer = Computer::empty();
    let entry = |id: &str, package: &str, title: &str, informational: Value, events: Value| {
        json!({
            "id": id, "published": "2026-12-29T12:00:00Z", "summary": title, "details": "",
            "affected": [{
                "package": { "ecosystem": "crates.io", "name": package },
                "database_specific": { "informational": informational },
                "ranges": [{ "type": "SEMVER", "events": events }],
            }],
        })
        .to_string()
    };
    let entries = [
        entry(
            "RUSTSEC-2026-0740",
            "zbus",
            "One message can cut a program off",
            Value::Null,
            json!([{ "introduced": "0" }, { "fixed": "6.10.0" }]),
        ),
        entry(
            "RUSTSEC-2024-0436",
            "paste",
            "paste is unmaintained",
            "unmaintained".into(),
            json!([{ "introduced": "0" }]),
        ),
    ];
    let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (number, text) in entries.iter().enumerate() {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        archive
            .append_data(&mut header, format!("{number}.json"), text.as_bytes())
            .unwrap();
    }
    let archive = archive.into_inner().unwrap().finish().unwrap();
    let place = computer.path("home/.local/state/doma/lookout");
    fs::create_dir_all(&place).unwrap();
    fs::write(place.join("rustsec.tar.gz"), archive).unwrap();
    fs::write(place.join("rustsec.tag"), "\"1\"").unwrap();
    // Nobody is there, whatever a test does.
    computer
        .more
        .push(("DOMA_KNOWN_HOLES".into(), "http://127.0.0.1:1/list".into()));
    computer
}

fn lock(computer: &Computer, project: &str, packages: &[(&str, &str)]) {
    let one = |(name, version): &(&str, &str)| {
        format!(
            "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n\
             source = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
        )
    };
    let folder = computer.path("home").join(project);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("Cargo.lock"),
        packages.iter().map(one).collect::<String>(),
    )
    .unwrap();
}

#[test]
fn it_says_what_has_a_hole_and_where_it_is_repaired() {
    let computer = with_list();
    lock(
        &computer,
        "Projects/shop",
        &[("zbus", "6.8.0"), ("paste", "1.0.15")],
    );
    lock(&computer, "Projects/mail", &[("zbus", "6.10.0")]);
    let answer = computer.doma(&["holes", "--offline"]);
    assert_eq!(answer.exit, 1, "{}", answer.err);
    for line in [
        "zbus 6.8.0  Fixed in 6.10.0.\n",
        "/Projects/shop/Cargo.lock\n",
        "  RUSTSEC-2026-0740  One message can cut a program off\n    https://rustsec.org/advisories/RUSTSEC-2026-0740.html\n",
        "  paste 1.0.15 in shop: nobody looks after it any more, RUSTSEC-2024-0436\n",
        "1 package with a known hole in 2 projects.\n",
    ] {
        assert!(answer.out.contains(line), "{line}\n{}", answer.out);
    }

    // Without a network it says how old the list is, and looks all the same. For programs, all of it is JSON.
    let mail = computer.path("home/Projects/mail");
    let answer = computer.doma(&["holes", "--json", mail.to_str().unwrap()]);
    assert_eq!(answer.exit, 0, "{}", answer.out);
    assert!(
        answer.err.contains("127.0.0.1:1 can't be reached"),
        "{}",
        answer.err
    );
    let json: Value = serde_json::from_str(&answer.out).unwrap();
    assert_eq!((&json["holes"], &json["projects"]), (&json!([]), &json!(1)));
    let shop = computer.path("home/Projects/shop");
    let answer = computer.doma(&["holes", "--offline", "--json", shop.to_str().unwrap()]);
    let json: Value = serde_json::from_str(&answer.out).unwrap();
    assert_eq!(answer.exit, 1);
    assert_eq!(json["holes"][0]["fixed-in"], "6.10.0");
    assert_eq!(json["worth-knowing"][0]["entries"][0]["is"], "unmaintained");
}

#[test]
fn without_a_list_it_says_why() {
    let computer = with_list();
    fs::remove_dir_all(computer.path("home/.local/state/doma/lookout")).unwrap();
    let answer = computer.doma(&["holes"]);
    assert_eq!(answer.exit, 9, "{}", answer.err);
    assert!(
        answer
            .err
            .contains("There is no list of holes yet, because 127.0.0.1:1 can't be reached."),
        "{}",
        answer.err
    );
    assert_eq!(computer.doma(&["holes", "--offline"]).exit, 4);
    assert_eq!(computer.doma(&["holes", "nothing-here"]).exit, 4);
}

#[test]
fn doma_hit_takes_the_id_of_an_entry() {
    let computer = with_list();
    lock(
        &computer,
        "Projects/shop",
        &[("zbus", "6.8.0"), ("paste", "1.0.0")],
    );
    lock(&computer, "Projects/new", &[("zbus", "6.10.0")]);
    let yes = computer.doma(&["hit", "rustsec-2026-0740"]);
    assert_eq!(yes.exit, 1, "{}", yes.err);
    assert!(
        yes.out
            .starts_with("zbus (RUSTSEC-2026-0740):\nYes. Version 6.8.0 in shop, since "),
        "{}",
        yes.out
    );
    assert!(!yes.out.contains("in new"), "{}", yes.out);
    // This one isn't in the list, and nobody has a newer one.
    let unknown = computer.doma(&["hit", "RUSTSEC-2026-9999", "--json"]);
    assert_eq!(unknown.exit, 9);
    assert_eq!(unknown.error(), "not-reachable");
}
