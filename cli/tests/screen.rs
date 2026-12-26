//! `doma screen`, against a compositor that only pretends (docs/TESTING.md, "Virtual screens").

mod common;

use common::{Computer, examples};
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, IoSlice, Write};
use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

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
        (&json!("explorer-test"), &json!([1440, 900]))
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
    assert!(!computer.path("doma-screens").exists());
}

#[test]
fn a_failure_says_what_was_there_and_leaves_the_screen_open() {
    let computer = Computer::with_screens();
    computer
        .in_source("doma screen create one --fixture temporary-home")
        .ok();
    computer
        .doma(&["screen", "run", "one", "--wait-ready", "--", "explorer"])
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
        "explorer.persistence",
        "--value",
        "persistent",
    ]);
    assert_eq!((wrong.exit, wrong.error().as_str()), (1, "not-true"));
    let late = computer.doma(&[
        "screen",
        "wait",
        "one",
        "--id",
        "explorer.persistence",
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
        {"do": "run", "command": ["explorer"], "wait-ready": true},
        {"do": "click", "target": {"role": "folder", "name": "Sample"}, "button": "right"},
        {"do": "click", "target": {"id": "explorer.keep-after-restart"}},
        {"do": "wait", "target": {"id": "explorer.persistence"}, "until": {"value": "persistent"}, "timeout-ms": 10000},
        {"do": "check", "target": {"id": "explorer.persistence"}, "until": {"value": "temporary"}},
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

/// What an agent has open in the shell of a task. Its folders are elsewhere, and everything in them may be a lie.
#[test]
fn the_owner_takes_over_a_screen_in_a_task() {
    let computer = Computer::with_screens();
    let info = computer.doma(&["screen", "create", "one"]).ok().json();
    let owner = Path::new(info["owner-socket"].as_str().unwrap());
    let here = owner.parent().unwrap();
    let screens = computer.path("home/.local/state/doma/tasks/wording/room/runtime/doma-screens");
    fs::create_dir_all(&screens).unwrap();
    fs::rename(here, screens.join("one")).unwrap();
    std::os::unix::fs::symlink(screens.join("one"), screens.join("two")).unwrap();

    let list = computer.doma(&["screen", "list"]).ok().json();
    assert_eq!(
        list,
        json!([{"name": "wording:one", "task": "wording", "running": true}])
    );
    let lost = computer.doma(&["screen", "take-over", "one"]);
    assert!(lost.out.contains("there is wording:one"), "{}", lost.out);
    computer.doma(&["screen", "take-over", "wording:one"]).ok();
    let agent = computer.doma(&["screen", "press", "wording:one", "Super"]);
    assert_eq!((agent.exit, agent.error().as_str()), (3, "refused"));
    computer.doma(&["screen", "hand-back", "wording:one"]).ok();
    computer
        .doma(&["screen", "press", "wording:one", "Super"])
        .ok();
    // A link could lead to anything of the owner's.
    let link = computer.doma(&["screen", "take-over", "wording:two"]);
    assert_ne!(link.exit, 0, "{}", link.out);

    fs::rename(screens.join("one"), here).unwrap();
    computer.doma(&["screen", "destroy", "one"]).ok();
}

#[test]
fn pictures_are_compared_to_the_last_pixel() {
    let computer = Computer::with_screens();
    computer
        .in_source("doma screen create one --fixture temporary-home")
        .ok();
    computer
        .doma(&["screen", "run", "one", "--wait-ready", "--", "explorer"])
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
    let nobody = computer.doma(&["screen", "tree", "explorer-test"]);
    assert_eq!((nobody.exit, nobody.error().as_str()), (4, "not-found"));
    assert_eq!(
        computer.doma(&["screen", "destroy", "explorer-test"]).exit,
        4
    );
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

#[test]
fn agents_get_the_same_over_mcp() {
    let computer = Computer::with_screens();
    let ask = |id: u32, method: &str, params: serde_json::Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string() + "\n"
    };
    let call = |id: u32, name: &str, arguments: serde_json::Value| {
        ask(
            id,
            "tools/call",
            json!({"name": name, "arguments": arguments}),
        )
    };
    let tests = common::source();
    let input = [
        ask(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}})),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string() + "\n",
        ask(2, "tools/list", json!({})),
        call(3, "screen_create", json!({"name": "one", "fixture": "temporary-home"})),
        call(4, "screen_do", json!({"name": "one", "steps": [
            {"do": "run", "command": ["explorer"], "wait-ready": true},
            {"do": "capture", "window": "explorer"},
            {"do": "check", "target": {"id": "explorer.persistence"}, "until": {"value": "persistent"}},
        ]})),
        call(5, "screen_diff", json!({"name": "one"})),
        call(6, "screen_do", json!({"name": "one", "steps": [{"do": "clik"}]})),
        call(7, "screen_destroy", json!({"name": "one"})),
        call(8, "screen_make", json!({})),
        ask(9, "resources/list", json!({})),
        "nonsense\n".into(),
    ]
    .concat();
    let answer = computer
        .doma_reading(
            &input,
            &["screen", "mcp", "--tests", tests.to_str().unwrap()],
        )
        .ok();
    let answers: Vec<serde_json::Value> = answer
        .out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let ids: Vec<_> = answers.iter().map(|a| a["id"].clone()).collect();
    assert_eq!(json!(ids), json!([1, 2, 3, 4, 5, 6, 7, 8, 9, null]));
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answers[1]["result"]["tools"].as_array().unwrap().len(), 5);
    let result = |i: usize| &answers[i]["result"];
    let text = |i: usize| -> serde_json::Value {
        serde_json::from_str(result(i)["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    assert_eq!(
        (&result(2)["isError"], &text(2)["name"]),
        (&json!(false), &json!("one"))
    );
    // The third step failed, and the picture from the second is there to look at.
    assert_eq!(
        (&result(3)["isError"], &text(3)["failure"]["step"]),
        (&json!(true), &json!(2))
    );
    let picture = &result(3)["content"][1];
    assert_eq!(
        (&picture["type"], &picture["mimeType"]),
        (&json!("image"), &json!("image/png"))
    );
    assert!(picture["data"].as_str().unwrap().starts_with("iVBOR"));
    assert_eq!(text(4)["differences"], json!([]));
    assert!(
        text(5)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Did you mean")
    );
    assert_eq!(result(6)["isError"], false);
    assert_eq!(answers[7]["error"]["code"], -32602);
    assert_eq!(answers[8]["error"]["code"], -32601);
    assert_eq!(answers[9]["error"]["code"], -32700);
}

/// Somebody adds an example to a page and forgets that it is a promise.
#[test]
fn every_example_in_the_docs_has_a_test() {
    let mut found = Vec::new();
    for page in fs::read_dir(common::source().join("docs")).unwrap() {
        let page = page.unwrap().file_name().into_string().unwrap();
        // Pictures for the pages are in a folder beside them.
        if !page.ends_with(".md") {
            continue;
        }
        let lines = examples(&page).len();
        if lines > 0 {
            found.push((page, lines));
        }
    }
    found.sort();
    let known = [
        ("DEVELOPMENT.md", 4),
        ("PERFORMANCE.md", 1),
        ("PROFILES.md", 3),
        ("TESTING.md", 16),
    ];
    let known: Vec<_> = known.map(|(page, lines)| (page.to_owned(), lines)).into();
    assert_eq!(
        found, known,
        "run the new lines in a test, then count them here"
    );
}

#[test]
fn how_much_a_screen_costs() {
    let computer = Computer::with_screens();
    computer
        .in_source("doma screen create files-test --fixture temporary-home")
        .ok();
    let line = examples("PERFORMANCE.md").remove(0);
    let stats = computer.shell(&line.replace("10s", "1s")).ok().json();
    assert!(
        stats["seconds"].as_f64().unwrap() >= 1.0 && stats["programs"].is_array(),
        "{stats}"
    );
}

/// One line of a compositor, with the memory of a display.
fn tell(stream: &UnixStream, line: &Value, memory: Option<&fs::File>) {
    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
    let text = format!("{line}\n");
    let descriptors: Vec<_> = memory.iter().map(|file| file.as_fd()).collect();
    let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut along = SendAncillaryBuffer::new(&mut space);
    if !descriptors.is_empty() {
        assert!(along.push(SendAncillaryMessage::ScmRights(&descriptors)));
    }
    let parts = [IoSlice::new(text.as_bytes())];
    let sent = rustix::net::sendmsg(stream, &parts, &mut along, SendFlags::empty()).unwrap();
    assert_eq!(sent, text.len());
}

/// The stand-in for the compositor has no socket for watchers, so this test is one itself.
#[test]
fn a_screen_can_be_watched_live() {
    let computer = Computer::with_screens();
    computer.in_source("doma screen create one").ok();
    let list = computer.doma(&["screen", "list"]).ok().json();
    let sockets = Path::new(list[0]["wayland-display"].as_str().unwrap())
        .parent()
        .unwrap()
        .join("doma");
    fs::create_dir_all(&sockets).unwrap();
    let nobody = computer.doma(&["screen", "watch", "one"]);
    assert_eq!((nobody.exit, nobody.error().as_str()), (9, "unavailable"));
    let unknown = computer.doma(&["screen", "watch", "two"]);
    assert_eq!((unknown.exit, unknown.error().as_str()), (4, "not-found"));

    let listener = UnixListener::bind(sockets.join("watch.sock")).unwrap();
    let mut watch = computer
        .clean(env!("CARGO_BIN_EXE_doma"))
        .args(["screen", "watch", "one"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(watch.stdout.take().unwrap()).lines();
    let mut next = || -> Value { serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap() };
    let (stream, _) = listener.accept().unwrap();
    let mut answers = BufReader::new(stream.try_clone().unwrap()).lines();
    let mut memory = tempfile::tempfile().unwrap();
    let color = |memory: &mut fs::File, color: [u8; 3]| {
        use std::io::Seek;
        memory.rewind().unwrap();
        // The last byte of a pixel means nothing.
        let pixel = [color[0], color[1], color[2], 0];
        memory.write_all(&pixel.repeat(4 * 2)).unwrap();
    };
    color(&mut memory, [255, 0, 0]);
    tell(&stream, &json!({"type": "welcome", "version": 1}), None);
    let state = json!({"type": "state", "taken": false, "paused": true, "covered": false});
    tell(&stream, &state, None);
    let display = json!({"type": "display", "display": {"name": "HEADLESS-1", "scale": 1.0}, "width": 4, "height": 2});
    tell(&stream, &display, Some(&memory));
    tell(&stream, &json!({"type": "from-the-future"}), None);
    let picture = |frame: u64| json!({"type": "picture", "display": "HEADLESS-1", "frame": frame});
    tell(&stream, &picture(41), None);
    assert_eq!(next(), state);
    let shown = next();
    assert_eq!(shown["frame"], 41);
    let file = Path::new(shown["picture"].as_str().unwrap()).to_owned();
    let seen = || doma_screens::Picture::load(&file).unwrap();
    assert_eq!((seen().width, seen().height), (4, 2));
    assert_eq!(seen().pixel(3, 1), [255, 0, 0, 255]);
    // It asks for the next one only when it is done, and the same file has it.
    let answer = answers.next().unwrap().unwrap();
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer, json!({"type": "next", "display": "HEADLESS-1"}));
    color(&mut memory, [0, 0, 255]);
    tell(&stream, &picture(42), None);
    let again = next();
    assert_eq!(
        (&again["frame"], &again["picture"]),
        (&json!(42), &shown["picture"])
    );
    assert_eq!(seen().pixel(0, 0), [0, 0, 255, 255]);
    // It ends with the screen.
    answers.next().unwrap().unwrap();
    drop((answers, stream));
    assert!(watch.wait().unwrap().success());
}
