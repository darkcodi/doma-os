//! The questions, one after the other. An app waits in here until the owner has decided.

use crate::runs::{Run, now};
use crate::service::{Service, State, Whose};
use crate::sight::Eyes;
use doma_bus::AskProxy;
use doma_permissions::{Answer, Question, Request, Verdict};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, oneshot};
use tokio::time::Instant;

/// So many different questions of one app can wait. An app that opens a thousand files at once gets a no for the rest, and can try
/// again.
const MOST: usize = 64;
/// The window with the question gives up after the same time as this service, and says it as if somebody had closed it.
const NEARLY: Duration = Duration::from_secs(2);

/// A question that nobody has answered.
pub(crate) struct Open {
    pub app: String,
    pub request: Request,
    /// Who waits for the answer: the run, if it was one, and where the answer goes. Dropping that means no.
    pub waiting: Vec<Waiting>,
    /// Rings when it is decided or nobody waits any more.
    pub over: Arc<Notify>,
    /// Seconds since 1970.
    asked: i64,
    until: Instant,
}

pub(crate) struct Waiting {
    pub run: Option<String>,
    process: Arc<crate::caller::Process>,
    answer: oneshot::Sender<Verdict>,
    deadline: Option<Instant>,
}

impl Open {
    /// A duplicate can still be waiting after the first caller has given up.
    /// Never let a fresh request revive a window whose last caller expired.
    fn active(&mut self, now: Instant) -> bool {
        self.waiting
            .retain(|wait| wait.deadline.is_none_or(|end| end > now) && wait.process.live());
        let stays = now < self.until && !self.waiting.is_empty();
        if !stays {
            self.over.notify_one();
        }
        stays
    }
}

/// What to do next.
enum Next {
    /// The line is empty.
    Rest,
    /// Nobody can be asked right now. When the first one gives up.
    Wait(Instant),
    Show(Box<Shown>),
}

struct Shown {
    question: Question,
    over: Arc<Notify>,
    until: Instant,
}

impl Service {
    /// Looks at the answers again, because the room may have old ones, and else waits for the owner.
    pub async fn ask(&self, whose: &Whose, request: Request) -> Verdict {
        self.ask_until(whose, request, None).await
    }

    pub(crate) async fn ask_until(
        &self,
        whose: &Whose,
        request: Request,
        deadline: Option<Instant>,
    ) -> Verdict {
        let Some(request) = self.request_in_short(request) else {
            return Verdict::No;
        };
        let answer = {
            let mut state = self.state();
            let at = Instant::now();
            if deadline.is_some_and(|end| end <= at) {
                return Verdict::No;
            }
            state.line.retain_mut(|open| open.active(at));
            let mut app = state.store.app(&whose.app);
            match app.verdict(state.store.everywhere(), &request) {
                // The portal asks about the screen itself, because its window also says which part of it.
                Verdict::Ask if request == Request::Screen => return Verdict::No,
                Verdict::Ask => {}
                Verdict::No => {
                    self.refused(&mut state, whose, &request);
                    return Verdict::No;
                }
                verdict => {
                    app.used(&request, now());
                    state.store.put(app);
                    return verdict;
                }
            }
            let (answer, answered) = oneshot::channel();
            let waits = Waiting {
                run: whose.run.clone(),
                process: Arc::clone(&whose.process),
                answer,
                deadline,
            };
            let mut of_app = state.line.iter_mut().filter(|open| open.app == whose.app);
            match of_app.find(|open| open.request.is_same_question(&request)) {
                Some(open) => open.waiting.push(waits),
                None => {
                    let of_app = state.line.iter().filter(|open| open.app == whose.app);
                    if of_app.count() >= MOST {
                        return Verdict::No;
                    }
                    state.line.push(Open {
                        app: whose.app.clone(),
                        request,
                        waiting: vec![waits],
                        over: Arc::default(),
                        asked: now(),
                        until: Instant::now() + self.pace.question,
                    });
                }
            }
            answered
        };
        self.matter.notify_one();
        let Some(end) = deadline else {
            return answer.await.unwrap_or(Verdict::No);
        };
        // The conductor may be waiting for a completely different window.
        // Remove this caller on time even if its question is still queued.
        match tokio::time::timeout_at(end, answer).await {
            Ok(Ok(verdict)) if Instant::now() < end => verdict,
            _ => {
                let mut state = self.state();
                let at = Instant::now();
                state.line.retain_mut(|open| open.active(at));
                self.matter.notify_one();
                Verdict::No
            }
        }
    }

    /// Answers those in the line that nobody has to be asked about any more. `None`: of all apps.
    pub(crate) fn settle(&self, state: &mut State, app: Option<&str>) {
        let State { store, line, .. } = state;
        let mut settled = Vec::new();
        line.retain_mut(|open| {
            if !open.active(Instant::now()) {
                return false;
            }
            if app.is_some_and(|app| app != open.app) {
                return true;
            }
            let verdict = store
                .app(&open.app)
                .verdict(store.everywhere(), &open.request);
            if verdict == Verdict::Ask {
                return true;
            }
            for waits in open.waiting.drain(..) {
                let _ = waits.answer.send(verdict);
            }
            if verdict != Verdict::No {
                settled.push((open.app.clone(), open.request.clone()));
            }
            open.over.notify_one();
            false
        });
        for (app, request) in settled {
            let mut app = store.app(&app);
            app.used(&request, now());
            store.put(app);
        }
        self.matter.notify_one();
    }

