//! An opt-in PipeWire capture socket for one verified group. The launcher
//! supplies its live Gate and keeps the ordinary PipeWire and PulseAudio
//! endpoints out of reach. The normal room continues to use its Pulse server.

use super::{App, Everywhere, Gate, Guard, Kind, Level, News, Request, Sound, Verdict};
use anyhow::{Result, ensure};
use doma_launch_proof::Identity;
use doma_permissions::Asking;
use std::{os::unix::net::UnixListener, path::PathBuf, sync::Arc};
use tokio::sync::watch;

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
        self.pending = starts.then(|| gate.may(self.request.clone()));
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
        self.once || (level == Level::Yes && current == Verdict::Yes)
    }
}

/// The trusted launcher supplies a fresh listener, the verified app and the
/// corresponding gate. Dropping Sound closes this security context.
pub async fn managed(
    remote: Option<PathBuf>,
    listener: UnixListener,
    who: Identity,
    gate: Arc<dyn Gate>,
    mut now: watch::Receiver<(App, Everywhere)>,
) -> Result<Sound> {
    let matches = |app: &App| app.app == who.app && !app.everything;
    ensure!(
        who.group != 0 && matches(&now.borrow().0),
        "Wrong app for this sound service."
    );
    listener.set_nonblocking(true)?;
    let (closes, open) = std::io::pipe()?;
    let (guard, mut news) = Guard::managed(remote, listener, closes.into(), who.clone()).await?;
    let task = tokio::spawn(async move {
        let _open = open;
        let mut microphone = Capture::new(Request::Microphone);
        let mut camera = Capture::new(Request::Camera);
        loop {
            {
                let state = now.borrow_and_update();
                if state.0.app != who.app || state.0.everything {
                    return;
                }
                guard.devices(
                    microphone.allowed(&*gate, &state),
                    camera.allowed(&*gate, &state),
                );
            }
            tokio::select! {
                change = now.changed() => if change.is_err() { return; },
                event = news.recv() => match event {
                    Some(News::Records(starts)) => microphone.records(&*gate, starts),
                    Some(News::Video(starts)) => camera.records(&*gate, starts),
                    Some(News::Connected) => {}
                    Some(News::Lost) | None => return,
                },
                answer = microphone.answer() => microphone.answered(answer),
                answer = camera.answer() => camera.answered(answer),
            }
        }
    });
    Ok(Sound { task, camera: None })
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
