//! An opt-in PipeWire capture socket for one verified group. The launcher
//! supplies its live Gate and keeps the ordinary PipeWire and PulseAudio
//! endpoints out of reach. The normal room continues to use its Pulse server.

use super::{App, Everywhere, Gate, Guard, Kind, Level, News, Request, Sound, Verdict};
use anyhow::{Result, ensure};
use doma_launch_proof::Identity;
use doma_permissions::Asking;
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::{os::unix::net::UnixListener, path::PathBuf, sync::Arc};
use tokio::io::unix::AsyncFd;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, watch};

mod native;

struct Capture {
    request: Request,
    pending: Option<Asking>,
    once: bool,
}

impl Capture {
    fn new(request: Request) -> Self {
        Self {
            request,
            pending: None,
            once: false,
        }
    }

    fn records(&mut self, gate: &dyn Gate, starts: bool) {
        self.once = false;
        self.pending = (starts && gate.look(&self.request) == Verdict::Ask)
            .then(|| gate.ask(self.request.clone()));
    }

    async fn answer(&mut self) -> Verdict {
        match &mut self.pending {
            Some(asked) => asked.await,
            None => std::future::pending().await,
        }
    }

    fn answered(&mut self, verdict: Verdict) {
        self.pending = None;
        self.once = verdict == Verdict::Yes;
    }

    fn allowed(&mut self, gate: &dyn Gate, (app, everywhere): &(App, Everywhere)) -> bool {
        let (kind, off) = match self.request {
            Request::Camera => (Kind::Camera, everywhere.camera_off),
            Request::Microphone => (Kind::Microphone, everywhere.microphone_off),
            _ => return false,
        };
        let level = app.level(kind);
        let current = gate.peek(&self.request);
        if off || level == Level::No || matches!(current, Verdict::No | Verdict::EmptyFolder) {
            self.records(gate, false);
            return false;
        }
        if level == Level::Yes {
            self.records(gate, false);
            return current == Verdict::Yes;
        }
        self.once
    }
}

/// The trusted launcher supplies a fresh listener, the verified app and the
/// corresponding gate. Dropping Sound closes this security context.
pub async fn managed(
    remote: Option<PathBuf>,
    listener: UnixListener,
    who: Identity,
    gate: Arc<dyn Gate>,
    now: watch::Receiver<(App, Everywhere)>,
) -> Result<Sound> {
    serve(
        remote,
        listener,
        who,
        gate,
        now,
        doma_launch_proof::registered,
    )
    .await
}

