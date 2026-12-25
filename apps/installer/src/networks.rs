//! The network, for a window that doesn't wait for it.

use doma_platform::network::Network;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::OnceCell;

type Found = Option<Arc<dyn Network>>;
type Finding = Pin<Box<dyn Future<Output = Found> + Send>>;

/// The network service, once somebody has found it. That takes seconds if the service hangs, and an installation from a
/// full drive needs no network at all.
#[derive(Clone)]
pub struct Networks {
    find: Arc<dyn Fn() -> Finding + Send + Sync>,
    found: Arc<OnceCell<Found>>,
}

impl Networks {
    /// `find` runs beside the window, once. `None` means that there is no such service.
    pub fn new<F>(find: impl Fn() -> F + Send + Sync + 'static) -> Networks
    where
        F: Future<Output = Found> + Send + 'static,
    {
        Networks {
            find: Arc::new(move || Box::pin(find())),
            found: Arc::default(),
        }
    }

    pub async fn get(&self) -> Found {
        self.found.get_or_init(|| (self.find)()).await.clone()
    }
}
