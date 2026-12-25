//! A list of everything the stand-ins were asked, in `fake-calls.jsonl` beside Doma's other state. A test reads there what
//! would have reached a program that runs as root.

use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use zbus::DBusError;

#[derive(Debug, Clone)]
pub struct Calls {
    helper: &'static str,
    path: PathBuf,
}

impl Calls {
    pub fn new(helper: &'static str, state: &std::path::Path) -> Calls {
        Calls {
            helper,
            path: state.join("fake-calls.jsonl"),
        }
    }

    /// Notes a call once its answer is known, and hands the answer on.
    pub fn note<T: serde::Serialize>(
        &self,
        call: &str,
        arguments: Value,
        answer: Result<T, doma_bus::Error>,
    ) -> Result<T, doma_bus::Error> {
        let (said, error) = match &answer {
            Ok(answer) => (json!(answer), Value::Null),
            Err(e) => (
                Value::Null,
                json!({"name": e.name().as_str(), "text": e.description().unwrap_or_default()}),
            ),
        };
        self.write(&json!({
            "time": jiff::Timestamp::now().to_string(),
            "helper": self.helper,
            "call": call,
            "arguments": arguments,
            "answer": said,
            "error": error,
        }));
        answer
    }

    fn write(&self, line: &Value) {
        let write = || {
            if let Some(folder) = self.path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            // In one piece, because several stand-ins write here.
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?
                .write_all(format!("{line}\n").as_bytes())
        };
        if let Err(e) = write() {
            eprintln!("{} can't be written: {e}", self.path.display());
        }
    }
}
