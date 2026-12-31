//! A guard that exists only in memory. It keeps the list as the real one does, and [`FakeFiles`] says what it answers.

use crate::service::{Answer, Protection, Tell};
use doma_guard::files::fake::FakeFiles;
use doma_guard::files::{Seen, State, Step};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Clone, Default)]
pub struct Fake {
    pub files: FakeFiles,
    /// Nobody answers, for this reason.
    gone: Arc<Mutex<Option<String>>>,
    tells: Arc<Mutex<Vec<Tell>>>,
}

impl Fake {
    pub fn vanish(&self, why: Option<&str>) {
        *self.gone.lock().unwrap_or_else(PoisonError::into_inner) = why.map(str::to_owned);
        self.tell();
    }

    /// The list has changed, also by somebody else.
    pub fn tell(&self) {
        let tells = self.tells.lock().unwrap_or_else(PoisonError::into_inner);
        tells.iter().for_each(|tell| tell());
    }

    fn answer<T: Send + 'static>(&self, answer: impl FnOnce() -> Result<T, String>) -> Answer<T> {
        let gone = self.gone.lock().unwrap_or_else(PoisonError::into_inner);
        let answer = gone.clone().map_or_else(answer, Err);
        Box::pin(std::future::ready(answer))
    }
}

impl Protection for Fake {
    fn state(&self) -> Answer<State> {
        self.answer(|| Ok(self.files.has()))
    }

    fn change(&self, steps: Vec<Step>) -> Answer<()> {
        let answer = self.answer(|| {
            let mut steps = steps.into_iter();
            steps.try_for_each(|step| {
                let nothing = || "This changes nothing.".to_owned();
                self.files.does(step).then_some(()).ok_or_else(nothing)
            })
        });
        self.tell();
        answer
    }

    fn look(&self, program: String) -> Answer<Seen> {
        self.answer(|| Ok(self.files.sees(&program)))
    }

    fn using(&self, _: PathBuf) -> Answer<Vec<Seen>> {
        self.answer(|| Ok(self.files.are_using()))
    }

    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let mut tells = self.tells.lock().unwrap_or_else(PoisonError::into_inner);
        tells.push(tell);
        Box::pin(std::future::pending())
    }
}
