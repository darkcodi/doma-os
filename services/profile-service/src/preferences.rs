//! The profile is authoritative. A one-time import brings forward only the
//! choices from older installations. A checkout without a choice then really
//! means the default, even if this computer last ran a different setup.

mod choices;
mod legacy;
pub(crate) use choices::{Choices, request};

use crate::{
    Failure, Result, Service,
    first_start::{TOOLS_MISSING, Wish},
    own, places,
    service::{Loaded, Now},
};
use doma_build_server::{Reason, Settings, StartCancelled, State, ToolSettings, ToolsMissing};
use doma_profile::{
    BuildMonitorSettings, BuildServerSettings, BuildToolsSettings, Change, Computers, MailSettings,
    Setup,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::path::Path;

/// An opaque stamp, meaningful only on this session bus. It conveys no authority.
pub(crate) fn target(service: &Service, loaded: &Loaded) -> String {
    let owner = service.session_bus().ok().and_then(|bus| bus.unique_name());
    format!(
        "{}-{}",
        owner.map_or("", |name| name.as_str()),
        loaded.preference_target
    )
}

pub(crate) fn read_app(service: &Service, app: &str) -> Result<(String, String)> {
    // Validate the ID. The selected profile already passed the full check,
    // including potentially large Explorer maps, when it was loaded.
    let (target, value) = match service.loaded() {
        Ok(loaded) => (target(service, &loaded), choices::read(&loaded.setup, app)?),
        // A broken profile at sign-in may have a read-only copy in the system.
        Err(_) => (String::new(), choices::read(&service.setup()?, app)?),
    };
    Ok((target, serde_json::to_string(&value)?))
}

pub(crate) fn startup(service: &Service, loaded: &Loaded) -> Result<doma_bus::types::StartupList> {
    let off = loaded.setup.preferences("tasks").get("off").cloned();
    Ok(doma_bus::types::StartupList {
        target: target(service, loaded),
        on: loaded.setup.startup.clone(),
        off: off
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default(),
    })
}

/// A click affects one entry. Keep concurrent additions and save both halves
/// together, with the same checks as any other edit of the startup commands.
pub(crate) fn set_startup(
    service: &Service,
    loaded: &Loaded,
    entry: &doma_profile::Startup,
    starts: bool,
) -> Result<Vec<Change>> {
    let mut entries = startup(service, loaded)?;
    let was_off = entries.off.contains(entry);
    entries.set(entry.clone(), starts);
    let mut changes = Vec::new();
    if entries.on != loaded.setup.startup {
        changes.push(setting("startup", entries.on)?);
    }
    if entries.off.contains(entry) != was_off {
        changes.push(setting("preferences.tasks.off", entries.off)?);
    }
    Ok(changes)
}

/// A missing optional field and a JSON null both mean to forget a choice.
fn omit_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, item| !item.is_null());
            map.values_mut().for_each(omit_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(omit_nulls),
        _ => {}
    }
}

