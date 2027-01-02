//! A made-up guard on a bus of its own, for tests of whoever asks it or shows its lists.
//!
//! ```ignore
//! let fake = Fake::default();
//! fake.will_say(Answer::Once);
//! let _serving = fake.serve(bus.address()).await;
//! // … whoever is tested asks …
//! assert_eq!(fake.asked()[0].wants, "push to GitHub");
//! ```

use crate::files::fake::FakeFiles;
use crate::{Answer, By, Entry, Grant, Kind, Question, Verdict, Who};
use doma_bus::{Error, GUARD};
use jiff::{Timestamp, ToSpan};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use zbus::object_server::SignalEmitter;

#[derive(Debug, Default)]
struct World {
    answers: VecDeque<Answer>,
    asked: Vec<Question>,
    log: Vec<Entry>,
    allowed: Vec<Grant>,
    looks: Option<String>,
    changed: String,
    names: Vec<String>,
}

/// Says what it is told to, and without that **Once**.
#[derive(Debug, Clone, Default)]
pub struct Fake {
    world: Arc<Mutex<World>>,
    /// Protected files, on the same service.
    pub files: FakeFiles,
}

impl Fake {
    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The answer to the next question that has none yet.
    pub fn will_say(&self, answer: Answer) {
        self.world().answers.push_back(answer);
    }

    /// Programs with these names let nobody but root look into them, and the kernel says only 15 letters of a name.
    pub fn knows(&self, names: &[&str]) {
        self.world().names = names.iter().map(|name| (*name).into()).collect();
    }

    pub fn asked(&self) -> Vec<Question> {
        self.world().asked.clone()
    }

    pub fn logged(&self) -> Vec<Entry> {
        self.world().log.clone()
    }

    /// Something that happened before, for the lists.
    pub fn has_logged(&self, entry: Entry) {
        self.world().log.push(entry);
    }

    /// What `look` answers.
    pub fn will_show(&self, json: &str) {
        self.world().looks = Some(json.into());
    }

    /// Whatever looks typed isn't any more, because of this.
    pub fn has_changed(&self, why: &str) {
        self.world().changed = why.into();
    }

    fn grants(&self, always: bool) -> Result<String, Error> {
        let mut list = self.world().allowed.clone();
        list.retain(|grant| grant.always == always);
        crate::client::json(&list)
    }

    pub fn has_allowed(&self, grant: Grant) {
        self.world().allowed.push(grant);
    }

    /// Takes the name of the service. It is there for as long as the connection, or until another one like it takes the name.
    pub async fn serve(&self, bus: &str) -> zbus::Result<zbus::Connection> {
        zbus::connection::Builder::address(bus)
            .serve_at(GUARD.path, self.clone())
            .serve_at(GUARD.path, self.files.clone())
            .name(GUARD.bus)
            .allow_name_replacements(true)
            .build()
            .await
    }
}

#[zbus::interface(name = "os.doma.Guard1")]
impl Fake {
    async fn ask(
        &self,
        question: &str,
        _who: zbus::OwnedFd,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<String, Error> {
        let question: Question = crate::client::read(question)?;
        let verdict = {
            let mut world = self.world();
            let is_allowed = world
                .allowed
                .iter()
                .any(|grant| (grant.kind, &grant.item) == (question.kind, &question.item));
            if question.again && is_allowed && question.minutes > 0 {
                let answer = Answer::Until;
                return crate::client::json(&Verdict {
                    answer,
                    until: None,
                });
            }
            let answer = match (question.quiet, is_allowed) {
                (true, true) => Answer::Until,
                (true, false) => Answer::NotAllowed,
                (_, true) if question.minutes > 0 && world.answers.is_empty() => Answer::Until,
                _ => world.answers.pop_front().unwrap_or(Answer::Once),
            };
            let now = Timestamp::now();
            let until = (answer == Answer::Until)
                .then(|| now.saturating_add(i64::from(question.minutes).minutes()))
                .and_then(Result::ok);
            let by = By {
                name: "Claude Code".into(),
                place: "shop".into(),
                line: "claude › bash".into(),
                is_owner: false,
            };
            if let Some(until) = until.filter(|_| !question.quiet && !is_allowed) {
                let id = world.allowed.len() as u64 + 1;
                world.allowed.push(Grant {
                    id,
                    kind: question.kind,
                    item: question.item.clone(),
                    wants: question.wants.clone(),
                    by: by.clone(),
                    pid: 1,
                    since: now,
                    until,
                    private: question.private,
                    ..Grant::default()
                });
            }
            world.log.push(Entry {
                at: now,
                kind: question.kind,
                program: question.program.clone(),
                what: question.what.clone(),
                by,
                answer,
                until,
                item: question.item.clone(),
                used: question.used.clone(),
                seen: question.seen && answer.is_yes(),
                private: question.private,
                ..Entry::default()
            });
            if !is_allowed || answer != Answer::Until {
                world.asked.push(question);
            }
            Verdict { answer, until }
        };
        let _ = Fake::guard_changed(&emitter).await;
        crate::client::json(&verdict)
    }

    /// The real chain of that process, because a test holds a real one.
    fn who(&self, who: zbus::OwnedFd) -> Result<String, Error> {
        use std::os::fd::AsFd;
        let reader = doma_who::Reader::default();
        let chain = reader.of_pidfd(who.as_fd());
        let chain = chain.ok_or_else(|| Error::NotFound("This program has ended.".into()))?;
        let mut who = Who::of(&chain, reader.unit(chain.first().pid));
        who.launched(crate::Launch::Outside);
        let names = self.world().names.clone();
        for program in who.programs.iter_mut().filter(|one| one.file.is_empty()) {
            let mut fits = names.iter().filter(|name| name.starts_with(&program.name));
            if let Some(name) = fits.next().filter(|_| program.name.len() == 15) {
                program.name.clone_from(name);
            }
        }
        let changed = self.world().changed.clone();
        if !changed.is_empty() {
            who.has_changed(changed);
        }
        crate::client::json(&who)
    }

    fn changed(&self, _who: zbus::OwnedFd) -> String {
        self.world().changed.clone()
    }

    /// What a test has put in here.
    fn look(&self, _who: zbus::OwnedFd) -> Result<String, Error> {
        let looks = self.world().looks.clone();
        looks.ok_or_else(|| Error::Unavailable("Nothing can be seen.".into()))
    }

    async fn write(
        &self,
        entry: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let entry = crate::client::read(entry)?;
        self.world().log.push(entry);
        let _ = Fake::guard_changed(&emitter).await;
        Ok(())
    }

    fn log(&self, kind: &str) -> Result<String, Error> {
        let kind: Option<Kind> = match kind {
            "" => None,
            kind => Some(crate::client::read(&format!("\"{kind}\""))?),
        };
        let world = self.world();
        let lines = world.log.iter().rev();
        let lines: Vec<&Entry> = lines
            .filter(|entry| kind.is_none_or(|kind| kind == entry.kind))
            .collect();
        crate::client::json(&lines)
    }

    /// Everybody is who they say: a test has no program that root has installed.
    fn proven(&self, _connection: &str) -> bool {
        true
    }

    fn allowed(&self) -> Result<String, Error> {
        self.grants(false)
    }

    fn always(&self) -> Result<String, Error> {
        self.grants(true)
    }

    async fn take_back(
        &self,
        id: u64,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.world().allowed.retain(|grant| grant.id != id);
        let _ = Fake::guard_changed(&emitter).await;
        Ok(())
    }

    #[zbus(signal)]
    async fn guard_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}
