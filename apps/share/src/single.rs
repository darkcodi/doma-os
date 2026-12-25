//! One process per app. A second start tells the first one what to open, and ends
//! (`org.freedesktop.Application`, the way the session manager and other programs ask, too).

use std::collections::HashMap;
use std::time::Duration;
use zbus::fdo::RequestNameFlags;

/// How long a bus or an app may take to answer. After that, the window simply opens.
const SOON: Duration = Duration::from_secs(2);

/// What another program asks of an app that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// It was started once more.
    Activate,
    /// Open these files or addresses.
    Open(Vec<String>),
}

fn name(app: &str) -> String {
    format!("os.doma.App.{app}")
}
fn path(app: &str) -> String {
    format!("/os/doma/App/{app}")
}

/// Hands `args` to the app if it runs already. True if this process has nothing more to do.
pub fn hand_over(app: &str, args: &[String]) -> bool {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        return false;
    };
    runtime.block_on(async {
        let asked = async {
            let bus = zbus::Connection::session().await?;
            tell(&bus, app, args).await
        };
        match tokio::time::timeout(SOON, asked).await {
            Ok(Ok(told)) => told,
            // Without a bus, or with one that doesn't answer, a second window is better than none.
            _ => false,
        }
    })
}

/// Tells the app that runs on this bus. False if there is none.
pub async fn tell(bus: &zbus::Connection, app: &str, args: &[String]) -> zbus::Result<bool> {
    let name = name(app);
    let owner = zbus::fdo::DBusProxy::new(bus).await?;
    if !owner.name_has_owner(name.as_str().try_into()?).await? {
        return Ok(false);
    }
    let mut about: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    if !token.is_empty() {
        about.insert("activation-token", token.as_str().into());
    }
    let (to, path) = (Some(name.as_str()), path(app));
    let interface = Some("org.freedesktop.Application");
    if args.is_empty() {
        bus.call_method(to, path.as_str(), interface, "Activate", &(about,))
            .await?;
    } else {
        bus.call_method(to, path.as_str(), interface, "Open", &(args, about))
            .await?;
    }
    Ok(true)
}

/// Takes calls for this app from now on, for as long as the connection lives.
pub async fn serve(
    bus: &zbus::Connection,
    app: &str,
    call: impl Fn(Call) + Send + Sync + 'static,
) -> zbus::Result<()> {
    let application = Application(Box::new(call));
    bus.object_server().at(path(app), application).await?;
    bus.request_name_with_flags(name(app), RequestNameFlags::DO_NOT_QUEUE)
        .await?;
    Ok(())
}

type About = HashMap<String, zbus::OwnedVariant>;

struct Application(Box<dyn Fn(Call) + Send + Sync>);

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, _about: About) {
        (self.0)(Call::Activate);
    }

    fn open(&self, files: Vec<String>, _about: About) {
        (self.0)(Call::Open(files));
    }

    fn activate_action(&self, _name: String, _values: Vec<zbus::OwnedVariant>, _about: About) {}
}
