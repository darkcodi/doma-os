//! What is known of windows that are closed.

use serde_json::{Value, json};

/// A program that opens a window for every folder closes many. The ones that were closed long ago are forgotten first.
const MOST: usize = 500;

/// The one that was closed last is at the end.
#[derive(Default)]
pub(super) struct Records(Vec<(String, Value)>);

impl Records {
    /// From the list of windows in the app's file. The newest comes first there.
    pub fn read(saved: &Value) -> Records {
        let mut records = Records::default();
        let windows = saved.get("windows").and_then(Value::as_array);
        for record in windows.into_iter().flatten().rev() {
            if let Some(key) = record.get("key").and_then(Value::as_str) {
                records.put(key.to_string(), record.clone());
            }
        }
        records
    }

    pub fn take(&mut self, key: &str) -> Option<Value> {
        let at = self.0.iter().position(|(own, _)| own == key)?;
        Some(self.0.remove(at).1)
    }

    pub fn put(&mut self, key: String, record: Value) {
        self.take(&key);
        self.0.push((key, record));
        if self.0.len() > MOST {
            self.0.remove(0);
        }
    }

    /// The control with this ID should have the keyboard once the window opens.
    pub fn focus(&mut self, key: &str, id: String) {
        let mut record = self.take(key).unwrap_or_else(|| json!({ "key": key }));
        if let Some(fields) = record.as_object_mut() {
            fields.insert("focus".into(), Value::String(id));
        }
        self.put(key.to_string(), record);
    }

    pub fn newest_first(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().rev().map(|(_, record)| record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_closed_long_ago_are_forgotten_first() {
        let mut records = Records::default();
        // The names say nothing about the order.
        for at in 0..MOST + 10 {
            let key = format!("{:04}", (at * 7919) % 10_000);
            records.put(key.clone(), json!({ "key": key, "at": at }));
        }
        let file = json!({ "windows": records.newest_first().collect::<Vec<_>>() });
        let mut again = Records::read(&file);
        let first = again.newest_first().next().unwrap()["at"].clone();
        assert_eq!(first, json!(MOST + 9));
        assert_eq!(again.0.len(), MOST);
        assert!(again.take("0000").is_none(), "the oldest one");
        again.put("new".into(), json!({ "key": "new" }));
        assert_eq!(again.newest_first().next().unwrap()["key"], "new");
        assert_eq!(again.0.len(), MOST);
    }
}
