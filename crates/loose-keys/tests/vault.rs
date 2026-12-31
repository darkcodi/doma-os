//! The real client of Doma Keys against a made-up service: what the helpers of AWS and Docker get, and what they don't.

use doma_guard::Answer;
use doma_keys::fake::Fake;
use doma_keys::{Core, Role, State};
use doma_loose_keys::Secret;
use doma_loose_keys::helpers::{aws, docker};
use doma_loose_keys::outside::{Entry, Sort, Trouble, Vault};
use doma_loose_keys::vault::DomaKeys;

struct Here {
    _folder: tempfile::TempDir,
    keys: Fake,
    /// As the window that moves keys.
    window: DomaKeys,
    /// As a helper that a program has started.
    helper: DomaKeys,
}

fn here() -> Here {
    let folder = tempfile::tempdir().unwrap();
    let keys = Fake::new();
    let at = |name: &str, role| {
        let socket = folder.path().join(name);
        keys.serve(&socket, role).unwrap();
        DomaKeys::at(socket)
    };
    Here {
        window: at("window", Role::Finder),
        helper: at("helper", Role::Program),
        keys,
        _folder: folder,
    }
}

fn entry(purpose: &str, user: Option<&str>, values: &[(&str, &str)]) -> Entry {
    let values = values.iter();
    Entry {
        sort: Sort::Token,
        name: purpose.into(),
        purpose: purpose.into(),
        user: user.map(Into::into),
        values: values
            .map(|(name, value)| ((*name).into(), Secret::new(*value)))
            .collect(),
        note: "Was in ~/x until today.".into(),
        was_in: "~/x".into(),
    }
}

fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|word| (*word).into()).collect()
}

#[test]
fn a_helper_gets_a_key_after_a_yes() {
    let mut here = here();
    for new in [
        entry(
            "aws:default",
            None,
            &[
                ("AWS_ACCESS_KEY_ID", "one"),
                ("AWS_SECRET_ACCESS_KEY", "two"),
            ],
        ),
        entry("docker:ghcr.io", Some("sam"), &[("password", "three")]),
        // A token without the name of an account.
        entry("docker:quay.io", None, &[("password", "four")]),
    ] {
        here.window.keep(&new).unwrap();
        let compared = here.window.compare(&new).unwrap();
        assert!(compared.is_same && !compared.has_other);
    }
    let mut out = Vec::new();
    aws(&words(&["default"]), &mut out, &mut here.helper).unwrap();
    let said: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let expected =
        serde_json::json!({ "Version": 1, "AccessKeyId": "one", "SecretAccessKey": "two" });
    assert_eq!(said, expected);
    let mut get = |server: &str, keys: &Fake| {
        let before = keys.asked().len();
        let mut out = Vec::new();
        let done = docker(
            &words(&["get"]),
            &mut server.as_bytes(),
            &mut out,
            &mut here.helper,
        );
        let said = String::from_utf8(out).unwrap();
        (said, done.is_ok(), keys.asked().len() - before)
    };
    let (said, _, asked) = get("ghcr.io", &here.keys);
    assert_eq!(
        said,
        "{\"ServerURL\":\"ghcr.io\",\"Username\":\"sam\",\"Secret\":\"three\"}\n"
    );
    assert_eq!(asked, 1);
    let (said, _, asked) = get("quay.io", &here.keys);
    assert!(said.contains("\"four\"") && asked == 1, "{said}");
    // Docker asks about every server, and most of them need no password. Nobody hears of those.
    let nothing = "credentials not found in native keychain\n".to_owned();
    assert_eq!(get("docker.io", &here.keys), (nothing, false, 0));
    here.keys.will_say(Answer::No);
    let (said, done, asked) = get("ghcr.io", &here.keys);
    assert!(said.is_empty() && !done && asked == 1, "{said}");
}

#[test]
fn a_new_password_of_docker_takes_the_place_of_the_old_one() {
    let mut here = here();
    let store = |secret: &str| {
        format!("{{\"ServerURL\":\"ghcr.io\",\"Username\":\"sam\",\"Secret\":\"{secret}\"}}")
    };
    for secret in ["one", "two"] {
        let input = store(secret);
        docker(
            &words(&["store"]),
            &mut input.as_bytes(),
            &mut Vec::new(),
            &mut here.helper,
        )
        .unwrap();
    }
    let rows = here.keys.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        here.keys.value(&rows[0].id, "token").unwrap().reveal(),
        "two"
    );
    // The window of loose keys never does that by itself.
    let other = entry("docker:ghcr.io", Some("sam"), &[("password", "three")]);
    assert!(here.window.compare(&other).unwrap().has_other);
    assert!(matches!(here.window.keep(&other), Err(Trouble::Other(_))));
    here.keys.set_state(State::Locked);
    assert_eq!(here.window.is_open(), Err(Trouble::Locked));
}
