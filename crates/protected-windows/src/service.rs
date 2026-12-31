//! The way to the guard. It connects with the first question. If nobody answers, the question fails, and the next one tries again.

use doma_bus::Error;
use doma_guard::files::{Files, Seen, State, Step};
use futures_util::StreamExt;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::OnceCell;
use zbus::Connection;

/// An answer that takes its time. The error is a sentence for the owner.
pub type Answer<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// Hears that the list is another one now, or that the guard is there again.
pub type Tell = Arc<dyn Fn() + Send + Sync>;

/// What the windows ask. Every call returns at once.
pub trait Protection: Send + Sync + 'static {
    fn state(&self) -> Answer<State>;
    /// One after the other. The first one that can't be ends it.
    fn change(&self, steps: Vec<Step>) -> Answer<()>;
    /// What a program is, by its whole path, or by `app:` and an ID.
    fn look(&self, program: String) -> Answer<Seen>;
    /// Who has something open in this folder.
    fn using(&self, folder: PathBuf) -> Answer<Vec<Seen>>;
    /// Tells of changes for as long as it runs.
    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

/// The real one.
#[derive(Clone, Default)]
pub struct Guard(Arc<OnceCell<Files>>);

impl Guard {
    /// Over a connection to the system bus that is there already.
    pub async fn over(bus: &Connection) -> Result<Guard, String> {
        let files = Files::on(bus).await.map_err(in_words)?;
        Ok(Guard(Arc::new(OnceCell::new_with(Some(files)))))
    }

    async fn files(&self) -> Result<Files, String> {
        let files = self.0.get_or_try_init(Files::system).await;
        files.cloned().map_err(in_words)
    }

    fn ask<T, F>(&self, ask: impl FnOnce(Files) -> F + Send + 'static) -> Answer<T>
    where
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        let guard = self.clone();
        Box::pin(async move { ask(guard.files().await?).await.map_err(in_words) })
    }
}

/// `The part of Doma that protects files doesn't answer.` or what the guard says itself.
pub fn in_words(error: Error) -> String {
    match error {
        Error::Bus(error) => {
            tracing::warn!("The guard: {error}");
            GONE.into()
        }
        error => error.to_string(),
    }
}

/// The files stay protected without the guard, because the kernel does that. Only nobody can change the list.
pub const GONE: &str = "The part of Doma that looks after this doesn't answer. Try again in a moment, or restart the computer.";

impl Protection for Guard {
    fn state(&self) -> Answer<State> {
        self.ask(|files| async move { files.state().await })
    }

    fn change(&self, steps: Vec<Step>) -> Answer<()> {
        self.ask(|files| async move {
            for step in &steps {
                files.change(step).await?;
            }
            Ok(())
        })
    }

    fn look(&self, program: String) -> Answer<Seen> {
        self.ask(|files| async move { files.look(&program).await })
    }

    fn using(&self, folder: PathBuf) -> Answer<Vec<Seen>> {
        self.ask(|files| async move { files.using(&folder).await })
    }

    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let guard = self.clone();
        Box::pin(async move {
            let listen = async {
                let files = guard.files().await?;
                let bus = |error: zbus::Error| in_words(error.into());
                let changed = files.proxy().receive_files_changed().await;
                let mut changed = changed.map_err(bus)?;
                let owner = files.proxy().inner().receive_owner_changed().await;
                let mut owner = owner.map_err(bus)?;
                // Something may have changed since the first question and before anybody listened.
                tell();
                loop {
                    tokio::select! {
                        Some(_) = changed.next() => tell(),
                        Some(_) = owner.next() => tell(),
                        else => return Ok::<(), String>(()),
                    }
                }
            };
            if let Err(why) = listen.await {
                tracing::warn!("Changes of what is protected don't show by themselves: {why}");
            }
        })
    }
}
