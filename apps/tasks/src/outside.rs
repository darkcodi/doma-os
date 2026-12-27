//! What is outside of the window: the kernel's files, the processes that somebody ends, and other parts of Doma.

use crate::app::{Msg, Whom};
use doma_bus::SessionProxy;
use doma_processes::{Asked, Held, Reader, end, files, me, threads};
use doma_taskbar::installed::Places;
use doma_taskbar::pictures::read_all;
use doma_toolkit::Cx;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// The word with which this program ends something as root, see `main.rs`.
pub const END: &str = "--end";
/// How long a part of Doma may take to answer.
const SOON: Duration = Duration::from_secs(5);

pub trait Outside: 'static {
    /// Tells [`Msg::Looked`].
    fn look(&mut self, cx: &mut Cx<Msg>);
    /// Tells [`Msg::Details`] about one process.
    fn details(&mut self, whom: Whom, cx: &mut Cx<Msg>);
    /// Ends the app behind a window at once, and tells [`Msg::Done`]. The session manager does it, so that one of Doma's own apps
    /// doesn't come back.
    fn end_app(&mut self, whom: Whom, cx: &mut Cx<Msg>);
    /// Ends these, in this order. Each has three seconds to do it by itself. Tells [`Msg::Done`].
    fn end(&mut self, whom: Vec<Whom>, cx: &mut Cx<Msg>);
    /// Stops a process where it is, or lets it go on. Tells [`Msg::Done`].
    fn hold(&mut self, whom: Whom, on: bool, cx: &mut Cx<Msg>);
    /// Opens an app with these files. Tells [`Msg::Done`].
    fn open(&mut self, app: String, files: Vec<String>, cx: &mut Cx<Msg>);
    /// Tells [`Msg::Apps`]: what is installed, for names and icons.
    fn apps(&mut self, cx: &mut Cx<Msg>);
    /// Tells [`Msg::Pictures`].
    fn pictures(&mut self, files: Vec<PathBuf>, cx: &mut Cx<Msg>);
}

/// The computer that this runs on.
#[derive(Default)]
pub struct Here {
    reader: Arc<Mutex<Reader>>,
}

impl Outside for Here {
    fn look(&mut self, cx: &mut Cx<Msg>) {
        let reader = self.reader.clone();
        cx.work(move || {
            let mut reader = reader.lock().unwrap_or_else(PoisonError::into_inner);
            Msg::Looked(Box::new(reader.look()))
        });
    }

    fn details(&mut self, whom: Whom, cx: &mut Cx<Msg>) {
        cx.work(move || {
            let proc = std::path::Path::new("/proc");
            Msg::Details(whom.key, threads(proc, whom.key.0), files(proc, whom.key.0))
        });
    }

    fn end(&mut self, whom: Vec<Whom>, cx: &mut Cx<Msg>) {
        cx.spawn(async move { Msg::Done(end_each(whom).await) });
    }

    fn end_app(&mut self, whom: Whom, cx: &mut Cx<Msg>) {
        cx.spawn(async move { Msg::Done(end_app(whom).await) });
    }

    fn hold(&mut self, whom: Whom, on: bool, cx: &mut Cx<Msg>) {
        cx.work(move || {
            let held = Held::new(whom.key.0, whom.key.1).and_then(|held| match held {
                Some(held) => held.hold(on).map(drop),
                None => Ok(()),
            });
            Msg::Done(held.map_err(|error| refused(&whom.name, &error.to_string())))
        });
    }

    fn open(&mut self, app: String, files: Vec<String>, cx: &mut Cx<Msg>) {
        cx.activation_token(move |token| Msg::Open(app, files, token));
    }

    fn apps(&mut self, cx: &mut Cx<Msg>) {
        let places = Places::from_environment(|name| std::env::var_os(name));
        cx.work(move || Msg::Apps(places.read()));
    }

    fn pictures(&mut self, files: Vec<PathBuf>, cx: &mut Cx<Msg>) {
        cx.work(move || Msg::Pictures(read_all(files)));
    }
}

/// Opens an app through the session manager, which gives it the environment that every app has.
pub async fn open(app: String, files: Vec<String>, token: String) -> Result<(), String> {
    let opened = async {
        let bus = zbus::Connection::session().await?;
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        SessionProxy::new(&bus)
            .await?
            .open(&app, &files, &token)
            .await
    };
    match tokio::time::timeout(SOON, opened).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(zbus::Error::MethodError(_, Some(why), _))) => Err(why),
        Ok(Err(error)) => {
            tracing::warn!("{app} can't be opened: {error}");
            Err(format!("“{app}” can't be opened."))
        }
        Err(_) => {
            Err("The part of Doma that starts apps doesn't answer. Try again in a moment.".into())
        }
    }
}

async fn end_each(whom: Vec<Whom>) -> Result<(), String> {
    let (apps, others): (Vec<Whom>, Vec<Whom>) = whom.into_iter().partition(|one| one.is_doma_app);
    for app in apps {
        let key = app.key;
        let asked = move || Held::new(key.0, key.1)?.map_or(Ok(true), |held| held.ask());
        let has_ended = tokio::task::spawn_blocking(asked).await;
        if !matches!(has_ended, Ok(Ok(true))) {
            end_app(app).await?;
        }
    }
    blocking(others, Asked::First).await
}

async fn end_app(whom: Whom) -> Result<(), String> {
    let (pid, start) = whom.key;
    // Somebody may have looked at the question for a long time.
    if Reader::default()
        .process(pid)
        .is_none_or(|process| process.start != start)
    {
        return Ok(());
    }
    let ended = async {
        let bus = zbus::Connection::session().await?;
        SessionProxy::new(&bus).await?.end(pid as u32).await
    };
    if let Ok(Ok(())) = tokio::time::timeout(SOON, ended).await {
        return Ok(());
    }
    // Then without it.
    blocking(vec![whom], Asked::No).await
}

async fn blocking(whom: Vec<Whom>, asked: Asked) -> Result<(), String> {
    let work = tokio::task::spawn_blocking(move || end_all(&whom, asked));
    work.await.unwrap_or_else(|error| Err(error.to_string()))
}

/// Everything of somebody else goes to root together, so that `sudo` asks at most once, if it asks at all.
fn end_all(whom: &[Whom], asked: Asked) -> Result<(), String> {
    let (own, others): (Vec<&Whom>, Vec<&Whom>) = whom.iter().partition(|one| one.user == me());
    for one in own {
        end(one.key.0, one.key.1, asked).map_err(|error| refused(&one.name, &error.to_string()))?;
    }
    let Some(first) = others.first() else {
        return Ok(());
    };
    let name = &first.name;
    let program = std::env::current_exe().map_err(|error| refused(name, &error.to_string()))?;
    let how = if asked == Asked::First {
        "first"
    } else {
        "now"
    };
    let numbers = others
        .iter()
        .flat_map(|one| [one.key.0.to_string(), one.key.1.to_string()]);
    // In Doma, the owner may do this without a password (docs/SECURITY.md). Elsewhere this says no, and doesn't ask in a
    // terminal that nobody sees.
    let done = Command::new("sudo")
        .args(["-n", "--"])
        .arg(program)
        .args([END, how])
        .args(numbers)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| refused(name, &error.to_string()))?;
    match done.status.success() {
        true => Ok(()),
        false => Err(refused(name, String::from_utf8_lossy(&done.stderr).trim())),
    }
}

fn refused(name: &str, why: &str) -> String {
    match why.is_empty() {
        true => format!("“{name}” is still there. You may not end it."),
        false => format!("“{name}” is still there. Linux says: {why}."),
    }
}
