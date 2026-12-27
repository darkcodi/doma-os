//! The same promises, kept by every fake in memory and by every real adapter.
//!
//! The real adapters talk to stand-ins for the services, on a message bus that each test starts for itself. No test
//! touches a service of the computer it runs on.

mod backlight;
mod bluetooth;
mod bus;
mod drives;
mod login;
mod mock;
mod network;
mod power;
mod region;
mod sound;
mod tailscale;

use std::fmt::Debug;
use std::time::Duration;
use tokio::sync::watch;

/// Far more than anything here takes. Only a failing test waits this long.
const DEADLINE: Duration = Duration::from_secs(20);

/// The deadline of the adapters. Long enough for a busy computer, and short enough for the tests that wait for its end.
const PATIENCE: Duration = Duration::from_millis(1500);

/// For adapters whose service is known not to answer.
const SHORT: Duration = Duration::from_millis(50);

/// Waits until the state is as described, and returns it.
#[track_caller]
fn until<S: Clone + Debug + Send + Sync>(
    state: &mut watch::Receiver<S>,
    what: impl FnMut(&S) -> bool + Send,
) -> impl Future<Output = S> + Send {
    let place = std::panic::Location::caller();
    async move {
        let found = tokio::time::timeout(DEADLINE, state.wait_for(what)).await;
        match found.map(|state| state.map(|state| state.clone())) {
            Ok(Ok(state)) => state,
            Ok(Err(_)) => panic!("{place}: the adapter ended"),
            Err(_) => panic!("{place}: it stays {:#?}", state.borrow()),
        }
    }
}

/// Lets everything else run until this is true.
async fn when(mut what: impl FnMut() -> bool) {
    while !what() {
        tokio::task::yield_now().await;
    }
}

/// Ends a test that hangs.
async fn soon<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(2 * DEADLINE, work)
        .await
        .expect("this takes far too long")
}

/// Runs each promise against the fake and against the real adapter.
macro_rules! contract {
    ($($promise:ident),+ $(,)?) => {
        contract!(fake: $($promise),+);
        mod real {
            $(#[tokio::test]
            async fn $promise() {
                crate::soon(super::$promise(&super::Real::new().await)).await;
            })+
        }
    };
    // Until there is a real one.
    (fake: $($promise:ident),+ $(,)?) => {
        mod fake {
            $(#[tokio::test]
            async fn $promise() {
                crate::soon(super::$promise(&super::Fake::new().await)).await;
            })+
        }
    };
}
use contract;
