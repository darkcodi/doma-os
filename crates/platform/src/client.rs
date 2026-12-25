//! Requests to a service on the bus, with a deadline, and what a refusal means in plain words.

use crate::error::{Error, Result};
use serde::de::DeserializeOwned;
use std::time::Duration;
use tokio::sync::watch;
use zbus::{Connection, DBusError, DynamicType, Type, message::Message};

/// How long a service may take for a request that needs no work, unless the caller says otherwise.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// Which service, and what it is called in sentences.
#[derive(Debug, Clone)]
pub(crate) struct Client {
    pub connection: Connection,
    /// Its name on the bus.
    pub service: &'static str,
    /// Its name for people, such as `NetworkManager`.
    pub name: &'static str,
    /// What the owner knows it as, such as `Bluetooth`.
    pub what: &'static str,
    pub patience: Duration,
}

/// Why a request failed, before anybody put it into words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fault {
    /// The name of the error on the bus. Empty if there was no answer.
    pub name: String,
    pub text: String,
    late: bool,
}

impl Fault {
    /// The last part of its name, such as `DeviceBusy`.
    pub fn kind(&self) -> &str {
        self.name.rsplit('.').next().unwrap_or_default()
    }

    fn lost(&self) -> bool {
        self.name.starts_with("org.freedesktop.DBus.Error.Spawn.")
            || matches!(
                self.name.as_str(),
                "org.freedesktop.DBus.Error.ServiceUnknown"
                    | "org.freedesktop.DBus.Error.NameHasNoOwner"
                    | "org.freedesktop.DBus.Error.NoReply"
                    | "org.freedesktop.DBus.Error.TimedOut"
                    | "org.freedesktop.DBus.Error.Disconnected"
                    | "org.freedesktop.DBus.Error.NoServer"
            )
    }

    fn denied(&self) -> bool {
        matches!(
            self.kind(),
            "AccessDenied"
                | "PermissionDenied"
                | "NotAuthorized"
                | "NotAuthorizedCanObtain"
                | "NotAuthorizedDismissed"
                | "InteractiveAuthorizationRequired"
        )
    }

    fn missing(&self) -> bool {
        matches!(
            self.name.as_str(),
            "org.freedesktop.DBus.Error.UnknownObject"
                | "org.freedesktop.DBus.Error.UnknownInterface"
                | "org.freedesktop.DBus.Error.UnknownMethod"
        )
    }
}

impl From<zbus::Error> for Fault {
    fn from(error: zbus::Error) -> Fault {
        let (name, text) = match &error {
            zbus::Error::MethodError(name, text, _) => {
                (name.to_string(), text.clone().unwrap_or_default())
            }
            zbus::Error::FDO(error) => (
                error.name().to_string(),
                error.description().unwrap_or_default().to_owned(),
            ),
            zbus::Error::InputOutput(_) => (
                "org.freedesktop.DBus.Error.Disconnected".to_owned(),
                error.to_string(),
            ),
            _ => (String::new(), error.to_string()),
        };
        Fault {
            name,
            text,
            late: false,
        }
    }
}

impl Client {
    /// Asks and waits for the answer, up to the deadline.
    pub async fn call<B, R>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> std::result::Result<R, Fault>
    where
        B: serde::Serialize + DynamicType + Sync,
        R: DeserializeOwned + Type,
    {
        self.within(self.patience, self.wait(path, interface, method, body))
            .await
    }

    /// Asks and waits for the answer for as long as it takes. For work such as writing everything to a drive. If the
    /// service ends, that is an answer, too.
    pub async fn wait<B, R>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> std::result::Result<R, Fault>
    where
        B: serde::Serialize + DynamicType + Sync,
        R: DeserializeOwned + Type,
    {
        let reply: Message = self
            .connection
            .call_method(Some(self.service), path, Some(interface), method, body)
            .await?;
        Ok(reply.body().deserialize()?)
    }

