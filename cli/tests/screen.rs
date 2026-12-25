//! `doma screen`, against a compositor that only pretends (docs/TESTING.md, "Virtual screens").

mod common;

use common::{Computer, examples};
use serde_json::json;
use std::fs;

#[test]
fn the_example_from_the_docs() {
    let computer = Computer::with_screens();
    let lines: Vec<String> = examples("TESTING.md")
        .into_iter()
        .filter(|line| line.starts_with("doma screen "))
        .collect();
    assert_eq!(lines.len(), 12, "{lines:?}");
    let picture = computer.path("result.png");
    let mut said = Vec::new();
    for line in &lines {
        // Everything as it is written, except that no picture is left in the source.
        let line = line.replace("result.png", picture.to_str().unwrap());
        said.push(computer.in_source(&line).ok().json());
    }
    let after = |start: &str| {
        let i = lines
            .iter()
            .position(|line| line.starts_with(start))
            .unwrap();
        &said[i]
    };
    let created = after("doma screen create");
    assert_eq!(
        (&created["name"], &created["size"]),
        (&json!("files-test"), &json!([1440, 900]))
    );
    assert_eq!(created["fixture"], "temporary-home");
    assert!(after("doma screen run")["windows"].is_array());
    let tree = after("doma screen tree");
    assert_eq!(tree["role"], "screen");
    assert!(tree.to_string().contains("\"name\":\"Sample\""), "{tree}");
    let waits: Vec<_> = lines
        .iter()
        .zip(&said)
        .filter(|(line, _)| line.contains(" wait "))
        .collect();
    let values: Vec<_> = waits
        .iter()
        .map(|(_, said)| said["node"]["value"].clone())
        .collect();
    assert_eq!(values, ["persistent", "inherited"]);
    let diff = after("doma screen diff");
    assert_eq!(
        diff["differences"],
        json!([{"file": "doma.toml", "key": "keep.folders", "before": null, "after": ["~/Sample"]}])
    );
    assert!(
        diff["diff"].as_str().unwrap().contains("+  \"~/Sample\","),
        "{diff}"
    );
    assert!(fs::read(&picture).unwrap().starts_with(b"\x89PNG"));
    // Nothing is left of it.
    assert_eq!(computer.doma(&["screen", "list"]).ok().json(), json!([]));
    assert!(!computer.path("r/doma-screens").exists());
}

#[test]
fn a_failure_says_what_was_there_and_leaves_the_screen_open() {
    let computer = Computer::with_screens();
    computer
        .in_source("doma screen create one --fixture temporary-home")
        .ok();
    computer
        .doma(&["screen", "run", "one", "--wait-ready", "--", "files"])
        .ok();
    let missing = computer.doma(&[
        "screen", "click", "one", "--role", "folder", "--name", "Sampel",
    ]);
    assert_eq!((missing.exit, missing.error().as_str()), (4, "not-found"));
    assert_eq!(missing.json()["failure"]["near"][0]["name"], "Sample");
    let wrong = computer.doma(&[
        "screen",
        "check",
        "one",
        "--id",
        "files.persistence",
        "--value",
        "persistent",
    ]);
    assert_eq!((wrong.exit, wrong.error().as_str()), (1, "not-true"));
    let late = computer.doma(&[
        "screen",
        "wait",
        "one",
        "--id",
        "files.persistence",
        "--value",
        "persistent",
        "--timeout",
        "50ms",
    ]);
    assert_eq!((late.exit, late.error().as_str()), (5, "timeout"));
    assert_eq!(late.json()["failure"]["actual"], "value \"temporary\"");
    let nobody = computer.doma(&["screen", "click", "one"]);
    assert_eq!((nobody.exit, nobody.error().as_str()), (3, "unsupported"));
    computer.doma(&["screen", "windows", "one"]).ok();
}

#[test]
fn several_steps_in_one_request() {
    let computer = Computer::with_screens();
    computer
        .in_source("doma screen create one --fixture temporary-home")
        .ok();
    let steps = json!([
        {"do": "run", "command": ["files"], "wait-ready": true},
        {"do": "click", "target": {"role": "folder", "name": "Sample"}, "button": "right"},
        {"do": "click", "target": {"id": "files.keep-after-reboot"}},
        {"do": "wait", "target": {"id": "files.persistence"}, "until": {"value": "persistent"}, "timeout-ms": 10000},
        {"do": "check", "target": {"id": "files.persistence"}, "until": {"value": "temporary"}},
        {"do": "windows"},
    ]);
    let reply = computer.doma_reading(&steps.to_string(), &["screen", "do", "one", "-"]);
    assert_eq!(reply.exit, 1);
    let reply = reply.json();
    assert_eq!(
        (&reply["ok"], &reply["failure"]["step"]),
        (&json!(false), &json!(4))
    );
    assert_eq!(reply["results"].as_array().unwrap().len(), 4);
    // A typo stops all of them before the first.
    let typo = computer.doma_reading(
        r#"[{"do":"press","keys":"Super"},{"do":"clik"}]"#,
        &["screen", "do", "one", "-"],
    );
    assert_eq!(typo.exit, 3);
    assert!(
        typo.out.contains("Did you mean \\\"click\\\"?"),
        "{}",
        typo.out
    );
}

