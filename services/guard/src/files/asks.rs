//! Everything that the owner is asked about protected files. The window belongs to a user of its own, so no program can click in it.

use super::Files;
use super::kernel::Key;
use super::refusals::Case;
use doma_bus::Error;
use doma_guard::files::{
    InProfile, MINUTES, Program, Refused, Settled, Step, Why, in_words, name_of,
};
use doma_guard::{Answer, By, Entry, Kind, Question, Said, Shown, Verdict, clean};
use doma_protected::Reach;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// So many lines of a question fit into its window.
const MOST_LINES: usize = 8;
const TITLE: &str = "Protected files";
const ICON: &str = "protected-files";

fn only(answer: Answer) -> Verdict {
    Verdict {
        answer,
        until: None,
    }
}

/// After the name of whoever wants it: the first step, and how many more there are.
fn question(steps: &[Step], for_good: &str) -> Question {
    let first = steps.first().map(Step::words).unwrap_or_default();
    let more = steps.len().saturating_sub(1);
    let mut facts: Vec<(String, String)> = steps
        .iter()
        .skip(1)
        .take(MOST_LINES)
        .map(|step| ("And".into(), step.words()))
        .collect();
    if more > MOST_LINES {
        facts.push(("And".into(), format!("{} more changes", more - MOST_LINES)));
    }
    Question {
        kind: Kind::File,
        title: TITLE.into(),
        icon: ICON.into(),
        wants: first,
        for_good: for_good.into(),
        facts,
        ..Question::default()
    }
}

impl Files {
    /// Changes the list for somebody who isn't the owner's window. Waits for the click.
    pub(crate) async fn asks_to_change(
        self: &Arc<Self>,
        step: Step,
        by: By,
        folder: String,
        asker: String,
    ) -> Result<(), Error> {
        {
            let world = self.world();
            let mut rules = world.kept.rules.clone();
            if !rules.apply(&step) {
                return Err(Error::Refused("This changes nothing.".into()));
            }
        }
        let shown = Shown {
            question: question(std::slice::from_ref(&step), "this change"),
            by: by.clone(),
            folder,
            ..Shown::default()
        };
        let said = self.guard.show(&shown, &format!("list {asker}")).await;
        self.write_answer(&by, &step.words(), "", only(said.answer));
        if !said.answer.is_yes() {
            return Err(Error::Denied("The owner didn't agree to this.".into()));
        }
        self.apply(&[step]).await;
        Ok(())
    }

    fn write_answer(&self, by: &By, what: &str, item: &str, verdict: Verdict) {
        self.guard.write(Entry {
            kind: Kind::File,
            program: by.name.clone(),
            what: clean(what, 300),
            by: by.clone(),
            answer: verdict.answer,
            until: verdict.until,
            item: item.into(),
            ..Entry::default()
        });
    }

    /// **Allow…** in a balloon.
    pub(crate) async fn allows(self: &Arc<Self>, id: u64) -> Result<Verdict, Error> {
        let gone = || Error::NotFound("Nobody knows any more what this was about.".into());
        let (case, also) = {
            let mut world = self.world();
            let case = world.refusals.get(id).cloned().ok_or_else(gone)?;
            if !world.asking.insert(id) {
                return Err(Error::Unavailable(
                    "Doma is asking you about this already.".into(),
                ));
            }
            let also = world.refusals.also(id, Instant::now());
            (case, also)
        };
        let verdict = self.ask_about(&case, also).await;
        self.world().asking.remove(&id);
        verdict
    }

    async fn ask_about(self: &Arc<Self>, case: &Case, also: Vec<String>) -> Result<Verdict, Error> {
        let refused = &case.refused;
        let (question, target) = self.question_about(case, &also);
        if question.for_good.is_empty() && question.for_now.is_empty() {
            return Err(Error::NotFound(
                "The program that wanted this has ended, and it can't be allowed for good.".into(),
            ));
        }
        let shown = Shown {
            // The sentence begins with this name, and the window finds out nothing about it itself.
            by: By {
                name: refused.who.clone(),
                ..case.by.clone()
            },
            folder: case.folder.clone(),
            question: question.clone(),
            ..Shown::default()
        };
        let said = self
            .guard
            .show(&shown, &format!("file {}", case.program))
            .await;
        let verdict = self.do_as_said(case, &question, target, &also, &said).await;
        self.write_answer(
            &case.by,
            &format!("open {}", refused.file),
            &refused.thing,
            verdict.clone(),
        );
        // Each thing has a line of its own, so that `doma hit` finds out what somebody could open.
        for thing in also.iter().filter(|thing| said.also.contains(thing)) {
            if verdict.answer.is_yes() {
                let what = format!("open {}", in_words(thing));
                self.write_answer(&case.by, &what, thing, verdict.clone());
            }
        }
        Ok(verdict)
    }

    fn question_about(&self, case: &Case, also: &[String]) -> (Question, Option<(Key, String)>) {
        let refused = &case.refused;
        let reader = &self.guard.reader;
        let target = case
            .above
            .iter()
            .find(|(who, _)| reader.is_there(*who))
            .cloned();
        let for_good = case
            .for_good
            .as_ref()
            .filter(|_| refused.why == Why::NotListed);
        let mut facts = vec![("File".to_owned(), refused.file.clone())];
        // The window shows the whole chain, if there is one.
        if !refused.starter.is_empty() && case.by.line.is_empty() {
            facts.push(("Started by".into(), refused.starter.clone()));
        }
        let note = match for_good {
            Some(program) => program.careful().to_owned(),
            None if refused.why != Why::NotListed => refused.because(),
            None => self.why_not(refused, case),
        };
        let question = Question {
            kind: Kind::File,
            title: TITLE.into(),
            icon: ICON.into(),
            wants: format!("open {}", in_words(&refused.thing)),
            item: refused.thing.clone(),
            facts,
            minutes: MINUTES,
            for_good: for_good
                .map(|program| self.name(&refused.thing, program))
                .unwrap_or_default(),
            for_now: target
                .as_ref()
                .map(|(_, name)| name.clone())
                .unwrap_or_default(),
            note,
            also: also
                .iter()
                .map(|thing| (thing.clone(), in_words(thing)))
                .collect(),
            ..Question::default()
        };
        (question, target)
    }

