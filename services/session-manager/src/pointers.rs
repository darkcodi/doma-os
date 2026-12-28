//! How large the pointer is, for apps that draw it themselves.
//!
//! | Who | How it hears of it | When |
//! | --- | --- | --- |
//! | Apps that ask the compositor for a pointer by its name | Not at all, the compositor draws it | At once |
//! | GTK, also in Firefox | `cursor-size` in dconf | At once |
//! | Apps that ask the portal, such as those in a sandbox | `SettingChanged` | At once |
//! | X11 apps, and everybody else | `XCURSOR_SIZE` | When they are started again |

use std::{ffi::OsStr, process::Stdio, time::Duration};

use tokio::process::Command;
use zbus::Connection;

use crate::process::Environment;

pub const VARIABLE: &str = "XCURSOR_SIZE";
/// What everybody takes who hears nothing.
pub const USUAL: u32 = 24;

const KEY: &str = "/org/gnome/desktop/interface/cursor-size";
/// What asks Doma's portal for apps.
const FRONTEND: &str = "org.freedesktop.portal.Desktop";
const PATIENCE: Duration = Duration::from_secs(20);

/// Tells apps that are running. With `bus`, the portal does, too.
pub async fn tell(size: u32, environment: Environment, bus: Option<Connection>) {
    match tokio::time::timeout(PATIENCE, write(size, &environment)).await {
        Ok(Ok(())) => {}
        // Not every system has it, and then nobody reads it either.
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(Err(error)) => tracing::warn!("GTK apps don't hear how large the pointer is: {error}"),
        Err(_) => tracing::warn!("GTK apps don't hear how large the pointer is: dconf hangs"),
    }
    if let Some(bus) = bus
        && let Err(error) = tell_portal(&bus).await
    {
        tracing::warn!("the portal doesn't tell apps how large the pointer is: {error}");
    }
}

async fn write(size: u32, environment: &Environment) -> std::io::Result<()> {
    let get = |name: &str| {
        environment
            .get(OsStr::new(name))
            .filter(|value| !value.is_empty())
    };
    let settings = match (get("XDG_CONFIG_HOME"), get("HOME")) {
        (Some(folder), _) => folder.into(),
        (_, Some(home)) => std::path::Path::new(home).join(".config"),
        _ => return Ok(()),
    };
    // Most people never change it, and nothing has to run for them.
    if size == USUAL && !settings.join("dconf/user").exists() {
        return Ok(());
    }
    let dconf = |arguments: &[&str]| {
        let mut dconf = Command::new("dconf");
        dconf.args(arguments).env_clear().envs(environment);
        dconf.stdin(Stdio::null()).stderr(Stdio::null());
        dconf.kill_on_drop(true).output()
    };
    let now = dconf(&["read", KEY]).await?.stdout;
    let now = String::from_utf8_lossy(&now).trim().to_owned();
    let said = size.to_string();
    if now == said || now.is_empty() && size == USUAL {
        return Ok(());
    }
    let done = match size {
        USUAL => dconf(&["reset", KEY]).await?,
        _ => dconf(&["write", KEY, &said]).await?,
    };
    match done.status.success() {
        true => Ok(()),
        false => Err(std::io::Error::other(format!("dconf says {}", done.status))),
    }
}

/// Nobody has asked the portal anything if its front isn't there, and then nobody waits for an answer.
async fn tell_portal(bus: &Connection) -> zbus::Result<()> {
    let names = zbus::fdo::DBusProxy::new(bus).await?;
    if !names.name_has_owner(FRONTEND.try_into()?).await? {
        return Ok(());
    }
    let portal = doma_bus::PointersProxy::new(bus).await?;
    let told = tokio::time::timeout(PATIENCE, portal.look_again()).await;
    told.unwrap_or_else(|_| Err(zbus::Error::Failure("it doesn't answer".into())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn dconf_is_only_asked_if_something_is_different() {
        let home = tempfile::tempdir().unwrap();
        let at = |name: &str| home.path().join(name);
        // It stands in for the real one, keeps the size in a file and writes down what it was asked.
        let script = r#"#!/bin/sh
cd "$HOME"
echo "$1 $3" >> asked
case $1 in read) cat size;; write) echo "$3" > size;; reset) : > size;; esac
"#;
        std::fs::write(at("dconf"), script).unwrap();
        std::fs::set_permissions(at("dconf"), PermissionsExt::from_mode(0o755)).unwrap();
        std::fs::write(at("size"), "").unwrap();
        let path = format!("{}:/usr/bin:/bin", home.path().display());
        let environment = Environment::from([
            ("PATH".into(), path.into()),
            ("HOME".into(), home.path().into()),
        ]);
        let asked = async |size: u32| {
            write(size, &environment).await.unwrap();
            let asked = std::fs::read_to_string(at("asked")).unwrap_or_default();
            let _ = std::fs::remove_file(at("asked"));
            asked
        };
        assert_eq!(asked(24).await, "", "nobody has ever changed anything");
        assert_eq!(
            asked(72).await,
            "read 
write 72
"
        );
        assert_eq!(
            asked(72).await,
            "read 
"
        );
        std::fs::create_dir_all(at(".config/dconf")).unwrap();
        std::fs::write(at(".config/dconf/user"), "").unwrap();
        assert_eq!(
            asked(24).await,
            "read 
reset 
"
        );
        assert_eq!(
            asked(24).await,
            "read 
"
        );
    }
}
