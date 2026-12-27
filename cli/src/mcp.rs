//! `doma screen mcp`: the same API as a tool for agents that speak the Model Context Protocol. One JSON-RPC message per
//! line, on stdin and stdout.
//!
//! It adds nothing to `doma screen` and keeps nothing to itself: a screen made here can be used from a terminal as well.

use crate::builds;
use crate::error::{Error, Result};
use crate::output::{Said, line};
use crate::screen;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use doma_screens::Screens;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::io::BufRead;

/// The versions of the protocol in which nothing here is different. The newest is offered to whoever knows none of them.
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const HOW: &str = "Virtual screens of Doma, each with a home folder, a message bus and a compositor of its own. \
Nothing on them can reach the person's desktop. Make a screen, run an app on it, look at its controls with the step \
\"tree\", act on them by ID or by role and name, and wait for what should come of it. Destroy the screen at the end.";

const STEPS: &str = "Does steps in order and stops at the first that fails. The answer has one result for each step that ran, \
and the failure with controls that nearly matched. A target is {\"id\"} or {\"role\", \"name\"}, both with an optional \
\"window\" such as \"explorer\", or {\"at\": [x, y]} for apps that describe nothing. Steps: \
{\"do\":\"run\",\"command\":[\"explorer\"],\"wait-ready\":true}, {\"do\":\"tree\",\"window\":\"explorer\"}, {\"do\":\"windows\"}, \
{\"do\":\"click\",\"target\":T,\"button\":\"right\"}, {\"do\":\"open\",\"target\":T} (a double-click), {\"do\":\"hover\",\"target\":T}, \
{\"do\":\"drag\",\"from\":T,\"to\":T}, {\"do\":\"scroll\",\"target\":T,\"dx\":0,\"dy\":200}, {\"do\":\"type\",\"text\":\"…\",\"target\":T}, \
{\"do\":\"press\",\"keys\":\"Super+B\"}, {\"do\":\"invoke\",\"target\":T,\"action\":\"set-value\",\"value\":\"…\"}, \
{\"do\":\"wait\",\"target\":T,\"until\":{\"value\":\"persistent\"},\"timeout-ms\":10000}, \
{\"do\":\"check\",\"target\":T,\"until\":{\"focused\":true}}, {\"do\":\"settle\",\"quiet-ms\":200,\"timeout-ms\":10000}, \
{\"do\":\"capture\",\"window\":\"explorer\"}, {\"do\":\"stats\",\"for-ms\":10000}, \
{\"do\":\"leave-alone\",\"minutes\":5} (as if nobody had touched the computer for so long).";

#[derive(Debug, Deserialize)]
struct Message {
    /// Missing in a notification, which nobody answers.
    id: Option<Value>,
    #[serde(default)]
    method: String,
    #[serde(default)]
    params: Value,
}

/// Answers until the client hangs up.
pub fn serve(options: &builds::Options) -> Result<Said> {
    for text in std::io::stdin().lock().lines() {
        let text = text.map_err(Error::reading("The input".as_ref()))?;
        if text.trim().is_empty() {
            continue;
        }
        let message: Message = match serde_json::from_str(&text) {
            Ok(message) => message,
            Err(error) => {
                line(&failure(
                    &Value::Null,
                    -32700,
                    &format!("This isn't a message: {error}."),
                ));
                continue;
            }
        };
        let Some(id) = message.id else { continue };
        line(&match message.method.as_str() {
            "initialize" => success(&id, &hello(&message.params)),
            "ping" => success(&id, &json!({})),
            "tools/list" => success(&id, &json!({"tools": tools()})),
            "tools/call" => call(&id, &message.params, options),
            other => failure(&id, -32601, &format!("There is no method {other}.")),
        });
    }
    Ok(Said::nothing())
}

fn success(id: &Value, result: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn failure(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn hello(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or_default();
    let version = VERSIONS
        .iter()
        .find(|v| **v == asked)
        .unwrap_or(&VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "doma-screen", "title": "Doma's virtual screens", "version": env!("CARGO_PKG_VERSION")},
        "instructions": HOW,
    })
}