type Lookup = dyn Fn(BorrowedFd<'_>) -> io::Result<Option<Identity>> + Send + Sync;

pub(super) async fn serve(
    remote: Option<PathBuf>,
    listener: UnixListener,
    who: Identity,
    gate: Arc<dyn Gate>,
    mut now: watch::Receiver<(App, Everywhere)>,
    lookup: impl Fn(BorrowedFd<'_>) -> io::Result<Option<Identity>> + Send + Sync + 'static,
) -> Result<Sound> {
    ensure!(
        who.group != 0 && matches_app(&who, &now.borrow().0),
        "Wrong app for this sound service."
    );
    listener.set_nonblocking(true)?;
    let listener = tokio::net::UnixListener::from_std(listener)?;
    let mut first = Some(Channel::open(remote.clone(), &who).await?);
    let task = tokio::spawn(async move {
        let mut active = FuturesUnordered::new();
        loop {
            tokio::select! {
                change = now.changed() => {
                    if change.is_err() || !matches_app(&who, &now.borrow().0) { return; }
                }
                _ = active.next(), if !active.is_empty() => {}
                peer = listener.accept(), if active.len() < 8 => {
                    let Ok((app, _)) = peer else { return };
                    let Ok(fd) = doma_who::other_end(app.as_fd()) else { continue };
                    // SAFETY: the new pidfd belongs to this task. It is only
                    // borrowed for registration checks and never replaced.
                    let Ok(pin) = (unsafe { AsyncFd::register(fd) }) else { continue };
                    if !verified(&lookup, &pin, &who) { continue; }
                    let (remote, first, now) = (remote.clone(), first.take(), now.clone());
                    let (lookup, who, gate) = (&lookup, &who, &*gate);
                    active.push(async move {
                        let mut channel = match first {
                            Some(channel) => channel,
                            None => {
                                let Ok(channel) = Channel::open(remote, who).await else { return };
                                channel
                            }
                        };
                        tokio::select! {
                            biased;
                            _ = pin.readable() => {}
                            _ = channel.control.run(who, gate, now, lookup, &pin) => {}
                            _ = native::copy(&app, &channel.server) => {}
                            _ = native::copy(&channel.server, &app) => {}
                        }
                    });
                }
            }
        }
    });
    Ok(Sound { task, camera: None })
}

fn matches_app(who: &Identity, app: &App) -> bool {
    app.app == who.app && !app.everything
}

fn verified(lookup: &Lookup, pin: &AsyncFd<OwnedFd>, who: &Identity) -> bool {
    matches!(lookup(pin.as_fd()), Ok(Some(now)) if &now == who)
}

struct Channel {
    server: UnixStream,
    control: Control,
}

struct Control {
    guard: Guard,
    news: mpsc::UnboundedReceiver<News>,
    _open: io::PipeWriter,
}

impl Channel {
    async fn open(remote: Option<PathBuf>, who: &Identity) -> Result<Self> {
        // Preconnect while we still own the kernel-autobound listener.
        // PipeWire gets only this listener, never the one exposed to the app.
        let door = UnixListener::bind("")?;
        door.set_nonblocking(true)?;
        let server = UnixStream::connect_addr(&door.local_addr()?.into()).await?;
        let (closes, open) = io::pipe()?;
        let (guard, news) = Guard::managed(remote, door, closes.into(), who.clone()).await?;
        Ok(Self {
            server,
            control: Control {
                guard,
                news,
                _open: open,
            },
        })
    }
}

impl Control {
    async fn run(
        &mut self,
        who: &Identity,
        gate: &dyn Gate,
        mut now: watch::Receiver<(App, Everywhere)>,
        lookup: &Lookup,
        pin: &AsyncFd<OwnedFd>,
    ) {
        let mut microphone = Capture::new(Request::Microphone);
        let mut camera = Capture::new(Request::Camera);
        let mut given = (false, false);
        loop {
            {
                let state = now.borrow_and_update();
                if !matches_app(who, &state.0) || !verified(lookup, pin, who) {
                    return;
                }
                let mic = microphone.allowed(gate, &state);
                let video = camera.allowed(gate, &state);
                // Hiding globals alone does not revoke shared stream buffers.
                // End this native connection and let the app reconnect.
                if (given.0 && !mic) || (given.1 && !video) {
                    return;
                }
                if given != (mic, video) {
                    self.guard.devices(mic, video);
                    given = (mic, video);
                }
            }
            tokio::select! {
                change = now.changed() => if change.is_err() { return; },
                event = self.news.recv() => match event {
                    Some(News::Records(starts)) => microphone.records(gate, starts),
                    Some(News::Video(starts)) => camera.records(gate, starts),
                    Some(News::Connected) => {}
                    Some(News::Lost) | None => return,
                },
                answer = microphone.answer() => microphone.answered(answer),
                answer = camera.answer() => camera.answered(answer),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ask;
    impl Gate for Ask {
        fn look(&self, _: &Request) -> Verdict {
            Verdict::Ask
        }
        fn ask(&self, _: Request) -> Asking {
            Box::pin(async { Verdict::Yes })
        }
    }

    #[tokio::test]
    async fn capture_ends_with_the_stream_or_a_global_no_and_never_grants_the_other_device() {
        let mut state = (App::default(), Everywhere::default());
        state.0.levels.insert(Kind::Microphone, Level::Ask);
        state.0.levels.insert(Kind::Camera, Level::Ask);
        let mut camera = Capture::new(Request::Camera);
        let mut microphone = Capture::new(Request::Microphone);
        microphone.records(&Ask, true);
        let yes = microphone.answer().await;
        microphone.answered(yes);
        assert!(microphone.allowed(&Ask, &state));
        assert!(!camera.allowed(&Ask, &state));
        microphone.records(&Ask, false);
        assert!(!microphone.allowed(&Ask, &state));
        camera.records(&Ask, true);
        let yes = camera.answer().await;
        camera.answered(yes);
        assert!(camera.allowed(&Ask, &state));
        state.1.camera_off = true;
        assert!(!camera.allowed(&Ask, &state));
        state.1.camera_off = false;
        assert!(!camera.allowed(&Ask, &state));
    }
}
