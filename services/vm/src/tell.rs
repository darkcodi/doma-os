//! One balloon that says what goes on, for somebody who has clicked and sees nothing yet.

use std::collections::HashMap;

use zbus::zvariant::DynamicType;

const NAME: &str = "org.freedesktop.Notifications";

#[derive(Default)]
pub struct Balloon {
    bus: Option<zbus::Connection>,
    id: u32,
}

impl Balloon {
    /// Replaces what it said before. Without a desktop that shows it, only the log has it.
    pub async fn say(&mut self, title: &str, text: &str) {
        tracing::info!("{title}: {text}");
        let nothing: [&str; 0] = [];
        let hints: HashMap<&str, zbus::Variant> = HashMap::new();
        // Its text can have markup, and names of files must have none.
        let text = text.replace('&', "&amp;").replace('<', "&lt;");
        let arguments = (
            "Doma",
            self.id,
            "software",
            title,
            text,
            &nothing[..],
            hints,
            0i32,
        );
        let shown = self.call("Notify", &arguments).await;
        match shown.and_then(|answer| answer.body().deserialize()) {
            Ok(id) => self.id = id,
            Err(error) => tracing::warn!(%error, "no balloon"),
        }
    }

    pub async fn close(&mut self) {
        if self.id != 0 {
            let _ = self.call("CloseNotification", &(self.id,)).await;
            self.id = 0;
        }
    }

    pub async fn bus(&mut self) -> zbus::Result<zbus::Connection> {
        match &self.bus {
            Some(bus) => Ok(bus.clone()),
            None => Ok(self.bus.insert(zbus::Connection::session().await?).clone()),
        }
    }

    async fn call<T>(&mut self, method: &str, arguments: &T) -> zbus::Result<zbus::Message>
    where
        T: serde::Serialize + DynamicType,
    {
        let bus = self.bus().await?;
        let path = "/org/freedesktop/Notifications";
        bus.call_method(Some(NAME), path, Some(NAME), method, arguments)
            .await
    }
}
