//! Apps in a room of their own: which one is asking, and what the owner has allowed it. See `docs/APP_ISOLATION.md`.
//!
//! xdg-desktop-portal passes on an app's ID, but only if it finds a desktop entry with that name. So the app is looked for here in
//! another way, which no app can change either: the name of a request has the connection of the app in it, the bus knows the process
//! behind that, and the kernel the group that the process is in. The session manager has named that group after the app.

use std::{path::Path, sync::Arc, time::Duration};

use doma_bus::PermissionsProxy;
use doma_permissions::{App, Change, FileRule, Kind, Level, May, Request, Verdict};
use zbus::{fdo::DBusProxy, names::BusName};

/// So long the answer to an app waits until the permission service has heard of it.
const PATIENCE: Duration = Duration::from_secs(10);

/// Says which app a process belongs to, if that app is in a room.
pub type Finder = Arc<dyn Fn(u32) -> Option<String> + Send + Sync>;

/// The one that asks the kernel.
pub fn finder() -> Finder {
    Arc::new(|pid| in_room(Path::new("/proc"), pid))
}

/// `org.gimp.GIMP` for a process in `app-doma-org.gimp.GIMP-4711.scope`, if 4711 is a room.
fn in_room(proc: &Path, pid: u32) -> Option<String> {
    let group = doma_processes::group(proc, pid.cast_signed())?;
    let (app, first) = group.split('/').rev().find_map(app_of)?;
    let program = std::fs::read_link(proc.join(format!("{first}/exe"))).ok()?;
    let name = program.file_name()?.to_string_lossy();
    // The kernel adds " (deleted)" once a file is gone, and Nix makes `.doma-room-wrapped` of a program that it wraps.
    name.contains("doma-room").then_some(app)
}

/// The app and the first process of a group.
fn app_of(scope: &str) -> Option<(String, u32)> {
    let name = scope.strip_prefix("app-doma-")?.strip_suffix(".scope")?;
    let (app, pid) = name.rsplit_once('-')?;
    Some((unescape(app)?, pid.parse().ok()?))
}

/// systemd writes a `-` in a name as `\x2d`.
fn unescape(name: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(name.len());
    let mut rest = name;
    while let Some((before, after)) = rest.split_once("\\x") {
        bytes.extend_from_slice(before.as_bytes());
        bytes.push(u8::from_str_radix(after.get(..2)?, 16).ok()?);
        rest = &after[2..];
    }
    bytes.extend_from_slice(rest.as_bytes());
    String::from_utf8(bytes).ok()
}

/// The connection that a request or a session came from: `:1.42` for `/org/freedesktop/portal/desktop/request/1_42/token`.
/// xdg-desktop-portal makes these names, and apps choose only the last part.
fn sender(handle: &str) -> Option<String> {
    let rest = handle.strip_prefix("/org/freedesktop/portal/desktop/")?;
    let mut parts = rest.split('/');
    let sender = parts.nth(1)?.replace('_', ".");
    parts.next()?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    sender.split('.').all(digits).then(|| format!(":{sender}"))
}

/// The app in a room that has made this request. `None` for everybody else.
pub(crate) async fn behind(
    bus: &zbus::Connection,
    handle: &str,
    finder: &Finder,
) -> Option<String> {
    let sender = sender(handle)?;
    let name = BusName::try_from(sender).ok()?;
    let bus = DBusProxy::new(bus).await.ok()?;
    let pid = bus.get_connection_unix_process_id(name).await.ok()?;
    finder(pid)
}

/// The owner has picked these for the app. It may read and change them from now on, as after **File › Open** everywhere.
///
/// If the permission service can't be told, the app gets the files anyway. Then its room asks once more when it opens them.
pub(crate) async fn chosen(
    bus: &zbus::Connection,
    app: &str,
    files: &[std::path::PathBuf],
    folders: bool,
) {
    let home = std::env::var_os("HOME").unwrap_or_default();
    let rules: Vec<FileRule> = files
        .iter()
        .filter_map(|path| rule(path, Path::new(&home), folders))
        .collect();
    let told = async {
        let text = serde_json::to_string(&rules).map_err(|error| error.to_string())?;
        let service = PermissionsProxy::new(bus)
            .await
            .map_err(|error| error.to_string())?;
        service
            .chosen(app, &text)
            .await
            .map_err(|error| error.to_string())
    };
    match tokio::time::timeout(PATIENCE, told).await {
        Ok(Ok(())) => {}
        Ok(Err(why)) => tracing::warn!(app, "The app may have to ask again for its files: {why}"),
        Err(_) => tracing::warn!(app, "The permission service didn't answer in time"),
    }
}

/// The owner has picked these for whoever has made this request. Some of them can be protected, and then this program may open just those until
/// it ends. Without the guard, nothing is different, and a protected file says no.
pub(crate) async fn picked(bus: &zbus::Connection, handle: &str, files: &[std::path::PathBuf]) {
    let told = async {
        let sender = sender(handle)?;
        let name = BusName::try_from(sender).ok()?;
        let known = DBusProxy::new(bus).await.ok()?;
        let pid = |name| async { known.get_connection_unix_process_id(name).await.ok() };
        let who = pid(name.clone()).await?;
        let held = rustix::process::Pid::from_raw(who.cast_signed())?;
        let held = rustix::process::pidfd_open(held, rustix::process::PidfdFlags::empty()).ok()?;
        // Its number could have gone to another program before anybody held it.
        if pid(name).await != Some(who) {
            return None;
        }
        let guard = doma_guard::files::Files::system().await.ok()?;
        Some(guard.picked(files, held).await)
    };
    match tokio::time::timeout(PATIENCE, told).await {
        Ok(Some(Err(why))) => {
            tracing::warn!(
                "The guard of protected files doesn't know everything that was picked: {why}"
            )
        }
        Ok(_) => {}
        Err(_) => tracing::warn!("The guard of protected files didn't answer in time"),
    }
}