pub(crate) fn edits(app: &str, before: &str, after: &str) -> Result<Vec<Change>> {
    let read = |text| -> Result<Value> {
        let mut value: Value = serde_json::from_str(text)?;
        if !value.is_object() {
            return Err(Failure::refused("An app's preferences must be a table."));
        }
        omit_nulls(&mut value);
        doma_profile::check_preferences(app, &value)?;
        Ok(value)
    };
    // As for ordinary Apply, own::for_this_computer resolves the destination
    // under the writer lock, including profiles with shared defaults.
    let (before, after) = (read(before)?, read(after)?);
    if app == "software" {
        crate::debian::sources(after.clone())?;
    }
    Ok(doma_profile::preference_changes(
        app,
        &before,
        &after,
        Computers::All,
    ))
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() > 4 * 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn old_mail(apps: &Path, state: &Path) -> Option<MailSettings> {
    let mut settings = MailSettings {
        accounts: read(&state.join("mail/accounts.json")).unwrap_or_default(),
        ..MailSettings::default()
    };
    if let Some(saved) = read::<Value>(&apps.join("mail.json")) {
        let app = &saved["app"];
        let index = app["account"].as_u64().unwrap_or_default() as usize;
        settings.selected = settings.accounts.get(index).cloned();
        settings.width = app["width"]
            .as_f64()
            .filter(|v| (0.0..=65535.0).contains(v))
            .map(|v| v as f32);
    }
    (settings != MailSettings::default()).then_some(settings)
}

fn old_monitor(apps: &Path) -> Option<BuildMonitorSettings> {
    let saved = read::<Value>(&apps.join("builds.json"))?;
    // Never copy the window/session envelope to Git.
    serde_json::from_value(saved["app"].clone()).ok()
}

fn setting(key: &str, value: impl serde::Serialize) -> Result<Change> {
    Ok(Change::Set {
        key: key.into(),
        value: serde_json::to_value(value)?,
        computers: Computers::All,
    })
}

fn import(service: &Service, state: &Path, server: &State, setup: &Setup) -> Result<()> {
    let marker = service.places.state.join("app-settings-imported");
    if marker.try_exists().map_err(Failure::io(&marker))? {
        return Ok(());
    }
    let mut changes = Vec::new();
    let apps = service.places.state.join("apps");
    if setup.mail.is_none()
        && let Some(mail) = old_mail(&apps, state)
    {
        changes.push(setting("mail", mail)?);
    }
    if setup.build_monitor.is_none()
        && let Some(layout) = old_monitor(&apps)
    {
        changes.push(setting("build-monitor", layout)?);
    }
    if setup.build_server.is_none()
        && let Ok(host) = server.import_host()
        && host != BuildServerSettings::default()
    {
        changes.push(setting("build-server", host)?);
    }
    if setup.build_tools.is_none()
        && let Ok(tools) = server.tool_settings()
        && tools != ToolSettings::default()
    {
        let tools: doma_profile::BuildToolsSettings =
            serde_json::from_value(serde_json::to_value(tools)?)?;
        changes.push(setting("build-tools", tools)?);
    }
    // A damaged legacy preference must not prevent importing the other apps.
    for change in changes {
        if let Err(error) = own::change(service, &[change], &own::Agreed::ToAll) {
            tracing::warn!("An old app setting could not be saved in the profile: {error}");
        }
    }
    service.places.write_own(&marker, b"1\n")
}

/// Run before acquiring the bus name, after the first read has released the
/// writer lock. Tests pass their own state directory, never the desktop's.
pub fn start(service: &Service, state: &Path) -> Result<()> {
    let server = State::new(state.join("builds"), state.join("builds/cache"));
    if let Now::Good(loaded) = service.now() {
        import(service, state, &server, &loaded.setup)?;
        if let Err(error) = legacy::import(service, state) {
            tracing::warn!("Old app preferences could not be moved to the profile: {error}");
        }
    }
    service
        .app_settings
        .set(server)
        .map_err(|_| Failure::failed("App settings already started."))?;
    project(service, None, &service.now(), true);
    Ok(())
}

/// Called on the writer thread before Changed is announced, including on a
/// pull, restore, or hand edit. A broken edit keeps the last good settings.
///
/// Such a profile is the owner's wish, so it stays as it is even if Build
/// server can't follow it. Only what is different from `before` counts. A
/// start that has failed isn't tried again with some other change, but once
/// this setting changes, somebody applies it, or at the next sign-in.
pub(crate) fn project(service: &Service, before: Option<&Setup>, now: &Now, startup: bool) {
    let (host, tools) = match now {
        Now::Good(loaded) => (
            loaded.setup.build_server.as_ref(),
            loaded.setup.build_tools.as_ref(),
        ),
        Now::Nothing => (None, None),
        Now::Broken { .. } => return,
    };
    if before.is_none_or(|before| before.build_tools.as_ref() != tools)
        && let Err(why) = follow_tools(service, tools)
    {
        tracing::warn!("The build tools could not follow the profile: {why}");
    }
    if before.is_none_or(|before| before.build_server.as_ref() != host)
        && let Err(why) = follow_server(service, host, startup).or_else(|why| {
            let server = service.app_settings.get();
            match server.filter(|_| why.code == TOOLS_MISSING) {
                Some(server) => service.first_start.begin(server, Wish::Profile),
                None => Err(why),
            }
        })
    {
        tracing::warn!("Build server could not follow the profile: {why}");
    }
}

pub(crate) fn follow_tools(service: &Service, tools: Option<&BuildToolsSettings>) -> Result<()> {
    let Some(server) = service.app_settings.get() else {
        return Ok(());
    };
    let followed = server.restore_tools(tools);
    followed.map_err(|error| Failure::failed(format!("{error:#}")))
}

/// Waits until the server runs, except for `startup`. If it doesn't, everything but the profile is as before. Without its tools,
/// it ends with [`TOOLS_MISSING`] at once.
pub(crate) fn follow_server(
    service: &Service,
    host: Option<&BuildServerSettings>,
    startup: bool,
) -> Result<()> {
    let Some(server) = service.app_settings.get() else {
        return Ok(());
    };
    let host = host.cloned().unwrap_or_default();
    let starts = Settings::from(&host).serving()
        && !startup
        && server.has_tools()
        && server.settings().is_ok_and(|runs| !runs.serving());
    let shown = starts.then(|| service.first_start.shows_start(server));
    let followed = server.restore_host(&host, startup);
    // The window may be closed by now, so the next one says it.
    if let Err(error) = &followed
        && !error.is::<StartCancelled>()
        && let Some(shown) = shown.flatten()
    {
        let _ = shown.failed(Some(Reason::Server));
    }
    followed.map_err(|error| match error {
        error if error.is::<StartCancelled>() => Failure::new("cancelled", error.to_string()),
        error if error.is::<ToolsMissing>() => Failure::new(TOOLS_MISSING, error.to_string()),
        error => Failure::failed(format!("{error:#}")),
    })
}

/// Build server already does what the profile is about to say. Without [`Self::stay`], it goes back.
pub(crate) struct Ahead<'a> {
    service: &'a Service,
    tools: Option<Option<&'a BuildToolsSettings>>,
    /// What it did, which isn't always what the profile said.
    host: Option<BuildServerSettings>,
}