    /// Why there is no **From now on**.
    fn why_not(&self, _refused: &Refused, case: &Case) -> String {
        let found = doma_guard::files::InStore::of(case.program.as_ref());
        let why = found
            .map(|found| found.program().why_not())
            .unwrap_or_default();
        if why.is_empty() {
            return "Other programs can change this one, so it can only be allowed for a while."
                .into();
        }
        why.into()
    }

    /// What people call a program on a list.
    fn name(&self, thing: &str, program: &Program) -> String {
        let world = self.world();
        match world.names.get(program) {
            Some(known) if !known.name.is_empty() => known.name.clone(),
            _ => name_of(thing, program),
        }
    }

    async fn do_as_said(
        self: &Arc<Self>,
        case: &Case,
        question: &Question,
        target: Option<(Key, String)>,
        also: &[String],
        said: &Said,
    ) -> Verdict {
        // Only what was in the window counts, whatever it says.
        let things = std::iter::once(&case.refused.thing)
            .chain(also.iter().filter(|thing| said.also.contains(thing)));
        match said.answer {
            Answer::Always if !question.for_good.is_empty() => {
                let Some(program) = &case.for_good else {
                    return only(Answer::Nobody);
                };
                let steps: Vec<Step> = things
                    .map(|thing| Step::Allow {
                        thing: thing.clone(),
                        program: program.clone(),
                    })
                    .collect();
                self.apply(&steps).await;
                only(Answer::Always)
            }
            Answer::Until => {
                let Some((who, name)) = target else {
                    return only(Answer::Nobody);
                };
                let is_room = {
                    let world = self.world();
                    world.running.rooms.iter().any(|room| room.who == who)
                };
                let reach = if is_room {
                    Reach::Itself
                } else {
                    Reach::Family
                };
                let long = Duration::from_secs(u64::from(MINUTES) * 60);
                let mut until = None;
                for thing in things {
                    let question = Question {
                        item: thing.clone(),
                        wants: format!("open {}", in_words(thing)),
                        ..question.clone()
                    };
                    let by = By {
                        name: name.clone(),
                        // The one that gets it, also if the owner has typed the rest.
                        is_owner: false,
                        ..case.by.clone()
                    };
                    // It can have ended while the window was open.
                    let Some(grant) = self.guard.grants.give_to(who, by, &question) else {
                        return only(Answer::Nobody);
                    };
                    until = Some(grant.until);
                    self.gives(
                        thing,
                        who,
                        reach,
                        grant,
                        doma_protected::running_for() + long,
                    );
                }
                self.guard.changed.tell();
                Verdict {
                    answer: Answer::Until,
                    until,
                }
            }
            Answer::No | Answer::NotAllowed => only(said.answer),
            _ => only(Answer::Nobody),
        }
    }

    /// Brings the list of the profile and this one together. It never waits for the owner.
    pub(crate) async fn settles(self: &Arc<Self>, mut profile: InProfile) -> Settled {
        let wishes = {
            let mut world = self.world();
            // The owner may have clicked again since then, and the click counts.
            if !profile.was_seen && profile.rules.is_some() && profile.rules == world.told {
                world.kept.last.clone_from(&profile.rules);
            }
            // When nobody answered the last time, it was seen then.
            profile.was_seen |= profile.rules.is_some() && world.kept.open == profile.rules;
            let wishes = world
                .kept
                .rules
                .wishes_of(world.kept.last.as_ref(), &profile);
            if wishes.asks.is_empty() && profile.rules.is_some() {
                world.kept.last.clone_from(&profile.rules);
                world.kept.open = None;
            }
            wishes
        };
        let waits = !wishes.asks.is_empty();
        if !self.apply(&wishes.now).await {
            self.write_kept();
        }
        if waits && let Some(rules) = profile.rules {
            let is_asked = std::mem::replace(&mut self.world().is_settling, true);
            if !is_asked {
                self.world().kept.open = Some(rules.clone());
                self.write_kept();
                let files = self.clone();
                tokio::spawn(async move {
                    files.ask_about_the_profile(wishes.asks, rules).await;
                    files.world().is_settling = false;
                    files.wakes.changed.notify_one();
                });
            }
        }
        let mut world = self.world();
        let rules = world.kept.rules.clone();
        world.told = Some(rules.clone());
        Settled { rules, waits }
    }

    async fn ask_about_the_profile(
        self: &Arc<Self>,
        steps: Vec<Step>,
        rules: doma_guard::files::Rules,
    ) {
        let by = By {
            name: "Your profile".into(),
            ..By::default()
        };
        let shown = Shown {
            question: question(&steps, "these changes"),
            by: by.clone(),
            ..Shown::default()
        };
        let said = self.guard.show(&shown, "profile").await;
        let words: Vec<String> = steps.iter().map(Step::words).collect();
        self.write_answer(&by, &words.join(", "), "", only(said.answer));
        if matches!(
            said.answer,
            Answer::Nobody | Answer::Other | Answer::NotAllowed
        ) {
            // It is asked again at the next sign-in, with what was written down.
            return;
        }
        {
            let mut world = self.world();
            world.kept.last = Some(rules);
            world.kept.open = None;
        }
        if !said.answer.is_yes() || !self.apply(&steps).await {
            self.write_kept();
        }
    }
}
