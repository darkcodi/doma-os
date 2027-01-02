//! Revoking either side of a sign-in stops just the two related launches.

use super::*;
use crate::keys::BROWSERS;
use crate::workflow::sign_in::Handoff;

fn identities(app: &Identity, firefox: &Identity) -> Result<()> {
    ensure!(app.group != firefox.group && BROWSERS.contains(&firefox.app.as_str()));
    Ok(())
}

fn check_pair(app: (u32, &Identity), firefox: (u32, &Identity)) -> Result<()> {
    ensure!(app.0 != 0 && firefox.0 != 0 && app.0 != firefox.0);
    identities(app.1, firefox.1)
}

struct Networks<'a>(&'a Live, &'a Live);

impl Drop for Networks<'_> {
    fn drop(&mut self) {
        self.0.network.stop();
        self.1.network.stop();
    }
}

impl Live {
    /// Both subscriptions and fresh answers must be in place before delivery.
    /// A change on either side cancels the handoff, including a pending callback.
    pub async fn supervise_sign_in(
        &self,
        browser: &Live,
        work: impl AsyncFnOnce(&Handoff<'_>) -> Result<()>,
    ) -> Result<End> {
        identities(&self.who, &browser.who)?;
        let _networks = Networks(self, browser);
        // Keep both permission subscriptions active without copying the browser's
        // entire launch into each of the caller's nested supervision futures.
        let watched = Box::pin(browser.watch(async {
            Box::pin(work(&Handoff {
                caller: &self.who,
                browser: &browser.who,
                gate: self.gate.as_ref(),
                network: &browser.network,
            }))
            .await?;
            Ok(End::Finished)
        }));
        self.watch(watched).await
    }
}

// Close every related group even on cancellation or a failed socket close.
pub(super) struct Running<'a, const N: usize>(Option<[(&'a Broker, &'a Live); N]>);

impl<'a, const N: usize> Running<'a, N> {
    pub(super) fn new(groups: [(&'a Broker, &'a Live); N]) -> Self {
        Self(Some(groups))
    }

    pub(super) fn stop(&mut self) -> Result<()> {
        if let Some(groups) = self.0.take() {
            let results = groups.map(|(broker, live)| {
                let sockets = live.network.revoke();
                fs::write(broker.group.folder().join("cgroup.kill"), "1")?;
                sockets.map(|_| ())
            });
            for result in results {
                result?;
            }
        }
        Ok(())
    }
}

impl<const N: usize> Drop for Running<'_, N> {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl Broker {
    /// The other half of a sign-in pair. The launcher installs both brokers
    /// before admitting any process. The browser has its own fresh mark.
    pub fn install_browser(group: Group, portal: OwnedFd, home: PathBuf) -> Result<Self> {
        ensure!(BROWSERS.contains(&group.identity().app.as_str()));
        Self::marked(group, portal, home, true)
    }

    /// As for run(), reap and finish both launches after this returns.
    pub async fn run_pair(
        &self,
        live: &Live,
        firefox: (&Self, &Live),
        routes: &Routes,
        work: impl AsyncFnOnce(&Handoff<'_>) -> Result<()>,
    ) -> Result<End> {
        let (other, browser) = firefox;
        ensure!(!self.browser && other.browser);
        ensure!(self.group.owner() == other.group.owner());
        let pair = [(self, live), firefox];
        for (broker, session) in pair {
            ensure!(broker.group.identity() == &session.who);
        }
        check_pair((self.mark, &live.who), (other.mark, &browser.who))?;
        let mut running = Running::new(pair);
        let _app = self.register_network(live, routes)?;
        let _browser = other.register_network(browser, routes)?;
        let result = live
            .supervise_sign_in(browser, async |handoff| {
                let browser_files = Box::pin(other.with_files(browser, Box::pin(work(handoff))));
                self.with_files(live, browser_files).await
            })
            .await;
        running.stop()?;
        live.answers.tell_used().await;
        browser.answers.tell_used().await;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_needs_distinct_marks_and_a_separate_browser() {
        const MARK: u32 = 101;
        const FIREFOX: u32 = 77;
        let app = Identity {
            app: "one".into(),
            group: 81,
        };
        let mut browser = Identity {
            app: "firefox".into(),
            group: 82,
        };
        assert!(check_pair((MARK, &app), (FIREFOX, &browser)).is_ok());
        assert!(check_pair((FIREFOX, &app), (MARK, &browser)).is_ok());
        for marks in [(0, FIREFOX), (MARK, 0), (MARK, MARK), (FIREFOX, FIREFOX)] {
            assert!(check_pair((marks.0, &app), (marks.1, &browser)).is_err());
        }
        assert!(check_pair((FIREFOX, &browser), (MARK, &app)).is_err());
        browser.group = app.group;
        assert!(check_pair((MARK, &app), (FIREFOX, &browser)).is_err());
    }
}