/// Somebody's own change, before it is saved. If the server doesn't start or somebody cancels that, there is nothing to take
/// back in the profile, and nothing that a commit or a power cut could keep. `None` if the change is about something else.
/// `again` says which settings the owner applies, even if they are the same as before.
pub(crate) fn go_ahead<'a>(
    service: &'a Service,
    before: &'a Setup,
    after: &Setup,
    again: impl Fn(&str) -> bool,
) -> Result<Option<Ahead<'a>>> {
    let tools = before.build_tools != after.build_tools || again("build-tools");
    let host = before.build_server != after.build_server || again("build-server");
    let Some(server) = service.app_settings.get().filter(|_| tools || host) else {
        return Ok(None);
    };
    let mut ahead = Ahead {
        service,
        tools: None,
        host: None,
    };
    if tools {
        follow_tools(service, after.build_tools.as_ref())?;
        ahead.tools = Some(before.build_tools.as_ref());
    }
    if host {
        let runs = server.import_host();
        let runs = runs.map_err(|error| Failure::failed(format!("{error:#}")))?;
        follow_server(service, after.build_server.as_ref(), false)?;
        ahead.host = Some(runs);
    }
    Ok(Some(ahead))
}

impl Ahead<'_> {
    /// The profile says it now, too.
    pub fn stay(mut self) {
        (self.tools, self.host) = (None, None);
    }
}

impl Drop for Ahead<'_> {
    fn drop(&mut self) {
        let tools = self.tools.take();
        let tools = tools.map_or(Ok(()), |tools| follow_tools(self.service, tools));
        let host = self.host.take();
        let host = host.map_or(Ok(()), |host| {
            follow_server(self.service, Some(&host), false)
        });
        if let Err(why) = tools.and(host) {
            tracing::warn!("Build server could not go back: {why}");
        }
    }
}

#[cfg(test)]
mod tests {
    mod legacy;
    mod printers;
    use super::*;
    use crate::places::Places;
    use std::{fs, sync::Arc};

    fn temporary(root: &Path) -> Arc<Service> {
        Service::new(Places {
            home: root.into(),
            profile: root.join("checkout"),
            state: root.join("state"),
            system: root.join("system"),
            about: root.join("about"),
            greeter: root.join("greeter"),
            firefox: None,
            programs: root.join("bin"),
            apps: root.join("apps"),
            profiles: root.join("profiles"),
            firmware: root.join("firmware"),
        })
        .0
    }

    #[test]
    fn only_the_owner_retries_an_arrived_build_setting_that_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let service = temporary(tmp.path());
        own::create(&service, "Studio", "office").unwrap();
        start(&service, &service.places.state).unwrap();
        let server = service.app_settings.get().unwrap();
        let path = service.places.active().join("doma.toml");
        let original = fs::read_to_string(&path).unwrap();
        let mut host = BuildServerSettings::default();
        host.limits.parallel = 3;
        let changes = [setting("build-server", &host).unwrap()];

