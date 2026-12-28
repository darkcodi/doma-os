//! Changes what the keys of the live desktop write. Its layouts are in its profile, as everywhere, so that they are still there
//! if a part of the desktop starts again.

use doma_profile::{Change, Computers};
use std::pin::Pin;
use std::sync::Arc;

type Done = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

/// Whoever can do that.
#[derive(Clone)]
pub struct Typing(Arc<dyn Fn(String) -> Done + Send + Sync>);

impl Typing {
    pub fn new<F>(change: impl Fn(String) -> F + Send + Sync + 'static) -> Typing
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        Typing(Arc::new(move |layouts| Box::pin(change(layouts))))
    }

    /// The profile service of this session.
    pub fn of_the_session() -> Typing {
        Typing::new(
            |layouts| async move { apply(layouts).await.map_err(|error| error.to_string()) },
        )
    }

    /// Types with these layouts from now on, written as in a profile.
    pub async fn change(&self, layouts: String) -> Result<(), String> {
        (self.0)(layouts).await
    }
}

async fn apply(layouts: String) -> zbus::Result<()> {
    let change = Change::Set {
        key: "system.keyboard".into(),
        value: layouts.into(),
        computers: Computers::All,
    };
    let changes =
        serde_json::to_string(&[change]).map_err(|e| zbus::Error::Failure(e.to_string()))?;
    let bus = zbus::Connection::session().await?;
    let profile = doma_bus::ProfileProxy::new(&bus).await?;
    profile.apply(&changes).await.map(drop)
}
