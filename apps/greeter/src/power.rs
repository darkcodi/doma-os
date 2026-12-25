//! Restart and shut down, before anybody has signed in.

use crate::greeter::Leave;
use doma_platform::login::{self, Login, Logind};

/// Does it, or says why the computer stays on. A program may ask to wait, for example while an update is being written. Then
/// it stays on, and the owner can try again.
pub async fn leave(how: Leave) -> Result<(), String> {
    let bus = zbus::Connection::system()
        .await
        .map_err(|e| format!("The system bus doesn't answer: {e}."))?;
    let session = std::env::var("XDG_SESSION_ID").ok();
    leave_through(&Logind::start(&bus, session.as_deref()).await, how).await
}

/// [`leave`], for any [`Login`].
pub async fn leave_through(login: &dyn Login, how: Leave) -> Result<(), String> {
    let how = match how {
        Leave::Restart => login::Leave::Restart,
        Leave::ShutDown => login::Leave::ShutDown,
    };
    login.leave(how, false).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::login::FakeLogin;

    #[tokio::test]
    async fn it_leaves_or_says_who_is_in_the_way() {
        let login = FakeLogin::new();
        login.in_the_way(Some(("NixOS", "An update is being installed")));
        let why = leave_through(&login, Leave::Restart).await.unwrap_err();
        assert!(why.contains("NixOS"), "{why}");
        login.in_the_way(None);
        assert_eq!(leave_through(&login, Leave::ShutDown).await, Ok(()));
        while login.left().is_none() {
            tokio::task::yield_now().await;
        }
        assert_eq!(login.left(), Some(login::Leave::ShutDown));
    }
}