        // A temporary failure. No real service is started in this test. The
        // owner's own change isn't saved then.
        fs::create_dir(server.settings_path()).unwrap();
        assert!(own::change(&service, &changes, &own::Agreed::ToAll).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(service.setup().unwrap().build_server, None);

        // A profile that arrives stays, and the launcher goes on with the
        // previous settings.
        let arrived = format!("{original}\n[build-server.limits]\nparallel = 3\n");
        fs::write(&path, &arrived).unwrap();
        service.reload().unwrap();
        assert_eq!(service.setup().unwrap().build_server, Some(host));
        let again = own::change(&service, &changes, &own::Agreed::ToAll);
        assert!(again.is_err(), "the owner has to hear why");
        assert_eq!(fs::read_to_string(&path).unwrap(), arrived);
        fs::remove_dir(server.settings_path()).unwrap();
        // An outside caller cannot restart services by restating a setting.
        own::change(&service, &changes, &own::Agreed::To(vec![])).unwrap();
        assert_eq!(server.settings().unwrap().limits.parallel, 0);

        let own::Outcome::Done(applied) =
            own::change(&service, &changes, &own::Agreed::ToAll).unwrap()
        else {
            panic!("An existing preference must not require confirmation.");
        };
        assert!(!applied.changed);
        assert_eq!(server.settings().unwrap().limits.parallel, 3);
    }

    #[test]
    fn app_settings_migrate_once_follow_checkout_and_never_copy_credentials() {
        let tmp = tempfile::tempdir().unwrap();
        let service = temporary(tmp.path());
        own::create(&service, "Studio", "office").unwrap();
        let state = &service.places.state;
        let path = service.places.active().join("doma.toml");
        let original = fs::read(&path).unwrap();
        for dir in ["mail", "apps", "builds"] {
            fs::create_dir_all(state.join(dir)).unwrap();
        }
        fs::write(
            state.join("mail/accounts.json"),
            br#"["z@example.org","a@example.org"]"#,
        )
        .unwrap();
        fs::write(state.join("mail/google.json"), br#"{"secret":"private"}"#).unwrap();
        fs::write(
            state.join("apps/mail.json"),
            br#"{"app":{"account":1,"width":313.5},"windows":["private"]}"#,
        )
        .unwrap();
        fs::write(
            state.join("apps/builds.json"),
            br#"{"app":{"split":500.0,"wrap":true,"columns":{"widths":{"time":40.0}}}}"#,
        )
        .unwrap();
        fs::write(
            state.join("builds/remote.json"),
            br#"{"address":"100.64.0.2:42173","key":"private","name":"pc","tailscale":true}"#,
        )
        .unwrap();
        fs::write(
            state.join("builds/tools.json"),
            br#"{"defaults":{"backend":"llvm","linker":"wild","packages":{}}}"#,
        )
        .unwrap();
        start(&service, state).unwrap();
        let migrated = fs::read_to_string(&path).unwrap();
        assert!(!migrated.contains("private"));
        let setup = service.setup().unwrap();
        assert_eq!(
            setup.mail.unwrap().selected.as_deref(),
            Some("a@example.org")
        );
        assert!(setup.build_monitor.unwrap().wrap);
        assert!(!setup.build_server.unwrap().enabled);
        let server = service.app_settings.get().unwrap();
        assert_eq!(
            server.tool_settings().unwrap().defaults.linker,
            Some(doma_build_server::Linker::Wild)
        );
        assert!(server.remote().unwrap().is_some());
        fs::write(&path, &original).unwrap();
        service.reload().unwrap();
        assert!(service.setup().unwrap().mail.is_none());
        assert!(server.remote().unwrap().is_none());
        assert_eq!(server.tool_settings().unwrap(), ToolSettings::default());
        // A restart cannot import the same stale cache after a rollback.
        let again = temporary(tmp.path());
        again.reload().unwrap();
        start(&again, state).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::write(&path, migrated).unwrap();
        again.reload().unwrap();
        assert!(again.setup().unwrap().mail.is_some());
        assert_eq!(
            server.tool_settings().unwrap().defaults.linker,
            Some(doma_build_server::Linker::Wild)
        );
        assert!(server.remote().unwrap().is_some());
    }
}
