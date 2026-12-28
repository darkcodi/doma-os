//! Reads steps without letting a typo through. `buton = "right"` would otherwise be a click with the left button.

use crate::error::did_you_mean;
use crate::keys::{Chord, Modifier};
use crate::protocol::{Action, Display, Target, Until};
use serde_json::Value;
use std::time::Duration;

/// Nothing waits longer than this, whatever a step asks for.
pub const LONGEST_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// Every action by its name in `do`.
pub const ACTIONS: &[&str] = &[
    "run",
    "click",
    "open",
    "hover",
    "drag",
    "scroll",
    "type",
    "press",
    "invoke",
    "wait",
    "check",
    "settle",
    "tree",
    "windows",
    "capture",
    "reload-look",
    "set-displays",
    "leave-alone",
    "stats",
    "take-over",
    "hand-back",
    "pause",
    "resume",
    "quit",
];

impl Action {
    /// Its name in `do`.
    pub fn name(&self) -> &'static str {
        match self {
            Action::Run { .. } => "run",
            Action::Click { .. } => "click",
            Action::Open { .. } => "open",
            Action::Hover { .. } => "hover",
            Action::Drag { .. } => "drag",
            Action::Scroll { .. } => "scroll",
            Action::Type { .. } => "type",
            Action::Press { .. } => "press",
            Action::Invoke { .. } => "invoke",
            Action::Wait { .. } => "wait",
            Action::Check { .. } => "check",
            Action::Settle { .. } => "settle",
            Action::Tree { .. } => "tree",
            Action::Windows => "windows",
            Action::Capture { .. } => "capture",
            Action::ReloadLook => "reload-look",
            Action::SetDisplays { .. } => "set-displays",
            Action::LeaveAlone { .. } => "leave-alone",
            Action::Stats { .. } => "stats",
            Action::TakeOver => "take-over",
            Action::HandBack => "hand-back",
            Action::Pause => "pause",
            Action::Resume => "resume",
            Action::Quit => "quit",
        }
    }

    /// The controls it names.
    pub fn targets(&self) -> Vec<&Target> {
        match self {
            Action::Click { target, .. }
            | Action::Open { target }
            | Action::Hover { target }
            | Action::Scroll { target, .. }
            | Action::Invoke { target, .. }
            | Action::Wait { target, .. }
            | Action::Check { target, .. } => vec![target],
            Action::Drag { from, to, .. } => vec![from, to],
            Action::Type { target, .. } => target.iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Whether it changes anything on the screen. The owner taking over stops exactly these.
    pub fn acts(&self) -> bool {
        matches!(
            self,
            Action::Run { .. }
                | Action::Click { .. }
                | Action::Open { .. }
                | Action::Hover { .. }
                | Action::Drag { .. }
                | Action::Scroll { .. }
                | Action::Type { .. }
                | Action::Press { .. }
                | Action::Invoke { .. }
                | Action::ReloadLook
                | Action::SetDisplays { .. }
                | Action::LeaveAlone { .. }
        )
    }
}

/// Reads one step from JSON. The error is a full sentence without the place.
pub fn read_action(value: &Value) -> Result<Action, String> {
    let Some(fields) = value.as_object() else {
        return Err("A step is an object with the action in \"do\".".into());
    };
    let Some(name) = fields.get("do").and_then(Value::as_str) else {
        return Err("This step doesn't say what to do. Name the action in \"do\".".into());
    };
    if !ACTIONS.contains(&name) {
        return Err(format!(
            "There is no action \"{name}\".{}",
            did_you_mean(name, ACTIONS.iter().copied())
        ));
    }
    let action: Action =
        serde_json::from_value(value.clone()).map_err(|e| in_plain_words(name, &e.to_string()))?;
    let understood = serde_json::to_value(&action).map_err(|e| e.to_string())?;
    if let Some((key, siblings)) = unknown_key(value, &understood) {
        return Err(format!(
            "Unknown key \"{key}\" in \"{name}\".{}",
            did_you_mean(&key, siblings.iter().map(String::as_str))
        ));
    }
    check_action(&action)?;
    Ok(action)
}

fn in_plain_words(action: &str, error: &str) -> String {
    let quoted = |text: &str| text.split('`').nth(1).map(str::to_owned);
    match quoted(error) {
        Some(field) if error.starts_with("missing field") => {
            format!("\"{action}\" needs \"{field}\".")
        }
        _ => format!("\"{action}\" can't be read: {}.", error.replace('`', "\"")),
    }
}

/// The first key in `given` that `understood` doesn't have, with the ones that would have been right.
pub(crate) fn unknown_key(given: &Value, understood: &Value) -> Option<(String, Vec<String>)> {
    match (given, understood) {
        (Value::Object(given), Value::Object(understood)) => {
            for (key, value) in given {
                let Some(same) = understood.get(key) else {
                    let known = understood
                        .keys()
                        .filter(|k| !given.contains_key(*k))
                        .cloned()
                        .collect();
                    return Some((key.clone(), known));
                };
                if let Some(found) = unknown_key(value, same) {
                    return Some(found);
                }
            }
            None
        }
        (Value::Array(given), Value::Array(understood)) => given
            .iter()
            .zip(understood)
            .find_map(|(a, b)| unknown_key(a, b)),
        _ => None,
    }
}

/// What can be said about a step without a screen. Cases are checked with this before anything starts.
pub fn check_action(action: &Action) -> Result<(), String> {
    for target in action.targets() {
        check_target(target)?;
    }
    match action {
        Action::Run { command, .. } => match command.first() {
            Some(program) if !program.is_empty() => Ok(()),
            _ => Err("Name the program to run.".into()),
        },
        Action::Click { count, held, .. } => {
            if !(1..=3).contains(&count.unwrap_or(1)) {
                return Err("A click has a count of 1, 2 or 3.".into());
            }
            Modifier::list(held).map(drop)
        }
        Action::Drag { held, .. } => Modifier::list(held).map(drop),
        Action::Press { keys } => keys.parse::<Chord>().map(drop),
        Action::Type { text, .. } if text.is_empty() => Err("There is no text to type.".into()),
        Action::Scroll { dx, dy, .. } => {
            if !dx.is_finite() || !dy.is_finite() || (*dx == 0.0 && *dy == 0.0) {
                return Err("Scrolling needs a distance in \"dx\" or \"dy\".".into());
            }
            Ok(())
        }
        Action::Invoke { action, .. } if action.is_empty() => {
            Err("Name the control's action, such as \"click\".".into())
        }
        Action::Wait { until, .. } | Action::Check { until, .. } => check_until(until),
        Action::Capture {
            region: Some(region),
            ..
        } => {
            let sizes = [region.x, region.y, region.width, region.height];
            if sizes.iter().any(|n| !n.is_finite()) || region.width <= 0.0 || region.height <= 0.0 {
                return Err("The region to capture has no size.".into());
            }
            Ok(())
        }
        Action::Stats { for_ms: 0 } => {
            Err("Say how long to measure, such as \"for-ms\": 10000.".into())
        }
        Action::SetDisplays { displays } => check_displays(displays),
        Action::LeaveAlone { minutes: 0 } => {
            Err("Say for how long, such as \"minutes\": 5.".into())
        }
        _ => Ok(()),
    }
}

fn check_target(target: &Target) -> Result<(), String> {
    let Target {
        window,
        id,
        role,
        name,
        at,
        seen: _,
    } = target;
    if [window, id, role, name].iter().all(|part| part.is_none()) && at.is_none() {
        return Err(
            "This step names no control. Give its ID, its role and name, or a window.".into(),
        );
    }
    if let Some((x, y)) = at
        && !(x.is_finite() && y.is_finite())
    {
        return Err("\"at\" needs two numbers.".into());
    }
    if window.as_deref() == Some("") || id.as_deref() == Some("") || role.as_deref() == Some("") {
        return Err("The window, ID and role of a control can't be empty. Leave them out.".into());
    }
    Ok(())
}

fn check_until(until: &Until) -> Result<(), String> {
    let others = Until {
        gone: false,
        ..until.clone()
    };
    if until.gone && others != Until::default() {
        return Err("A control that is gone has no other state. Use \"gone\" on its own.".into());
    }
    Ok(())
}

/// Checks displays before the compositor sees them.
pub fn check_displays(displays: &[Display]) -> Result<(), String> {
    if displays.is_empty() {
        return Err("A screen needs at least one display.".into());
    }
    for (i, d) in displays.iter().enumerate() {
        let name = &d.name;
        if name.is_empty() {
            return Err("Every display needs a name, such as \"HEADLESS-1\".".into());
        }
        if displays[..i].iter().any(|other| other.name == *name) {
            return Err(format!("Two displays are called \"{name}\"."));
        }
        if !(1..=16384).contains(&d.width) || !(1..=16384).contains(&d.height) {
            return Err(format!(
                "{name} can't be {}x{}. Each side has 1 to 16384 pixels.",
                d.width, d.height
            ));
        }
        if !(0.5..=8.0).contains(&d.scale) {
            return Err(format!(
                "{name} can't have a scale of {}. Use 0.5 to 8.",
                d.scale
            ));
        }
        if ![0, 90, 180, 270].contains(&d.rotation) {
            return Err(format!(
                "{name} can't be turned by {} degrees. Use 0, 90, 180 or 270.",
                d.rotation
            ));
        }
        if !(1_000..=1_000_000).contains(&d.refresh) {
            return Err(format!(
                "{name} can't refresh at {} mHz. 60 Hz is 60000.",
                d.refresh
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Button, Rect};
    use serde_json::json;

    fn every_action() -> Vec<Action> {
        let target = Target {
            id: Some("explorer.persistence".into()),
            ..Target::default()
        };
        vec![
            Action::Run {
                command: vec!["explorer".into()],
                wait_ready: true,
            },
            Action::Click {
                target: target.clone(),
                button: Button::Right,
                count: Some(1),
                held: vec!["Ctrl".into()],
            },
            Action::Open {
                target: target.clone(),
            },
            Action::Hover {
                target: target.clone(),
            },
            Action::Drag {
                from: target.clone(),
                to: target.clone(),
                held: vec![],
            },
            Action::Scroll {
                target: target.clone(),
                dx: 0.0,
                dy: 1.0,
            },
            Action::Type {
                text: "a".into(),
                target: None,
            },
            Action::Press {
                keys: "Super".into(),
            },
            Action::Invoke {
                target: target.clone(),
                action: "click".into(),
                value: None,
            },
            Action::Wait {
                target: target.clone(),
                until: Until::default(),
                timeout_ms: 1,
            },
            Action::Check {
                target,
                until: Until::default(),
            },
            Action::Settle {
                quiet_ms: 1,
                timeout_ms: 1,
            },
            Action::Tree { window: None },
            Action::Windows,
            Action::Capture {
                window: None,
                region: Some(Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                }),
                out: None,
            },
            Action::ReloadLook,
            Action::SetDisplays {
                displays: vec![Display::default()],
            },
            Action::LeaveAlone { minutes: 5 },
            Action::Stats { for_ms: 1 },
            Action::TakeOver,
            Action::HandBack,
            Action::Pause,
            Action::Resume,
            Action::Quit,
        ]
    }

    #[test]
    fn every_action_has_its_name_and_reads_back() {
        let all = every_action();
        let names: Vec<_> = all.iter().map(Action::name).collect();
        assert_eq!(names, ACTIONS);
        for action in all {
            let json = serde_json::to_value(&action).unwrap();
            assert_eq!(json["do"], action.name());
            assert_eq!(read_action(&json), Ok(action));
        }
    }

    #[test]
    fn typos_never_go_unnoticed() {
        for (step, says) in [
            (
                json!({"do": "click", "target": {"id": "a"}, "buton": "right"}),
                "Unknown key \"buton\" in \"click\". Did you mean \"button\"?",
            ),
            (
                json!({"do": "click", "target": {"naem": "Sample"}}),
                "Unknown key \"naem\" in \"click\". Did you mean \"name\"?",
            ),
            (
                json!({"do": "clik", "target": {"id": "a"}}),
                "There is no action \"clik\". Did you mean \"click\"?",
            ),
            (
                json!({"do": "wait", "target": {"id": "a"}}),
                "\"wait\" needs \"timeout-ms\".",
            ),
            (
                json!({"do": "set-displays", "displays": [{"scal": 2.0}]}),
                "Unknown key \"scal\" in \"set-displays\". Did you mean \"scale\"?",
            ),
            (
                json!({"target": {"id": "a"}}),
                "This step doesn't say what to do. Name the action in \"do\".",
            ),
            (
                json!("click"),
                "A step is an object with the action in \"do\".",
            ),
        ] {
            assert_eq!(read_action(&step).unwrap_err(), says, "{step}");
        }
        let wrong_type = read_action(&json!({"do": "settle", "quiet-ms": "x", "timeout-ms": 1}));
        assert!(
            wrong_type
                .unwrap_err()
                .starts_with("\"settle\" can't be read")
        );
    }

    #[test]
    fn steps_that_can_never_work_are_refused_before_they_run() {
        for step in [
            json!({"do": "click", "target": {}}),
            json!({"do": "click", "target": {"id": ""}}),
            json!({"do": "click", "target": {"id": "a"}, "count": 0}),
            json!({"do": "click", "target": {"id": "a"}, "held": ["B"]}),
            json!({"do": "press", "keys": "Super+Nope"}),
            json!({"do": "run", "command": []}),
            json!({"do": "type", "text": ""}),
            json!({"do": "scroll", "target": {"id": "a"}, "dx": 0, "dy": 0}),
            json!({"do": "stats", "for-ms": 0}),
            json!({"do": "wait", "target": {"id": "a"}, "until": {"gone": true, "value": "x"}, "timeout-ms": 1}),
            json!({"do": "capture", "region": {"x": 0, "y": 0, "width": 0, "height": 5}}),
            json!({"do": "set-displays", "displays": []}),
            json!({"do": "set-displays", "displays": [{}, {}]}),
            json!({"do": "set-displays", "displays": [{"width": 0}]}),
            json!({"do": "set-displays", "displays": [{"scale": 0.0}]}),
            json!({"do": "set-displays", "displays": [{"rotation": 45}]}),
        ] {
            assert!(read_action(&step).is_err(), "{step}");
        }
    }

    #[test]
    fn whole_numbers_do_for_places_and_distances() {
        let step = json!({"do": "click", "target": {"at": [10, 20]}});
        let Ok(Action::Click { target, .. }) = read_action(&step) else {
            panic!("{step}")
        };
        assert_eq!(target.at, Some((10.0, 20.0)));
    }
}
