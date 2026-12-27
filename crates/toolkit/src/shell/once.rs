//! One process per app. Whoever starts an app a second time tells the first one what to open, and ends. The session
//! manager and other programs ask the same way: `org.freedesktop.Application`, from the
//! [Desktop Entry Specification](https://specifications.freedesktop.org/desktop-entry-spec/latest/dbus.html).

use super::Shell;
use crate::app::{App, AppInfo, Cx, Start, runtime};
use calloop::{
    LoopHandle,
    channel::{Event, Sender, channel},
};
use doma_desktop::WindowAction;
use std::{collections::HashMap, process::ExitCode, time::Duration};
use zbus::{OwnedVariant, Variant, fdo::RequestNameFlags};

/// How long a bus or an app may take to answer. After that, the window simply opens.
const SOON: Duration = Duration::from_secs(2);
const INTERFACE: &str = "org.freedesktop.Application";

/// What another program wants opened. Nothing in it means the app itself.
type Files = Vec<String>;

/// Like [`run`](crate::run), for an app that runs once in a session: a second start hands over to the first one, whose
/// main window comes to the front, and [`App::called`] says what to open. If that raises another window, the main one stays
/// where it is.
pub fn run_once<A: App>(info: AppInfo, make: impl FnOnce(Start, &mut Cx<A::Msg>) -> A) -> ExitCode {
    run_once_with(info, std::env::args().skip(1).collect(), make)
}

/// The same with other words than those after the program's name, such as names of files that mean the same in every folder.
pub fn run_once_with<A: App>(
    info: AppInfo,
    files: Vec<String>,
    make: impl FnOnce(Start, &mut Cx<A::Msg>) -> A,
) -> ExitCode {
    doma_log::start(doma_log::APPS);
    if hand_over(info.id, &files) {
        return ExitCode::SUCCESS;
    }
    let make = |mut start: Start, cx: &mut Cx<A::Msg>| {
        start.args = files;
        make(start, cx)
    };
    super::run_with(info, make, |events| serve(info.id, events))
}

fn name(app: &str) -> String {
    format!("os.doma.App.{app}")
}

fn path(app: &str) -> String {
    format!("/os/doma/App/{}", app.replace('-', "_"))
}

/// True if another process has it now, and this one has nothing more to do.
fn hand_over(app: &str, files: &[String]) -> bool {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return false;
    }
    // Not the one that waits in the background: nothing should be left of this one.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        return false;
    };
    let told = runtime.block_on(async { tokio::time::timeout(SOON, tell(app, files)).await });
    // Without a bus, or with one that doesn't answer, a second window is better than none.
    matches!(told, Ok(Ok(true)))
}

async fn tell(app: &str, files: &[String]) -> zbus::Result<bool> {
    let bus = zbus::Connection::session().await?;
    let name = name(app);
    let names = zbus::fdo::DBusProxy::new(&bus).await?;
    if !names.name_has_owner(name.as_str().try_into()?).await? {
        return Ok(false);
    }
    let mut about: HashMap<&str, Variant<'_>> = HashMap::new();
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    if !token.is_empty() {
        about.insert("activation-token", token.as_str().into());
    }
    let (to, path, interface) = (Some(name.as_str()), path(app), Some(INTERFACE));
    if files.is_empty() {
        bus.call_method(to, path.as_str(), interface, "Activate", &(about,))
            .await?;
    } else {
        bus.call_method(to, path.as_str(), interface, "Open", &(files, about))
            .await?;
    }
    Ok(true)
}

/// Takes calls for this app for as long as it runs.
fn serve(app: &'static str, events: &LoopHandle<'static, Shell>) -> Result<(), String> {
    let (calls, heard) = channel();
    events
        .insert_source(heard, |event, (), shell: &mut Shell| {
            if let Event::Msg(files) = event {
                shell.called(files);
            }
        })
        .map_err(|error| error.to_string())?;
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return Ok(());
    }
    runtime().spawn(async move {
        let served = async {
            let bus = zbus::connection::Builder::session()
                .serve_at(path(app), Application(calls))
                .build()
                .await?;
            bus.request_name_with_flags(name(app), RequestNameFlags::DO_NOT_QUEUE)
                .await?;
            // The connection lives as long as this.
            std::future::pending::<zbus::Result<()>>().await
        };
        if let Err(error) = served.await {
            tracing::warn!("Nobody can ask this app to open something: {error}");
        }
    });
    Ok(())
}

impl Shell {
    /// Somebody has started this app again, or wants something opened in it.
    fn called(&mut self, files: Files) {
        if self.host.called(files) {
            // Another window of the app is what was wanted.
            return;
        }
        // Dialogs come along with the window they belong to.
        if let Some(main) = self.shown.first().map(|shown| shown.id) {
            self.act_on(main, WindowAction::Activate);
        }
    }
}

struct Application(Sender<Files>);

type About = HashMap<String, OwnedVariant>;

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, _about: About) {
        let _ = self.0.send(Files::new());
    }

    fn open(&self, files: Files, _about: About) {
        let _ = self.0.send(files);
    }

    fn activate_action(&self, _name: String, _values: Vec<OwnedVariant>, _about: About) {}
}