fn tools() -> Value {
    let text = |about: &str| json!({"type": "string", "description": about});
    let name = text("The name of the screen: up to 32 small letters, digits and hyphens");
    let tool = |name: &str, about: &str, fields: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": about,
            "inputSchema": {"type": "object", "properties": fields, "required": required, "additionalProperties": false},
        })
    };
    json!([
        tool(
            "screen_create",
            "Makes a virtual screen and waits until it answers.",
            json!({
                "name": name,
                "fixture": text("What is in its home folder: the name of a folder in tests/fixtures, such as temporary-home. Nothing, unless given"),
                "size": text("Such as 1440x900"),
                "scale": {"type": "number"},
            }),
            &["name"],
        ),
        tool(
            "screen_list",
            "All screens, with their folders and whether they are running.",
            json!({}),
            &[]
        ),
        tool(
            "screen_do",
            STEPS,
            json!({"name": name, "steps": {"type": "array", "items": {"type": "object"}, "minItems": 1}}),
            &["name", "steps"],
        ),
        tool(
            "screen_diff",
            "What the programs on a screen have changed in its profile, as a diff and as a list of settings.",
            json!({"name": name}),
            &["name"],
        ),
        tool(
            "screen_destroy",
            "Ends everything on a screen and removes its files.",
            json!({"name": name}),
            &["name"],
        ),
    ])
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Given {
    name: String,
    fixture: Option<String>,
    size: Option<String>,
    scale: Option<f64>,
    steps: Vec<Value>,
}

fn call(id: &Value, params: &Value, options: &builds::Options) -> Value {
    let tool = params["name"].as_str().unwrap_or_default();
    let given = match &params["arguments"] {
        Value::Null => Ok(Given::default()),
        given => serde_json::from_value::<Given>(given.clone()),
    };
    let given = match given {
        Ok(given) => given,
        Err(error) => {
            return failure(
                id,
                -32602,
                &format!("{tool} can't be used like this: {error}."),
            );
        }
    };
    let done = match tool {
        "screen_create" => {
            let size = given.size.as_deref();
            let made = screen::create(
                &given.name,
                given.fixture.as_deref(),
                size,
                given.scale,
                options,
            );
            made.map(|info| (json!(info), false))
        }
        "screen_list" => list(),
        "screen_do" => screen::steps_on(&given.name, &given.steps)
            .map(|reply| (serde_json::to_value(&reply).unwrap_or_default(), !reply.ok)),
        "screen_diff" => diff(&given.name),
        "screen_destroy" => screen::destroy(&given.name).map(|()| (json!({"ok": true}), false)),
        other => return failure(id, -32602, &format!("There is no tool {other}.")),
    };
    // What went wrong on a screen is something the agent should read, and no failure of the protocol.
    let (answer, wrong) = done.unwrap_or_else(|error| (error.json(), true));
    let mut content = vec![json!({"type": "text", "text": answer.to_string()})];
    content.extend(pictures(&answer));
    success(id, &json!({"content": content, "isError": wrong}))
}

fn list() -> Result<(Value, bool)> {
    let screens = Screens::of_this_user()?.list()?;
    Ok((json!(screens), false))
}

fn diff(name: &str) -> Result<(Value, bool)> {
    let changes = screen::open(name)?.profile_changes()?;
    Ok((json!(changes), false))
}

/// The pictures that steps have taken, to look at.
fn pictures(answer: &Value) -> Vec<Value> {
    let taken = answer["results"].as_array().into_iter().flatten();
    let failed = &answer["failure"]["picture"];
    let paths = taken.map(|result| &result["picture"]).chain([failed]);
    paths
        .filter_map(Value::as_str)
        .filter_map(|path| fs::read(path).ok())
        .map(|bytes| json!({"type": "image", "mimeType": "image/png", "data": STANDARD.encode(bytes)}))
        .collect()
}
