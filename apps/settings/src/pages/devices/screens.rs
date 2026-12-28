//! The screens, as the compositor has them, over a connection of its own to `desktop.sock`.

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;
use std::sync::Arc;

use doma_desktop::several::Several;
use doma_desktop::{Client, ClientEvent, Refusal, ToCompositor, ToProgram, Topic, code};
use doma_profile::{Display, Projection};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::{mpsc, oneshot, watch};

use super::Known;
use super::displays::{Mode, SECONDS, Screen, Seen};
use crate::service::{Answer, Fault, FaultKind};

/// What the page Displays asks of the compositor. The state follows by itself, whoever changes something.
pub trait Screens: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<Known<Seen>>;

    /// Shows a layout and starts the countdown after which the previous one returns.
    fn try_layout(&self, displays: Vec<Display>) -> Answer<()>;

    fn keep(&self) -> Answer<()>;

    fn go_back(&self) -> Answer<()>;

    /// Shows this on the screens that are plugged in, and goes back after so many seconds without a yes. What comes of it is in the
    /// state.
    fn project(&self, show: Projection, seconds: Option<u32>);
}

/// Not `settings`, which is the connection of the window with its controls.
const APP: &str = "settings-displays";
const BUILD: &str = env!("CARGO_PKG_VERSION");

type Question = Box<dyn FnOnce(u64) -> ToCompositor + Send>;
type Reply = oneshot::Sender<Result<(), Fault>>;

/// What the connection should send.
enum Word {
    Ask(Question, Reply),
    /// Nobody answers it.
    Say(Box<ToCompositor>),
}

/// The compositor of this session. The connection ends when this value is dropped. A layout on trial goes on without it.
pub struct Compositor {
    ask: mpsc::UnboundedSender<Word>,
    state: watch::Receiver<Known<Seen>>,
}

impl Compositor {
    /// Connects to the desktop that Control Panel runs in.
    pub fn connect() -> Result<Arc<dyn Screens>, Fault> {
        match Client::connect(APP, BUILD) {
            Ok(Some(client)) => Compositor::start(client),
            Ok(None) => Err(Fault::new(
                "Control Panel runs on another desktop, which looks after the screens itself.",
            )),
            Err(_) => Err(gone()),
        }
    }

    /// The same with a socket of your choice.
    pub fn connect_to(socket: &Path) -> Result<Arc<dyn Screens>, Fault> {
        Compositor::start(Client::connect_to(socket, APP, BUILD).map_err(|_| gone())?)
    }

    /// Needs a tokio runtime, which then does the rest.
    fn start(mut client: Client) -> Result<Arc<dyn Screens>, Fault> {
        client.send(&ToCompositor::Watch {
            what: vec![Topic::Displays],
        });
        let ready = client.as_fd().try_clone_to_owned().map_err(|_| gone())?;
        // SAFETY: an `OwnedFd` has the same open descriptor for as long as it exists, and it moves into the `AsyncFd`.
        let ready = unsafe { AsyncFd::register_with_interest(ready, Interest::READABLE) }
            .map_err(|_| gone())?;
        let (tell, state) = watch::channel(Known::NotYet);
        let (ask, asked) = mpsc::unbounded_channel();
        tokio::spawn(run(client, ready, asked, tell));
        Ok(Arc::new(Compositor { ask, state }))
    }

    fn ask(&self, question: impl FnOnce(u64) -> ToCompositor + Send + 'static) -> Answer<()> {
        let (reply, answer) = oneshot::channel();
        // If nobody takes the question, the reply is dropped with it, and the answer says so.
        let _ = self.ask.send(Word::Ask(Box::new(question), reply));
        Box::pin(async move { answer.await.unwrap_or_else(|_| Err(gone())) })
    }
}

impl Screens for Compositor {
    fn state(&self) -> watch::Receiver<Known<Seen>> {
        self.state.clone()
    }

    fn try_layout(&self, displays: Vec<Display>) -> Answer<()> {
        self.ask(move |request| ToCompositor::TryDisplays {
            request,
            displays,
            seconds: SECONDS,
        })
    }

    fn keep(&self) -> Answer<()> {
        self.ask(|request| ToCompositor::KeepDisplays { request })
    }

    fn go_back(&self) -> Answer<()> {
        self.ask(|request| ToCompositor::DropDisplays { request })
    }

