//! `doma-key-move`, the only program of Doma but its window that may open the file of `gh` while that is protected. So whoever starts it must not
//! get a value out of it.

mod common;

use common::{Home, helper, text};
use doma_guard::Answer;
use doma_key_programs::mover::{How, Said};
use doma_keys::Travel;
use serde_json::Value;
use std::process::Output;

const TOKEN: &str = "gho_madeup_secret_of_sam";
const HOSTS: &str = "github.com:\n    users:\n        sam:\n            oauth_token: gho_madeup_secret_of_sam\n    git_protocol: ssh\n    oauth_token: gho_madeup_secret_of_sam\n    user: sam\n";

fn go(home: &Home, words: &[&str]) -> Output {
    let mut mover = home.command(helper("doma-key-move"));
    for name in ["GH_CONFIG_DIR", "GH_TOKEN"] {
        mover.env_remove(name);
    }
    mover.args(words).output().unwrap()
}

/// It never says the token, whatever it is asked.
fn heard(output: &Output) -> Value {
    let said = text(output);
    assert!(!said.contains(TOKEN), "{said}");
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{said}"))
}

#[test]
fn it_moves_the_token_of_gh_and_says_no_value() {
    let home = Home::new();
    home.keys.set_travel(Travel::Together {
        last: None,
        waits: false,
    });
    home.write(".config/gh/hosts.yml", HOSTS);
    assert_eq!(
        heard(&go(&home, &["is"])),
        serde_json::json!({ "AFile": "~/.config/gh/hosts.yml" })
    );
    let how = |how: How| serde_json::to_string(&how).unwrap();
    let file = home.path().join(".config/gh/hosts.yml");
    let read = || std::fs::read_to_string(&file).unwrap();
    let dry = how(How {
        is_dry: true,
        ..How::default()
    });
    let said = heard(&go(&home, &["move", &dry]));
    let said: Said = serde_json::from_value(said["Ok"].clone()).unwrap();
    assert_eq!(said.entries, ["gh"]);
    assert!(said.moved.is_none() && read() == HOSTS && home.keys.asked().is_empty());

    // Whoever has started it, the owner is asked.
    home.keys.will_say(Answer::No);
    let said = heard(&go(&home, &["move", &how(How::default())]));
    assert_eq!(said["Err"]["keys"], "no");
    assert_eq!(read(), HOSTS);
    home.keys.will_say(Answer::Once);
    let said = heard(&go(&home, &["move", &how(How::default())]));
    assert!(said["Ok"]["moved"].is_object(), "{said}");
    assert!(!read().contains(TOKEN), "{}", read());
    assert_eq!(heard(&go(&home, &["is"])), "DomaKeys");

    let back = how(How {
        back: true,
        ..How::default()
    });
    let before = home.keys.asked().len();
    heard(&go(&home, &["move", &back]));
    assert!(home.keys.asked().len() > before && read().contains(TOKEN));

    // It knows no other file.
    for words in [
        &["show"][..],
        &["move", "cargo"],
        &["is", "/etc/passwd"],
        &[],
    ] {
        let said = go(&home, words);
        assert!(
            !said.status.success() && said.stdout.is_empty(),
            "{words:?}"
        );
    }
}
