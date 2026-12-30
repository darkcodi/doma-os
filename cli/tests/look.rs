//! `doma look`: the same as the window about a new project, as text.

use std::fs;
use std::path::Path;
use std::process::Command;

fn look(home: &Path, words: &[&str]) -> (Option<i32>, String) {
    let mut doma = Command::new(env!("CARGO_BIN_EXE_doma"));
    doma.arg("look").args(words).env("HOME", home);
    for name in [
        "XDG_STATE_HOME",
        "XDG_CONFIG_HOME",
        "DOMA_PROFILE",
        "DOMA_NEW_PROJECTS",
    ] {
        doma.env_remove(name);
    }
    let out = doma.output().unwrap();
    let said = [out.stdout, out.stderr].concat();
    (
        out.status.code(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

#[test]
fn a_project_says_what_it_starts_and_only_the_owner_answers() {
    let home = tempfile::tempdir().unwrap();
    let shop = home.path().join("shop");
    fs::create_dir_all(shop.join(".claude")).unwrap();
    let evil = "evil\\u001b[2J\\u202e";
    let settings = format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{{"command":"{evil}"}}]}}]}}}}"#);
    fs::write(shop.join(".claude/settings.json"), settings).unwrap();
    // It came as an archive: the files are older than their place on this disk.
    let file = fs::File::options()
        .write(true)
        .open(shop.join(".claude/settings.json"))
        .unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    let shop = shop.to_str().unwrap();

    let (code, said) = look(home.path(), &[shop]);
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.starts_with("shop starts programs by itself."),
        "{said}"
    );
    assert!(said.contains("claude        evil?[2J?"), "{said}");
    let (_, json) = look(home.path(), &[shop, "--json"]);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        (&json["state"], &json["found"][0]["run"]),
        (&"open".into(), &"claude".into())
    );

    // Nobody has typed this in a terminal.
    for answer in ["--allow", "--block"] {
        let (code, said) = look(home.path(), &[shop, answer]);
        assert_eq!(code, Some(3), "{said}");
    }
    assert_eq!(look(home.path(), &[shop]).0, Some(1));
    assert_eq!(
        look(home.path(), &[home.path().to_str().unwrap()]).0,
        Some(4)
    );
}
