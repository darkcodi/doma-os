//! The made-up `op` does the same as the real one.
//!
//! `recordings/op-2.42.0.json` is what the real program did on 30 December 2026: 74 commands in a sandbox without a network, against a made-up
//! server on the same computer. No account was needed for that, and everything in there is made up, the SSH key, too. Each step has what it was
//! told, what it said, how often it asked the server, and which entries the server then had.

mod common;

use common::{Computer, said};
use doma_one_password::fake::{Account, Fail, Item, Vault, Wish, World};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Deserialize)]
struct Recording {
    vaults: Vec<Vault>,
    items: Vec<Item>,
    steps: Vec<Step>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Step {
    /// Something happens at the server: a phone, or an error.
    server: Option<String>,
    args: Vec<String>,
    #[serde(rename = "in")]
    input: Option<String>,
    code: i32,
    out: Value,
    err: String,
    requests: u64,
    changed: Vec<Item>,
}

#[test]
fn it_does_the_same_as_the_real_one() {
    let recording = include_str!("recordings/op-2.42.0.json");
    let recording: Recording = serde_json::from_str(recording).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let world = World {
        address: "my.1password.com".into(),
        email: "a@example.invalid".into(),
        password: "amber".into(),
        secret_key: "A3-AAAAAA-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA".into(),
        code: None,
        token: None,
        user: "B".repeat(26),
        account: "A".repeat(26),
        vaults: recording.vaults,
        items: recording.items,
        requests: 0,
    };
    let known: BTreeSet<String> = world.items.iter().map(|item| item.uuid.clone()).collect();
    let account = Account::with(&folder.path().join("account"), &world).unwrap();
    let computer = Computer::signed_in(folder, account);
    let mut last = String::new();
    let mut wrong = Vec::new();
    let mut commands = 0;
    for step in recording.steps {
        if let Some(server) = &step.server {
            happens(&computer.account, server);
            continue;
        }
        commands += 1;
        let arguments: Vec<&str> = step
            .args
            .iter()
            .map(|one| if one == "LAST" { &last } else { one.as_str() })
            .collect();
        let before = computer.account.world().unwrap();
        let done = computer.op(&arguments, step.input.as_deref());
        let after = computer.account.world().unwrap();
        let mut compare = |what: &str, real: Value, ours: Value| {
            if real != ours {
                let place = differs(&real, &ours, String::new());
                wrong.push(format!("{:?}: {what}: {place}", step.args));
            }
        };
        compare("code", json!(step.code), json!(done.status.code()));
        compare(
            "error",
            json!(sentence(&step.err)),
            json!(sentence(&said(&done))),
        );
        let out = serde_json::Deserializer::from_slice(&done.stdout).into_iter::<Value>();
        let out: Vec<Value> = out.map(Result::unwrap).collect();
        let mut real = if step.out == "" { json!([]) } else { step.out };
        if step.args.iter().any(|one| one == "LAST") {
            // It shows what it had sent itself. The server knows nothing of that.
            real[0]["favorite"].take();
            real[0].as_object_mut().unwrap().shift_remove("favorite");
        }
        compare("answer", same(real, &known), same(json!(out), &known));
        let changed: Vec<&Item> = after
            .items
            .iter()
            .filter(|item| !before.items.contains(item))
            .collect();
        if arguments[1] == "create"
            && let Some(new) = changed.last()
        {
            last = new.uuid.clone();
        }
        let sides = [json!(step.changed), json!(changed)].map(|side| same(side, &known));
        let [real, ours] = sides;
        compare("change", real, ours);
        let asked = after.requests - before.requests;
        assert!(
            asked.abs_diff(step.requests) <= 2,
            "{:?}: {asked} and not {}",
            step.args,
            step.requests
        );
    }
    assert!(
        wrong.is_empty(),
        "{} are different:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert_eq!(commands, 74);
}

fn happens(account: &Account, what: &str) {
    let fail = match what {
        "phone/aaaa" => {
            let change =
                |item: &mut Item| item.details["fields"][1]["value"] = json!("from-the-phone");
            return account.change_item(&"a".repeat(26), change).unwrap();
        }
        "mode/409" => Some(Fail::Conflict),
        "mode/403" => Some(Fail::Forbidden),
        "mode/500" => Some(Fail::Down),
        "mode/429" => Some(Fail::Busy),
        "mode/401" => Some(Fail::SignedOut),
        "mode/0" => None,
        other => panic!("nobody knows how to do {other}"),
    };
    account
        .wish(&Wish {
            fail,
            ..Wish::default()
        })
        .unwrap();
}

/// The first place where the two differ.
fn differs(real: &Value, ours: &Value, place: String) -> String {
    match (real, ours) {
        (Value::Object(one), Value::Object(other)) => {
            let names: BTreeSet<&String> = one.keys().chain(other.keys()).collect();
            let null = Value::Null;
            let mut sides = names.into_iter().map(|name| {
                let sides = [one, other].map(|side| side.get(name).unwrap_or(&null));
                (name, sides[0], sides[1])
            });
            let first = sides.find(|(_, one, other)| one != other);
            first.map_or(place.clone(), |(name, one, other)| {
                differs(one, other, format!("{place}/{name}"))
            })
        }
        (Value::Array(one), Value::Array(other)) if one.len() == other.len() => {
            let mut sides = one.iter().zip(other).enumerate();
            let first = sides.find(|(_, (one, other))| one != other);
            first.map_or(place.clone(), |(at, (one, other))| {
                differs(one, other, format!("{place}/{at}"))
            })
        }
        _ => format!("{place}\n  real {real}\n  ours {ours}"),
    }
}

/// Without the time in front. The made-up server had forgotten to say how many seconds.
fn sentence(text: &str) -> String {
    let text = match text.strip_prefix("[ERROR] ") {
        Some(text) => &text["2026/12/30 23:25:17 ".len()..],
        None => text,
    };
    // The real one explains all of `item edit` behind an argument that is wrong.
    let first = text.split("\nUsage:").next().unwrap_or_default().trim();
    let counts = first
        .replace("has found 1 errors", "has found errors")
        .replace("has found 2 errors", "has found errors");
    counts.replace("again in  seconds", "again in 30 seconds")
}

/// Without what has to be different: who was it last, which the real one forgets to say of its own changes, times, numbers that nobody can know before, how strong a password is, and the order of lists that the
/// real one mixes.
fn same(mut value: Value, known: &BTreeSet<String>) -> Value {
    clean(&mut value, known);
    value
}

fn clean(value: &mut Value, known: &BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            for own in [
                "last_edited_by",
                "totp",
                "strength",
                "entropy",
                "generated",
                "ps",
                "created_at",
                "createdAt",
                "updated_at",
                "updatedAt",
            ] {
                object.shift_remove(own);
            }
            for (name, value) in object.iter_mut() {
                match name.as_str() {
                    // Another random number in each file.
                    "openssh" => value["value"] = json!(value["value"].as_str().map(str::len)),
                    "time" if value.as_u64() > Some(1_790_000_000) => *value = json!("now"),
                    _ => clean(value, known),
                }
            }
            if object.get("password_details") == Some(&json!({})) {
                object.shift_remove("password_details");
            }
            object.sort_keys();
        }
        Value::Array(list) => {
            list.iter_mut().for_each(|one| clean(one, known));
            // The empty section that the real one leaves behind sometimes.
            list.retain(|one| *one != json!({"name": "", "title": ""}));
            if list.iter().any(Value::is_object) {
                list.sort_by_cached_key(Value::to_string);
            }
        }
        Value::String(text) => {
            let words = text.split_inclusive(['/', '_']).map(|part| {
                let word = part.trim_end_matches(['/', '_']);
                let is_new = word.len() == 26
                    && word
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    && !known.contains(word)
                    && word.bytes().any(|b| b != word.as_bytes()[0]);
                if is_new {
                    part.replace(word, "NEW")
                } else {
                    part.to_owned()
                }
            });
            *text = words.collect();
        }
        _ => {}
    }
}