/// `None` for a name that isn't text. The room asks for such a file when the app opens it.
fn rule(path: &Path, home: &Path, is_folder: bool) -> Option<FileRule> {
    let path = match path.strip_prefix(home) {
        Ok(rest) if home.is_absolute() && rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) if home.is_absolute() => format!("~/{}", rest.to_str()?),
        _ => path.to_str()?.to_owned(),
    };
    Some(FileRule {
        path,
        may: May::ReadAndChange,
        is_folder,
        last_used: None,
        until_closed: false,
    })
}

/// What the owner has decided about this kind for the app. Without the permission service, everything is a question.
pub(crate) async fn level(bus: &zbus::Connection, app: &str, kind: Kind) -> Level {
    let read = async {
        let service = PermissionsProxy::new(bus).await.ok()?;
        let text = tokio::time::timeout(PATIENCE, service.app(app))
            .await
            .ok()?;
        serde_json::from_str::<App>(&text.ok()?).ok()
    };
    read.await.map_or(Level::Ask, |app| app.level(kind))
}

/// The owner has ticked **Always allow … to record the screen**. The permission service lets the portal write this one thing.
pub(crate) async fn always_screen(bus: &zbus::Connection, app: &str) {
    let yes = [Change::Level {
        kind: Kind::Screen,
        level: Level::Yes,
    }];
    let written = async {
        let text = serde_json::to_string(&yes).map_err(|error| error.to_string())?;
        let service = PermissionsProxy::new(bus)
            .await
            .map_err(|error| error.to_string())?;
        let changed = service.change(app, &text).await;
        changed.map(drop).map_err(|error| error.to_string())
    };
    if let Err(why) = written.await {
        tracing::warn!(app, "The owner will be asked again about the screen: {why}");
    }
}

/// The app has recorded something, or couldn't because of an old no. The owner may hear of that.
pub(crate) async fn used(bus: &zbus::Connection, app: &str, request: Request) {
    let told = async {
        let service = PermissionsProxy::new(bus).await?;
        let text = serde_json::to_string(&[request]).unwrap_or_default();
        service.used(app, &text).await
    };
    if let Err(error) = told.await {
        tracing::debug!(app, "What was used isn't noted: {error}");
    }
}

/// Asks the owner, unless there is an answer already. No for everything that goes wrong.
pub(crate) async fn ask(bus: &zbus::Connection, app: &str, request: &Request) -> Verdict {
    let asked = async {
        let text = serde_json::to_string(request).ok()?;
        let service = PermissionsProxy::new(bus).await.ok()?;
        let answer = service
            .ask(app, &text)
            .await
            .inspect_err(|error| tracing::warn!(app, "The owner couldn't be asked: {error}"))
            .ok()?;
        serde_json::from_str(&answer).ok()
    };
    asked.await.unwrap_or(Verdict::No)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_is_in_the_name_of_the_group() {
        let app = |scope| app_of(scope);
        assert_eq!(
            app("app-doma-org.gimp.GIMP-4711.scope"),
            Some(("org.gimp.GIMP".into(), 4711))
        );
        assert_eq!(
            app("app-doma-google\\x2dchrome-7.scope"),
            Some(("google-chrome".into(), 7))
        );
        for other in [
            "app-doma-x.scope",
            "doma-tab-7.scope",
            "app-doma-a\\x2-7.scope",
            "",
        ] {
            assert_eq!(app(other), None, "{other}");
        }
    }

    #[test]
    fn only_a_room_has_an_app_in_it() {
        let proc = tempfile::tempdir().unwrap();
        for (pid, program) in [
            (40, "/nix/store/x/bin/doma-room"),
            (41, "/bin/xdg-dbus-proxy"),
        ] {
            let folder = proc.path().join(pid.to_string());
            std::fs::create_dir(&folder).unwrap();
            let group = "0::/user.slice/app.slice/app-doma-blender-40.scope/inner\n";
            std::fs::write(folder.join("cgroup"), group).unwrap();
            std::os::unix::fs::symlink(program, folder.join("exe")).unwrap();
        }
        assert_eq!(in_room(proc.path(), 41).as_deref(), Some("blender"));
        std::fs::remove_file(proc.path().join("40/exe")).unwrap();
        std::os::unix::fs::symlink("/bin/blender", proc.path().join("40/exe")).unwrap();
        assert_eq!(in_room(proc.path(), 41), None, "it was allowed everything");
        assert_eq!(in_room(proc.path(), 5), None, "nobody");
    }

    #[test]
    fn a_request_says_who_sent_it() {
        let at = |rest: &str| sender(&format!("/org/freedesktop/portal/desktop/{rest}"));
        assert_eq!(at("request/1_42/gtk7").as_deref(), Some(":1.42"));
        assert_eq!(at("session/1_42/a").as_deref(), Some(":1.42"));
        for wrong in [
            "request/1_42",
            "request/org_x/a",
            "request//a",
            "request/1_/a",
            "",
        ] {
            assert_eq!(at(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_file_below_home_is_written_without_it() {
        let at = |path: &str| rule(Path::new(path), Path::new("/home/ana"), false).map(|r| r.path);
        assert_eq!(at("/home/ana/a b.png").as_deref(), Some("~/a b.png"));
        assert_eq!(at("/home/ana").as_deref(), Some("~"));
        assert_eq!(at("/home/anabel/x").as_deref(), Some("/home/anabel/x"));
        assert_eq!(at("/run/media/usb/x").as_deref(), Some("/run/media/usb/x"));
    }
}