    pub async fn set(
        &self,
        path: &str,
        interface: &str,
        property: &str,
        value: zbus::Variant<'_>,
    ) -> std::result::Result<(), Fault> {
        self.call(
            path,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(interface, property, value),
        )
        .await
    }

    pub async fn within<T>(
        &self,
        patience: Duration,
        work: impl Future<Output = std::result::Result<T, Fault>>,
    ) -> std::result::Result<T, Fault> {
        match tokio::time::timeout(patience, work).await {
            Ok(result) => result,
            Err(_) => Err(Fault {
                name: String::new(),
                text: format!("no answer within {}", seconds(patience)),
                late: true,
            }),
        }
    }

    /// Puts a fault into words. `doing` completes "Doma can't …", such as `join Home`.
    pub fn explain(&self, fault: Fault, doing: &str) -> Error {
        explain(self.what, self.name, fault, doing)
    }

    /// The service isn't there.
    pub fn missing(&self) -> Error {
        missing(self.what, self.name)
    }

    pub async fn ask<B, R>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
        doing: &str,
    ) -> Result<R>
    where
        B: serde::Serialize + DynamicType + Sync,
        R: DeserializeOwned + Type,
    {
        self.call(path, interface, method, body)
            .await
            .map_err(|fault| self.explain(fault, doing))
    }
}

fn missing(what: &str, name: &str) -> Error {
    Error::Unavailable(format!(
        "{what} isn't available, because {name} isn't running."
    ))
}

fn explain(what: &str, name: &str, fault: Fault, doing: &str) -> Error {
    if fault.late {
        Error::Timeout(format!(
            "{name} gave no answer when asked to {doing}. Look whether it worked, and try again if not."
        ))
    } else if fault.lost() {
        missing(what, name)
    } else if fault.denied() {
        Error::Denied(format!("Your account isn't allowed to {doing}."))
    } else if fault.missing() {
        Error::NotFound(format!(
            "Doma can't {doing}, because it isn't there any more."
        ))
    } else {
        let text = match fault.text.trim().trim_end_matches('.') {
            "" => fault.name.as_str(),
            text => text,
        };
        Error::Failed(format!("Doma can't {doing}. {name} says: {text}."))
    }
}

/// Waits until the state shows what a request has done, so that whoever made it never sees the time before. That is normally
/// the case already. If something else has changed it back, the request still worked.
pub(crate) async fn shows<S>(
    state: &watch::Receiver<S>,
    patience: Duration,
    what: impl FnMut(&S) -> bool,
) {
    let mut state = state.clone();
    let _ = tokio::time::timeout(patience, state.wait_for(what)).await;
}

fn seconds(time: Duration) -> String {
    match time.as_secs() {
        1 => "a second".to_owned(),
        n => format!("{n} seconds"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_a_sentence() {
        for (name, text, wanted) in [
            (
                "org.freedesktop.NetworkManager.Settings.PermissionDenied",
                "x",
                Error::Denied("Your account isn't allowed to forget Buds.".into()),
            ),
            (
                "org.freedesktop.DBus.Error.ServiceUnknown",
                "The name is not activatable",
                Error::Unavailable(
                    "Bluetooth isn't available, because BlueZ isn't running.".into(),
                ),
            ),
            (
                "org.freedesktop.DBus.Error.UnknownObject",
                "x",
                Error::NotFound("Doma can't forget Buds, because it isn't there any more.".into()),
            ),
            (
                "org.bluez.Error.Failed",
                " Out of luck. ",
                Error::Failed("Doma can't forget Buds. BlueZ says: Out of luck.".into()),
            ),
            (
                "org.bluez.Error.Odd",
                "",
                Error::Failed("Doma can't forget Buds. BlueZ says: org.bluez.Error.Odd.".into()),
            ),
        ] {
            let fault = Fault {
                name: name.to_owned(),
                text: text.to_owned(),
                late: false,
            };
            assert_eq!(explain("Bluetooth", "BlueZ", fault, "forget Buds"), wanted);
        }
    }
}