#[test]
fn whoever_takes_over_keeps_agents_out() {
    let computer = Computer::with_screens();
    computer.doma(&["screen", "create", "one"]).ok();
    computer.doma(&["screen", "take-over", "one"]).ok();
    let agent = computer.doma(&["screen", "press", "one", "Super"]);
    assert_eq!((agent.exit, agent.error().as_str()), (3, "refused"));
    computer.doma(&["screen", "windows", "one"]).ok();
    computer.doma(&["screen", "hand-back", "one"]).ok();
    computer.doma(&["screen", "press", "one", "Super"]).ok();
    computer.doma(&["screen", "pause", "one"]).ok();
    assert_eq!(computer.doma(&["screen", "press", "one", "Super"]).exit, 3);
    computer.doma(&["screen", "resume", "one"]).ok();
}

#[test]
fn pictures_are_compared_to_the_last_pixel() {
    let computer = Computer::with_screens();
    computer
        .in_source("doma screen create one --fixture temporary-home")
        .ok();
    computer
        .doma(&["screen", "run", "one", "--wait-ready", "--", "files"])
        .ok();
    computer
        .doma(&["screen", "capture", "one", "--out", "before.png"])
        .ok();
    let same = computer
        .doma(&["screen", "diff", "one", "--against", "before.png"])
        .ok()
        .json();
    assert_eq!(same["equal"], true);
    computer
        .doma(&[
            "screen", "click", "one", "--role", "folder", "--name", "Sample", "--button", "right",
        ])
        .ok();
    let other = computer.doma(&[
        "screen",
        "diff",
        "one",
        "--against",
        "before.png",
        "--out",
        "marked.png",
    ]);
    assert_eq!(other.exit, 1);
    let other = other.json();
    assert!(
        other["pixels"].as_u64().unwrap() > 0 && other["bounds"]["width"].as_f64().unwrap() > 0.0
    );
    assert!(computer.path("home/marked.png").exists());
}

#[test]
fn screens_have_names_and_a_state() {
    let computer = Computer::with_screens();
    let nobody = computer.doma(&["screen", "tree", "files-test"]);
    assert_eq!((nobody.exit, nobody.error().as_str()), (4, "not-found"));
    assert_eq!(computer.doma(&["screen", "destroy", "files-test"]).exit, 4);
    let wrong = computer.in_source("doma screen create one --fixture temporary-hom");
    assert_eq!(wrong.exit, 4);
    assert!(wrong.out.contains("temporary-home"), "{}", wrong.out);
    computer
        .doma(&[
            "screen", "create", "one", "--size", "800x600", "--scale", "1.5",
        ])
        .ok();
    let twice = computer.doma(&["screen", "create", "one"]);
    assert_eq!((twice.exit, twice.error().as_str()), (3, "refused"));
    let list = computer.doma(&["screen", "list"]).ok().json();
    assert_eq!(
        (&list[0]["scale"], &list[0]["running"]),
        (&json!(1.5), &json!(true))
    );
    let environment = computer.doma(&["screen", "env", "one"]).ok().json();
    assert!(
        environment["env"]["DBUS_SESSION_BUS_ADDRESS"]
            .as_str()
            .unwrap()
            .contains("doma-screens/one/")
    );
    let stats = computer
        .doma(&["screen", "stats", "one", "--for", "50ms"])
        .ok()
        .json();
    assert!(stats["seconds"].as_f64().unwrap() > 0.0, "{stats}");
}

#[test]
fn a_build_without_a_compositor_is_explained() {
    let mut computer = Computer::empty();
    let empty = computer.path("home").to_str().unwrap().to_owned();
    computer.more.push(("DOMA_BUILD".into(), empty));
    let answer = computer.doma(&["screen", "create", "one"]);
    assert_eq!((answer.exit, answer.error().as_str()), (9, "unavailable"));
}
