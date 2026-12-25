//! Hears from logind when the computer goes to sleep and when it wakes up.

use doma_platform::login::{Event, Login, Logind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sleep {
    Coming,
    Over,
}

/// Tells about every sleep, for as long as logind is there. Without it, nothing sleeps.
pub async fn listen(tell: impl Fn(Sleep) + Send + 'static) {
    let bus = match zbus::Connection::system().await {
        Ok(bus) => bus,
        Err(e) => {
            tracing::info!(
                "There is no system bus, so nobody will say when the computer sleeps: {e}"
            );
            return;
        }
    };
    let session = std::env::var("XDG_SESSION_ID").ok();
    let logind = Logind::start(&bus, session.as_deref()).await;
    follow(&logind, tell).await;
}

/// [`listen`], for any [`Login`].
pub async fn follow(login: &dyn Login, tell: impl Fn(Sleep)) {
    let mut events = login.events();
    while let Some(event) = events.next().await {
        match event {
            Event::SleepComing => tell(Sleep::Coming),
            Event::Woke => tell(Sleep::Over),
            Event::Lock | Event::Unlock | Event::ShuttingDown => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::login::FakeLogin;
    use std::sync::Arc;
    use tokio::sync::mpsc::unbounded_channel;

    #[tokio::test]
    async fn sleep_is_heard_and_nothing_else() {
        let login = Arc::new(FakeLogin::new());
        let (tell, mut heard) = unbounded_channel();
        // The fake sends to those who listen already.
        let following = login.clone();
        let follow = async move {
            follow(&*following, move |sleep| {
                let _ = tell.send(sleep);
            })
            .await
        };
        tokio::pin!(follow);
        assert!(futures_util::poll!(&mut follow).is_pending());
        for event in [Event::Lock, Event::SleepComing, Event::Unlock, Event::Woke] {
            login.event(event);
        }
        assert!(futures_util::poll!(&mut follow).is_pending());
        assert_eq!(heard.try_recv(), Ok(Sleep::Coming));
        assert_eq!(heard.try_recv(), Ok(Sleep::Over));
        assert!(heard.try_recv().is_err());
    }
}