    fn project(&self, show: Projection, seconds: Option<u32>) {
        // If the connection is gone, the page hears of that anyway.
        let _ = self
            .ask
            .send(Word::Say(Box::new(ToCompositor::Project { show, seconds })));
    }
}

fn gone() -> Fault {
    Fault {
        kind: FaultKind::Gone,
        text: "The desktop doesn't answer, so the screens can't be changed right now.".into(),
    }
}

async fn run(
    mut client: Client,
    ready: AsyncFd<OwnedFd>,
    mut asked: mpsc::UnboundedReceiver<Word>,
    tell: watch::Sender<Known<Seen>>,
) {
    let mut waiting: HashMap<u64, Reply> = HashMap::new();
    loop {
        let events = tokio::select! {
            guard = ready.readable() => match guard {
                Ok(mut guard) => {
                    let events = client.dispatch();
                    guard.clear_ready();
                    events
                }
                Err(_) => vec![ClientEvent::Gone],
            },
            question = asked.recv() => {
                match question {
                    Some(Word::Ask(question, reply)) => {
                        waiting.insert(client.ask(question), reply);
                    }
                    Some(Word::Say(line)) => client.send(&line),
                    None => return,
                }
                continue;
            }
        };
        for event in events {
            let line = match event {
                ClientEvent::Line(line) => line,
                ClientEvent::Gone => {
                    tell.send_replace(Known::Gone(gone().text));
                    // Dropping the replies answers whoever still waits.
                    return;
                }
            };
            let request = line.request();
            match line {
                ToProgram::Displays {
                    list,
                    unconfirmed,
                    seconds,
                    screens,
                    projection,
                    copies,
                    was,
                } => {
                    let several = Several::of(&screens, projection);
                    let ours = unconfirmed && was.is_none();
                    tell.send_replace(Known::Seen(Seen {
                        screens: described(list, screens, &copies),
                        trial: ours.then(|| seconds.unwrap_or(SECONDS)),
                        several,
                    }));
                }
                ToProgram::Done(done) => {
                    if let Some(reply) = waiting.remove(&done.request) {
                        let answer = done.into_result().map(|_| ());
                        let _ = reply.send(answer.map_err(|refusal| Fault::new(refusal.message)));
                    }
                }
                // There is no window behind this connection, so all of it is done already.
                ToProgram::Sync { request }
                | ToProgram::Idle { request }
                | ToProgram::Save { request } => client.answer(request, Ok(())),
                _ => {
                    if let Some(request) = request {
                        let refusal = Refusal::new(
                            code::UNSUPPORTED,
                            "This connection is only for the screens.",
                        );
                        client.answer(request, Err::<(), _>(refusal));
                    }
                }
            }
        }
    }
}

/// Puts what a screen shows and what it can do together. One that is plugged in and has no place on the desktop is off, except for
/// the panel behind a closed lid: nobody looks for that one here.
fn described(
    list: Vec<Display>,
    screens: Vec<doma_desktop::Screen>,
    copies: &[String],
) -> Vec<Screen> {
    let mut known: Vec<Screen> = Vec::new();
    for screen in screens.into_iter().filter(|screen| !screen.closed) {
        let modes: Vec<Mode> = screen
            .modes
            .iter()
            .map(|mode| Mode {
                width: mode.width,
                height: mode.height,
                refresh: mode.refresh,
            })
            .collect();
        let shown = list.iter().find(|display| display.name == screen.name);
        // The first mode is as good as any for one that is off.
        let display = shown.cloned().or_else(|| {
            modes.first().map(|mode| Display {
                main: false,
                name: screen.name.clone(),
                on: false,
                x: 0,
                y: 0,
                width: mode.width,
                height: mode.height,
                refresh: mode.refresh,
                scale: 1.0,
                rotation: 0,
            })
        });
        known.extend(display.map(|display| Screen {
            display,
            title: match screen.built_in {
                true => "Laptop".into(),
                false => screen.title,
            },
            modes,
            copy: copies.contains(&screen.name),
        }));
    }
    for display in list {
        if !known
            .iter()
            .any(|screen| screen.display.name == display.name)
        {
            known.push(Screen {
                display,
                title: String::new(),
                modes: Vec::new(),
                copy: false,
            });
        }
    }
    known
}
