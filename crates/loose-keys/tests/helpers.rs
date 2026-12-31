//! What AWS and Docker ask of the helpers, and what they hear.

use doma_loose_keys::Secret;
use doma_loose_keys::fake::Fake;
use doma_loose_keys::helpers::{self, Refused};
use doma_loose_keys::outside::{Entry, Sort, Vault};

fn vault() -> Fake {
    let mut vault = Fake::default();
    let mut keep = |purpose: &str, user: Option<&str>, values: &[(&str, &str)]| {
        let values = values
            .iter()
            .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)))
            .collect();
        let (name, purpose, user) = (purpose.into(), purpose.into(), user.map(Into::into));
        Vault::keep(
            &mut vault,
            &Entry {
                sort: Sort::Token,
                name,
                purpose,
                user,
                values,
                note: String::new(),
                was_in: String::new(),
            },
        )
        .unwrap();
    };
    keep(
        "aws:shop",
        None,
        &[
            ("AWS_ACCESS_KEY_ID", "one"),
            ("AWS_SECRET_ACCESS_KEY", "t\"wo"),
        ],
    );
    keep("docker:ghcr.io", Some("sam"), &[("password", "three")]);
    keep(
        "git:https://example.org:8443",
        Some("sam"),
        &[("password", "four")],
    );
    keep(
        "git:https://odd.example.org",
        Some("sam"),
        &[("password", "five\nurl=x")],
    );
    vault
}

type Helper = fn(
    &[String],
    &mut dyn std::io::Read,
    &mut dyn std::io::Write,
    &mut dyn helpers::Gives,
) -> Result<(), Refused>;

fn ask(helper: Helper, words: &[&str], input: &str, vault: &mut Fake) -> (String, bool) {
    let words: Vec<String> = words.iter().map(|word| (*word).into()).collect();
    let mut out = Vec::new();
    let done = helper(&words, &mut input.as_bytes(), &mut out, vault);
    (String::from_utf8(out).unwrap(), done.is_ok())
}

const AWS: Helper = |words, _, out, vault| helpers::aws(words, out, vault);

#[test]
fn aws_gets_the_key_of_a_profile() {
    let vault = &mut vault();
    let (said, done) = ask(AWS, &["shop"], "", vault);
    let said: serde_json::Value = serde_json::from_str(&said).unwrap();
    assert_eq!(
        said,
        serde_json::json!({ "Version": 1, "AccessKeyId": "one", "SecretAccessKey": "t\"wo" })
    );
    assert!(done);
    assert_eq!(ask(AWS, &["other"], "", vault), (String::new(), false));
    assert_eq!(ask(AWS, &[], "", vault), (String::new(), false));
}

#[test]
fn docker_gets_and_keeps_a_password() {
    let vault = &mut vault();
    let ask =
        |words: &[&str], input: &str, vault: &mut Fake| ask(helpers::docker, words, input, vault);
    let (said, _) = ask(&["get"], "ghcr.io\n", vault);
    assert_eq!(
        said,
        "{\"ServerURL\":\"ghcr.io\",\"Username\":\"sam\",\"Secret\":\"three\"}\n"
    );
    assert_eq!(
        ask(&["get"], "quay.io", vault),
        ("credentials not found in native keychain\n".into(), false)
    );
    assert!(
        ask(
            &["store"],
            "{\"ServerURL\":\"quay.io\",\"Username\":\"eve\",\"Secret\":\"six\"}",
            vault
        )
        .1
    );
    assert!(ask(&["get"], "quay.io", vault).0.contains("\"six\""));
    assert!(!ask(&["store"], "{\"ServerURL\":\"\"}", vault).1);
    // Docker can't take anything out of Doma Keys.
    assert!(ask(&["erase"], "ghcr.io", vault).1);
    assert!(ask(&["get"], "ghcr.io", vault).1);
    assert_eq!(ask(&["list"], "", vault).0, "{}\n");
}
