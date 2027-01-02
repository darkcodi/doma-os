//! In a fresh network namespace the app and Firefox share one NFQUEUE.
//! Neither launch may keep using it after the other loses permission.

use super::*;
use crate::keys::BROWSERS;
use crate::workflow::sign_in::Handoff;

const FIREFOX: u32 = 2;

fn check_pair(app: (u32, &Identity), firefox: (u32, &Identity)) -> Result<()> {
    ensure!((app.0, firefox.0) == (MARK, FIREFOX));
    ensure!(app.1.group != firefox.1.group && BROWSERS.contains(&firefox.1.app.as_str()));
    Ok(())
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
        check_pair((MARK, &self.who), (FIREFOX, &browser.who))?;
        let _networks = Networks(self, browser);
        self.watch(browser.watch(async {
            work(&Handoff {
                caller: &self.who,
                browser: &browser.who,
                gate: self.gate.as_ref(),
                network: &browser.network,
            })
            .await?;
            Ok(End::Finished)
        }))
        .await
    }
}

// Close both groups, even on cancellation or a failure ending the first one.
struct Running<'a>(Option<[(&'a Broker, &'a Live); 2]>);

impl Running<'_> {
    fn stop(&mut self) -> Result<()> {
        if let Some(pair) = self.0.take() {
            let [one, two] = pair.map(|(broker, live)| {
                let sockets = live.network.revoke();
                fs::write(broker.group.folder().join("cgroup.kill"), "1")?;
                sockets.map(|_| ())
            });
            one?;
            two?;
        }
        Ok(())
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl Broker {
    /// The other half of a sign-in pair. The launcher installs both brokers
    /// before admitting any process. Never reuse the namespace for another pair.
    pub fn install_browser(group: Group, portal: OwnedFd, home: PathBuf) -> Result<Self> {
        ensure!(BROWSERS.contains(&group.identity().app.as_str()));
        Self::marked(group, portal, home, FIREFOX)
    }

    /// As for run(), reap and finish both launches after this returns.
    pub async fn run_pair<F, R>(
        &self,
        live: &Live,
        firefox: (&Self, &Live),
        queue: Queue,
        lookup: F,
        work: impl AsyncFnOnce(&Handoff<'_>) -> Result<()>,
    ) -> Result<End>
    where
        F: Fn(String) -> R + Clone + 'static,
        R: Future<Output = io::Result<Vec<IpAddr>>> + 'static,
    {
        let (other, browser) = firefox;
        ensure!(self.group.owner() == other.group.owner());
        let pair = [(self, live), firefox];
        for (broker, session) in pair {
            ensure!(broker.group.identity() == &session.who);
        }
        check_pair((self.mark, &live.who), (other.mark, &browser.who))?;
        let mut running = Running(Some(pair));
        let apps = pair.map(|(broker, session)| (broker.mark, session.network.clone()));
        let result = live
            .supervise_sign_in(browser, async |handoff| {
                tokio::select! {
                    result = Rc::new(queue).serve(&apps, lookup) => result.map_err(Into::into),
                    result = self.picks(live) => result,
                    result = other.picks(browser) => result,
                    result = work(handoff) => result,
                }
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
        let app = Identity {
            app: "one".into(),
            group: 81,
        };
        let mut browser = Identity {
            app: "firefox".into(),
            group: 82,
        };
        assert!(check_pair((MARK, &app), (FIREFOX, &browser)).is_ok());
        for marks in [(0, FIREFOX), (MARK, 0), (MARK, MARK), (FIREFOX, MARK)] {
            assert!(check_pair((marks.0, &app), (marks.1, &browser)).is_err());
        }
        assert!(check_pair((FIREFOX, &browser), (MARK, &app)).is_err());
        browser.group = app.group;
        assert!(check_pair((MARK, &app), (FIREFOX, &browser)).is_err());
    }
}
