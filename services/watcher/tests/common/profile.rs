//! A profile service just for the watcher on a private bus.

use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use zbus::object_server::SignalEmitter;

#[derive(Clone, Default)]
pub struct Profile(pub Arc<Mutex<Setup>>);

#[derive(Default)]
pub struct Setup {
    pub target: u32,
    pub value: Value,
    pub writes: usize,
}

#[zbus::interface(name = "os.doma.Profile1")]
impl Profile {
    fn preferences(&self, app: &str) -> (String, String) {
        assert_eq!(app, "watcher");
        let setup = self.0.lock().unwrap();
        let value = if setup.value.is_null() {
            json!({})
        } else {
            setup.value.clone()
        };
        (setup.target.to_string(), value.to_string())
    }

    fn apply_preferences(
        &self,
        app: &str,
        target: &str,
        before: &str,
        after: &str,
    ) -> zbus::fdo::Result<()> {
        assert_eq!(app, "watcher");
        let mut setup = self.0.lock().unwrap();
        if target != setup.target.to_string() {
            return Err(zbus::fdo::Error::Failed("The setup changed".into()));
        }
        let read = |text: &str| {
            let value: Value = serde_json::from_str(text).unwrap();
            assert_eq!(value.as_object().unwrap().len(), 2);
            assert!(value["lowers"].is_boolean());
            assert!(value["left-alone"].is_object());
            value
        };
        let _ = read(before);
        setup.value = read(after);
        setup.writes += 1;
        Ok(())
    }

    #[zbus(signal)]
    pub async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;
}