    /// Asks one question after the other, for as long as this service runs.
    pub async fn conduct(self: Arc<Self>) {
        let mut eyes = Eyes::Closed;
        loop {
            match self.next(&mut eyes) {
                Next::Rest => {
                    eyes.close();
                    self.matter.notified().await;
                }
                Next::Wait(until) => tokio::select! {
                    () = self.matter.notified() => {}
                    () = eyes.news() => {}
                    () = tokio::time::sleep_until(until) => {}
                },
                Next::Show(shown) => self.show(*shown).await,
            }
        }
    }

    fn next(&self, eyes: &mut Eyes) -> Next {
        let mut state = self.state();
        let State {
            store,
            runs,
            line,
            patience,
            ..
        } = &mut *state;
        // Whoever has waited too long gets a no that nobody remembers.
        let now = Instant::now();
        line.retain_mut(|open| open.active(now));
        // When something changes by itself: one gives up, or an app may ask again.
        let pause = |open: &Open| {
            patience
                .pauses(&open.app, now.into_std())
                .map(Instant::from_std)
        };
        let news = line.iter().flat_map(|open| [Some(open.until), pause(open)]);
        let Some(first) = news.flatten().min() else {
            return Next::Rest;
        };
        eyes.look();
        let young = self.pace.young.as_secs() as i64;
        let seen: Vec<&Open> = line
            .iter()
            .filter(|open| pause(open).is_none())
            .filter(|open| {
                let runs: Vec<&Run> = runs.values().filter(|run| run.app == open.app).collect();
                eyes.see(&open.app, &runs, open.asked, young)
            })
            .collect();
        let turn = patience.next(seen.iter().map(|open| open.app.as_str()));
        let Some(open) = turn.map(|turn| seen[turn]) else {
            return Next::Wait(first);
        };
        let app = store.app(&open.app);
        Next::Show(Box::new(Shown {
            question: Question {
                app: open.app.clone(),
                name: self.called(store, &app),
                icon: app.icon,
                request: open.request.clone(),
            },
            over: Arc::clone(&open.over),
            until: open.until,
        }))
    }

    async fn show(&self, shown: Shown) {
        let Shown {
            question,
            over,
            until,
        } = shown;
        let asked = async {
            let ask = AskProxy::new(&self.bus).await?;
            let question = serde_json::to_string(&question).unwrap_or_default();
            ask.ask(&question).await
        };
        let answer = tokio::select! {
            answer = asked => answer,
            () = over.notified() => return self.gone(&question.app).await,
            () = tokio::time::sleep_until(until) => return self.gone(&question.app).await,
        };
        let answer = match answer {
            // Whatever can't be read allows nothing.
            Ok(answer) => serde_json::from_str(&answer).unwrap_or(CLOSED),
            Err(error) => {
                tracing::error!("Nobody can ask what {} may do: {error}", question.app);
                return self.give_up(&over);
            }
        };
        let nearly_over = until.saturating_duration_since(Instant::now()) < NEARLY;
        if nearly_over && answer == CLOSED {
            return self.give_up(&over);
        }
        self.decide(&question, &over, &answer);
    }

    /// Takes one out of the line without an answer.
    fn give_up(&self, over: &Arc<Notify>) {
        self.state()
            .line
            .retain(|open| !Arc::ptr_eq(&open.over, over));
    }

    fn decide(&self, question: &Question, over: &Arc<Notify>, answer: &Answer) {
        let mut state = self.state();
        // Somebody may have decided about it in another window just now.
        let place = state
            .line
            .iter()
            .position(|open| Arc::ptr_eq(&open.over, over));
        let Some(mut open) = place.map(|place| state.line.remove(place)) else {
            return;
        };
        let mut app = state.store.app(&question.app);
        let mut verdict = app.verdict(state.store.everywhere(), &question.request);
        if verdict == Verdict::Ask {
            verdict = app.answered(&question.request, answer);
            app.date_noes(now());
            if verdict != Verdict::No {
                app.used(&question.request, now());
            }
            // A click and expiry can be ready on the same turn. Check under
            // the lock, before changing the stored answers or the ask rate.
            if !open.active(Instant::now()) {
                return;
            }
            // Whoever lets it read what it wants to change has said yes, too.
            let is_yes = answer.allow;
            state
                .patience
                .answered(&question.app, is_yes, std::time::Instant::now());
            if state.store.put(app) {
                state.store.write();
                self.tell(&question.app);
            }
        }
        for waits in open.waiting {
            let _ = waits.answer.send(verdict);
        }
        self.settle(&mut state, Some(&question.app));
    }
}

/// What it means to close the window.
const CLOSED: Answer = Answer {
    allow: false,
    wider: None,
    change: false,
    until_closed: false,
    once: true,
};
