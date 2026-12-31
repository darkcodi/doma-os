//! Every line reads and writes as documented, and nothing that a newer program sends breaks an older one.

use doma_desktop::*;
use doma_session_manager::handover;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::fmt::Debug;

const TREE: &str = r#"{"id":"explorer.item.Sample","role":"folder","name":"Sample","bounds":{"x":8.0,"y":52.0,"width":120.0,"height":20.0},"focused":true,"disabled":false,"selected":true,"actions":["open","focus","show-context-menu"]}"#;
const WINDOW: &str = r#"{"id":7,"app":"explorer","title":"Home","bounds":{"x":0.0,"y":24.0,"width":640.0,"height":420.0},"title-bar":{"x":0.0,"y":5.0,"width":640.0,"height":19.0},"active":true,"visible":true,"pid":4711,"has-tree":true}"#;
const DISPLAY: &str = r#"{"name":"Dell U2723QE 7J2K","on":true,"x":0,"y":0,"width":3840,"height":2160,"refresh":60000,"scale":1.5,"rotation":0}"#;

fn to_compositor() -> Vec<String> {
    let mut lines: Vec<String> = [
        r#"{"type":"hello","version":1,"app":"explorer","build":"3f2a"}"#,
        r#"{"type":"done","request":4,"ok":true}"#,
        r#"{"type":"done","request":7,"ok":true,"result":{"differing-pixels":0,"largest-difference":0}}"#,
        r#"{"type":"done","request":5,"ok":false,"code":"disabled","message":"This can't be used right now."}"#,
        r#"{"type":"watch","what":["windows","super","shortcuts","lock","displays"]}"#,
        r#"{"type":"window","id":7,"do":"activate"}"#,
        r#"{"type":"window-menu","id":7}"#,
        r#"{"type":"window-menu","id":7,"pinned":false}"#,
        r#"{"type":"window","id":7,"do":"close"}"#,
        r#"{"type":"window","id":7,"do":"maximize"}"#,
        r#"{"type":"window","id":7,"do":"restore"}"#,
        r#"{"type":"own-window","window":"~","do":"minimize"}"#,
        r#"{"type":"runs","window":"main","pid":4711}"#,
        r#"{"type":"runs","window":"main"}"#,
        r#"{"type":"toggle-desktop"}"#,
        r#"{"type":"set-layout","layout":1}"#,
        r#"{"type":"commands","request":5,"id":7}"#,
        r#"{"type":"run-command","id":7,"command":"explorer.new-folder"}"#,
        r#"{"type":"set-shortcuts","list":[{"id":"Super+B","keys":"Super+B"}]}"#,
        r#"{"type":"keep-displays","request":4}"#,
        r#"{"type":"drop-displays","request":4}"#,
        r#"{"type":"frame","window":"preview","style":"preview","label":"Preview"}"#,
        r#"{"type":"frame","pid":4711,"style":"preview","label":"Preview"}"#,
        r#"{"type":"token","request":5,"app":"blender"}"#,
        r#"{"type":"lock","request":3}"#,
        r#"{"type":"preview","request":3}"#,
        r#"{"type":"look","request":3}"#,
        r#"{"type":"proven","request":4,"number":"5e0c"}"#,
        r#"{"type":"lock-screen","pid":4711}"#,
        r#"{"type":"night-light","warmth":3400}"#,
        r#"{"type":"night-light"}"#,
        r#"{"type":"set-keyboard","layouts":"us,de","variants":"intl,"}"#,
        r#"{"type":"touchpad"}"#,
        r#"{"type":"away","picture":300,"password":600,"displays-off":900,"sleep":1800}"#,
        r#"{"type":"away","password":600,"after-sleep":true}"#,
        r#"{"type":"away"}"#,
        r#"{"type":"keep-awake","displays":false,"sleep":true}"#,
        r#"{"type":"set-pointing","left-handed":true,"double-click":650,"one-click":true,"mouse-speed":-3,"mouse-acceleration":false,"reverse-wheel":true,"touchpad":false,"touchpad-off-with-mouse":true,"quiet-while-typing":false,"touchpad-speed":4,"tap":false,"two-finger-press":true,"page-follows-fingers":false,"trackpoint":false,"trackpoint-speed":10,"trackpoint-scrolls":false}"#,
        r#"{"type":"touchpad","on":true}"#,
    ]
    .map(str::to_owned)
    .into();
    lines.push(format!(r#"{{"type":"tree","window":"~","root":{TREE}}}"#));
    lines.push(format!(
        r#"{{"type":"set-displays","request":2,"displays":[{DISPLAY}]}}"#
    ));
    lines.push(format!(
        r#"{{"type":"try-displays","request":3,"displays":[{DISPLAY}],"seconds":15}}"#
    ));
    lines
}

fn to_program() -> Vec<String> {
    let mut lines: Vec<String> = [
        r#"{"type":"welcome","version":1,"build":"3f2a","screen":"files-test"}"#,
        r#"{"type":"welcome","version":1,"build":"3f2a","screen":null}"#,
        r#"{"type":"describe","on":true}"#,
        r#"{"type":"sync","request":4}"#,
        r#"{"type":"idle","request":6}"#,
        r#"{"type":"invoke","request":5,"window":"~","id":"explorer.list","action":"scroll-into-view","value":"Sample"}"#,
        r#"{"type":"invoke","request":5,"window":"~","id":"explorer.back","action":"click"}"#,
        r#"{"type":"commands","request":5,"window":"~"}"#,
        r#"{"type":"done","request":5,"ok":true,"result":{"list":[{"id":"explorer.new-folder","name":"New folder","menu":"File","keys":"Alt+N"}]}}"#,
        r#"{"type":"repaint","request":7,"window":"~"}"#,
        r#"{"type":"seen","list":[{"app":"terminal","pid":7,"sight":"front","runs":9},{"app":"steam","sight":"part"},{"app":"mpv","pid":8,"sight":"hidden"}]}"#,
        r#"{"type":"counts","request":8}"#,
        r#"{"type":"save","request":10}"#,
        r#"{"type":"reload-look","request":11}"#,
        r#"{"type":"done","request":5,"ok":true,"result":{"token":"abc"}}"#,
        r#"{"type":"window-closed","id":7}"#,
        r#"{"type":"pin-app","id":7,"pinned":true}"#,
        r#"{"type":"super"}"#,
        r#"{"type":"shortcut","id":"Super+B"}"#,
        r#"{"type":"touchpad","on":false}"#,
        r#"{"type":"clicks","double-click":400,"one-click":false}"#,
        r#"{"type":"lock","state":"open"}"#,
        r#"{"type":"lock","state":"covered"}"#,
        r#"{"type":"lock","state":"locked"}"#,
        r#"{"type":"lock","state":"abandoned"}"#,
        r#"{"type":"lock","state":"picture"}"#,
        r#"{"type":"away","picture":true,"displays-off":false}"#,
        r#"{"type":"away","picture":false,"displays-off":true,"unused":true}"#,
        r#"{"type":"sleep"}"#,
        r#"{"type":"lock-screen-stuck","pid":4711}"#,
        r#"{"type":"leave","how":"sign-out"}"#,
    ]
    .map(str::to_owned)
    .into();
    lines.push(format!(r#"{{"type":"windows","list":[{WINDOW}]}}"#));
    lines.push(format!(r#"{{"type":"window-changed","window":{WINDOW}}}"#));
    lines.push(format!(
        r#"{{"type":"displays","list":[{DISPLAY}],"unconfirmed":true,"seconds":15}}"#
    ));
    lines.push(format!(
        r#"{{"type":"displays","list":[{DISPLAY}],"unconfirmed":false,"screens":[{{"name":"DP-2","title":"Studio 27","modes":[{{"width":2560,"height":1440,"refresh":144000}}]}}]}}"#
    ));
    lines
}

/// Whether everything in `part` is also in `whole`. The types of windows and trees get new fields now and then.
fn holds(whole: &Value, part: &Value) -> bool {
    match (whole, part) {
        (Value::Object(whole), Value::Object(part)) => part
            .iter()
            .all(|(key, part)| whole.get(key).is_some_and(|whole| holds(whole, part))),
        (Value::Array(whole), Value::Array(part)) => {
            whole.len() == part.len()
                && whole
                    .iter()
                    .zip(part)
                    .all(|(whole, part)| holds(whole, part))
        }
        _ => whole == part,
    }
}

/// Reads a line, writes it, and looks whether anything got lost.
fn survives<T: Serialize + DeserializeOwned + PartialEq + Debug>(line: &str, unknown: &T) {
    let read: T = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e} in {line}"));
    assert_ne!(read, *unknown, "nobody knows {line}");
    let written = serde_json::to_string(&read).unwrap();
    let as_value = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    assert!(
        holds(&as_value(&written), &as_value(line)),
        "{line}\nbecame\n{written}"
    );
    assert_eq!(serde_json::from_str::<T>(&written).unwrap(), read);
}

#[test]
fn every_line_survives_a_round_trip() {
    for line in to_compositor() {
        survives(&line, &ToCompositor::Unknown);
    }
    for line in to_program() {
        survives(&line, &ToProgram::Unknown);
    }
}

/// `request` finds the number in exactly the lines that are questions.
#[test]
fn questions_know_their_number() {
    let number = |line: &str| {
        let line: Value = serde_json::from_str(line).unwrap();
        (line["type"] != "done")
            .then(|| line["request"].as_u64())
            .flatten()
    };
    for line in to_compositor() {
        let read: ToCompositor = serde_json::from_str(&line).unwrap();
        assert_eq!(read.request(), number(&line), "{line}");
    }
    for line in to_program() {
        let read: ToProgram = serde_json::from_str(&line).unwrap();
        assert_eq!(read.request(), number(&line), "{line}");
    }
}

#[test]
fn lines_of_a_newer_program_break_nothing() {
    let read = |line: &str| serde_json::from_str::<ToCompositor>(line).unwrap();
    assert_eq!(
        read(r#"{"type":"dance","request":9,"with":[{"a":1}]}"#),
        ToCompositor::Unknown
    );
    assert_eq!(
        read(r#"{"type":"lock","request":3,"because":"lid"}"#),
        ToCompositor::Lock { request: 3 }
    );
    assert_eq!(
        read(r#"{"type":"watch","what":["windows","weather"]}"#),
        ToCompositor::Watch {
            what: vec![Topic::Windows, Topic::Unknown]
        }
    );
    assert_eq!(
        read(r#"{"type":"window","id":7,"do":"shake","times":3}"#),
        ToCompositor::Window {
            id: 7,
            action: WindowAction::Unknown
        }
    );

    let read = |line: &str| serde_json::from_str::<ToProgram>(line).unwrap();
    assert_eq!(read(r#"{"type":"dance"}"#), ToProgram::Unknown);
    // An unknown state must never read as open.
    let ToProgram::Lock { state } = read(r#"{"type":"lock","state":"dimmed"}"#) else {
        panic!("not a lock line");
    };
    assert!(state.is_covered());
}

/// The profile refuses a word it doesn't know, because a person may have mistyped it. Here it only is from a newer build.
#[test]
fn a_display_may_say_more_than_this_build_knows() {
    let newer = DISPLAY.replace(r#""on":true"#, r#""on":true,"hdr":true"#);
    let known: Display = serde_json::from_str(DISPLAY).unwrap();
    let read = |line: String| serde_json::from_str::<ToCompositor>(&line).unwrap();
    assert_eq!(
        read(format!(
            r#"{{"type":"set-displays","request":2,"displays":[{newer}]}}"#
        )),
        ToCompositor::SetDisplays {
            request: 2,
            displays: vec![known.clone()],
            projection: None
        }
    );
    assert_eq!(
        read(format!(
            r#"{{"type":"try-displays","request":3,"displays":[{newer}],"seconds":15}}"#
        )),
        ToCompositor::TryDisplays {
            request: 3,
            displays: vec![known.clone()],
            seconds: 15
        }
    );
    let line = format!(r#"{{"type":"displays","list":[{newer}]}}"#);
    let ToProgram::Displays { list, .. } = serde_json::from_str(&line).unwrap() else {
        panic!("not a list of displays");
    };
    assert_eq!(list, [known]);
    // What may be left out in the profile may be left out here.
    let short = r#"{"name":"A","x":0,"y":0,"width":800,"height":600,"refresh":60000}"#;
    assert_eq!(
        read(format!(
            r#"{{"type":"set-displays","request":2,"displays":[{short}]}}"#
        )),
        ToCompositor::SetDisplays {
            request: 2,
            displays: vec![serde_json::from_str(short).unwrap()],
            projection: None
        }
    );
}

/// Nobody can send a line that has no meaning.
#[test]
fn unknown_lines_are_never_written() {
    assert!(serde_json::to_string(&ToCompositor::Unknown).is_err());
    assert!(serde_json::to_string(&ToProgram::Unknown).is_err());
}

#[test]
fn an_answer_is_a_result_or_a_reason() {
    let done = Done::new(4, Ok(()));
    assert_eq!(
        serde_json::to_value(&done).unwrap(),
        json!({"request": 4, "ok": true})
    );
    assert_eq!(done.into_result(), Ok(Value::Null));

    let counts = Counts {
        wakeups: 3,
        views: 1,
        layouts: 1,
        frames: 1,
        damaged_pixels: 4180,
    };
    let done = Done::new(8, Ok(counts));
    assert_eq!(
        done.result,
        Some(json!({"wakeups": 3, "views": 1, "layouts": 1, "frames": 1, "damaged-pixels": 4180}))
    );
    assert_eq!(
        serde_json::from_value::<Counts>(done.into_result().unwrap()).unwrap(),
        counts
    );

    let refusal = Refusal::new(code::DISABLED, "Keep is off for this folder.");
    let done = Done::new(5, Err::<(), _>(refusal.clone()));
    assert_eq!(done.into_result(), Err(refusal));
    // Whoever says no without a reason still gets understood.
    let done: Done = serde_json::from_str(r#"{"request":5,"ok":false}"#).unwrap();
    assert_eq!(done.into_result().unwrap_err().code, code::FAILED);
}

/// The session manager has its own copy of its lines, because it outlives builds. Both have to mean the same.
#[test]
fn the_session_manager_speaks_the_same() {
    let mut theirs = 0;
    for line in to_compositor() {
        let read: handover::ToCompositor = serde_json::from_str(&line).unwrap();
        if read == handover::ToCompositor::Unknown {
            continue;
        }
        // It may leave out what it has no use for, but what it writes has to mean the same here.
        let written = serde_json::to_value(&read).unwrap();
        assert!(
            holds(&serde_json::from_str(&line).unwrap(), &written),
            "{line}\nbecame\n{written}"
        );
        let here: ToCompositor = serde_json::from_value(written).unwrap();
        assert_ne!(here, ToCompositor::Unknown, "{line}");
        theirs += 1;
    }
    assert!(theirs >= 7, "only {theirs} of its lines are known here");

    let mut theirs = 0;
    for line in to_program() {
        let ours: ToProgram = serde_json::from_str(&line).unwrap();
        let read: handover::FromCompositor = serde_json::from_str(&line).unwrap();
        match (read, ours) {
            (handover::FromCompositor::Unknown, _) => continue,
            (handover::FromCompositor::Lock { state: there }, ToProgram::Lock { state: here }) => {
                assert_eq!(there.is_covered(), here.is_covered());
                assert_eq!(
                    serde_json::to_value(there).unwrap(),
                    serde_json::to_value(here).unwrap()
                );
            }
            (
                handover::FromCompositor::Shortcut { id: there },
                ToProgram::Shortcut { id: here },
            ) => {
                assert_eq!(there, here);
            }
            (
                handover::FromCompositor::Touchpad { on: there },
                ToProgram::Touchpad { on: here },
            ) => assert_eq!(there, here),
            (handover::FromCompositor::Sleep, ToProgram::Sleep) => {}
            (
                handover::FromCompositor::LockScreenStuck { pid: there },
                ToProgram::LockScreenStuck { pid: here },
            ) => assert_eq!(there, here),
            (handover::FromCompositor::Leave { how: there }, ToProgram::Leave { how: here }) => {
                assert_eq!(there, here);
            }
            (
                handover::FromCompositor::Done {
                    request,
                    ok,
                    result,
                    ..
                },
                ToProgram::Done(here),
            ) => {
                assert_eq!((request, ok, result), (here.request, here.ok, here.result));
            }
            (there, here) => panic!("{there:?} here is {here:?}"),
        }
        theirs += 1;
    }
    assert!(theirs >= 7, "only {theirs} of its lines are known here");
}

/// What only the process that started the compositor may send: as `HANDOVER.md` marks it, and what comes from the profile.
#[test]
fn some_lines_are_only_for_the_session_manager() {
    for line in to_compositor() {
        let read: ToCompositor = serde_json::from_str(&line).unwrap();
        let kind = serde_json::to_value(&read).unwrap()["type"]
            .as_str()
            .unwrap()
            .to_owned();
        let starred = [
            "set-shortcuts",
            "set-displays",
            "lock",
            "preview",
            "lock-screen",
            "token",
            "night-light",
            "set-keyboard",
            "touchpad",
            "set-pointing",
            "away",
            "keep-awake",
        ];
        assert_eq!(read.is_for_session(), starred.contains(&&*kind), "{line}");
    }
}

/// What a newer build shows on several displays doesn't cost what this one knows.
#[test]
fn a_way_to_use_several_displays_that_nobody_knows_is_left_out() {
    let line = r#"{"type":"set-displays","request":1,"displays":[],"projection":{"a + b":"duplicate","a + c":"in-a-circle"}}"#;
    let ToCompositor::SetDisplays { projection, .. } = serde_json::from_str(line).unwrap() else {
        panic!("not about displays");
    };
    let known = [("a + b".to_owned(), doma_profile::Projection::Duplicate)];
    assert_eq!(projection, Some(known.into()));
}
