//! What the window asks of the rest of the desktop. Nothing that a program has written is ever run from here, and nothing gets
//! words of it but the address itself.

use std::{
    path::PathBuf,
    pin::Pin,
    process::{Command, Stdio},
    sync::Arc,
};

use doma_bus::{SessionProxy, handler};
use zbus::Connection;

use crate::{risk::Source, script};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wish {
    /// A script as a text in Notepad: what these addresses have, or what was decoded already. Nothing runs it.
    Read {
        from: Vec<Source>,
        decoded: Option<String>,
        token: String,
    },
    /// An address, or a file by its whole path. The token lets what opens come to the front.
    Open { target: String, token: String },
    /// The window System Properties.
    About,
    /// Another window of Terminal, in this folder.
    Window(Option<PathBuf>),
    /// A group of its own for this program, a shell in a tab. So the desktop goes before whatever it starts.
    Group(u32),
}

pub type Answer = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
/// Who fulfills them. A test only writes them down.
pub type Ask = Arc<dyn Fn(Wish) -> Answer + Send + Sync>;

/// The desktop that runs.
pub fn desktop() -> Ask {
    Arc::new(|wish| Box::pin(fulfill(wish)))
}

async fn fulfill(wish: Wish) -> Result<(), String> {
    match wish {
        Wish::Open { target, token } => {
            // Explorer finds the app for a file, and shows a folder itself.
            let app = match target.as_str() {
                file if file.starts_with('/') => Some("explorer".to_string()),
                mail if mail.starts_with("mailto:") => handler::find(handler::MAIL),
                _ => handler::find(handler::WEB),
            };
            let app = app
                .ok_or("No app for this kind of address is installed. You find one in Software.")?;
            start(&app, &[&target], &token).await
        }
        Wish::Read {
            from,
            decoded,
            token,
        } => {
            let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
            let folder = runtime.ok_or("There is no folder to keep it in.")?;
            let work = move || match decoded {
                Some(text) if from.is_empty() => script::show(&folder, &text),
                _ => script::load(&folder, &from),
            };
            let files = tokio::task::spawn_blocking(work).await;
            let files = files.map_err(|error| error.to_string())??;
            let files: Vec<String> = files
                .iter()
                .map(|file| file.to_string_lossy().into_owned())
                .collect();
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            start("notepad", &files, &token).await
        }
        Wish::About => start("about", &[], "").await,
        Wish::Window(folder) => another_window(folder),
        Wish::Group(pid) => {
            let asked = async {
                let bus = Connection::session().await?;
                SessionProxy::new(&bus).await?.separate_tab(pid).await
            };
            // Nobody has to know. Without it, everything works, and a build may be in the way.
            if let Err(error) = asked.await {
                tracing::debug!("{pid} stays in the group of Terminal: {error}");
            }
            Ok(())
        }
    }
}

async fn start(app: &str, files: &[&str], token: &str) -> Result<(), String> {
    let started = async {
        let bus = Connection::session().await?;
        SessionProxy::new(&bus).await?.open(app, files, token).await
    };
    started.await.map(drop).map_err(|error: zbus::Error| {
        tracing::warn!("{app} doesn't open: {error}");
        "It can’t be opened now, because the session doesn’t answer.".to_string()
    })
}

/// It is a program of its own, and stays when this one ends.
fn another_window(folder: Option<PathBuf>) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut command = Command::new(program);
    if let Some(folder) = folder {
        command.arg("--folder").arg(folder);
    }
    let started = command.stdin(Stdio::null()).spawn();
    let mut child = started.map_err(|error| format!("Another window can’t open: {error}."))?;
    // Somebody has to hear when it ends.
    std::thread::spawn(move || child.wait());
    Ok(())
}
