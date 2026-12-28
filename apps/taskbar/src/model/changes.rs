//! What the taskbar says about changes: how many there are, what is being built, and which version is being looked at.

use super::apps::Catalog;
use doma_bus::types::{Job, JobState, Pending, PendingState, Status};
use doma_profile::app_title;
use std::collections::BTreeMap;

/// How the second line reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Good,
    /// Something waits for the owner.
    Attention,
    Bad,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    pub tone: Tone,
    /// 0 to 100, with a bar.
    pub percent: Option<u8>,
}

/// Something about the changes that a balloon says, once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saying {
    /// The same for as long as it is about the same thing, so that it isn't said again.
    pub key: String,
    pub icon: &'static str,
    pub title: String,
    pub words: String,
}

/// The sign that opens **Your changes**.
#[derive(Debug, Clone, PartialEq)]
pub enum Changes {
    /// The profile service hasn't answered yet.
    Loading,
    /// It isn't running.
    Unavailable,
    /// An earlier version is in place, as long as the visit lasts.
    Visiting { version: String, line: Option<Line> },
    Here {
        /// Changes that aren't committed.
        count: usize,
        /// Versions that are new in the repository, and what to say about them: `New in your repository`.
        new: Option<(u32, String)>,
        line: Option<Line>,
    },
}

impl Changes {
    /// What is worth a balloon now, the most important first.
    pub fn sayings(&self) -> Vec<Saying> {
        let say = |key: &str, icon, title: String, words: &str| Saying {
            key: key.into(),
            icon,
            title,
            words: words.into(),
        };
        let mut all = Vec::new();
        let (Changes::Visiting { line, .. } | Changes::Here { line, .. }) = self else {
            return all;
        };
        if let Some(line) = line {
            let text = line.text.as_str();
            let several = text.starts_with(|first: char| first.is_ascii_digit());
            match line.tone {
                Tone::Plain => {}
                Tone::Good => {
                    let words = match several {
                        true => "Click here to look at them, then activate them.",
                        false => "Click here to look at it, then activate it.",
                    };
                    all.push(say(text, "info", text.into(), words));
                }
                // The words are a sentence that says what is wrong.
                Tone::Bad if text.ends_with('.') => {
                    all.push(say(text, "warning", "Your changes".into(), text));
                }
                Tone::Bad => {
                    all.push(say(text, "error", text.into(), "Click here to see why."));
                }
                Tone::Attention => {
                    let title = format!("Something {}", super::uncapital(text));
                    all.push(say(text, "info", title, "Click here to see what it is."));
                }
            }
        }
        let Changes::Here { count, new, .. } = self else {
            return all;
        };
        if let Some((versions, from)) = new {
            let title = match versions {
                1 => "1 new version".to_owned(),
                many => format!("{many} new versions"),
            };
            let words = format!("{from}. Click here to get what is new.");
            all.push(say(&format!("{versions} {from}"), "info", title, &words));
        }
        match count {
            0 => {}
            1 => all.push(say(
                UNCOMMITTED,
                "info",
                "1 change is not committed".into(),
                "Click here to look at it, then commit and push.",
            )),
            many => all.push(say(
                UNCOMMITTED,
                "info",
                format!("{many} changes are not committed"),
                "Click here to look at them, then commit and push.",
            )),
        }
        all
    }
}

/// However many they are, a balloon says it once.
const UNCOMMITTED: &str = "uncommitted";

/// What the profile service has said so far.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Known {
    /// `None`: nothing yet.
    pub status: Option<Status>,
    pub gone: bool,
    /// The build that is running.
    pub build: Option<Job>,
    /// The jobs that get apps of the set or take them out, by their IDs, until they end.
    pub apps: BTreeMap<String, Job>,
    /// The job that puts another version in place, by its ID.
    pub switching: Option<String>,
}

impl Known {
    /// A job moved on.
    pub fn job(&mut self, job: Job) {
        if job.kind == "visit" {
            match job.state {
                JobState::Running | JobState::Waiting => self.switching = Some(job.id),
                _ if self.switching.as_ref() == Some(&job.id) => self.switching = None,
                _ => {}
            }
            return;
        }
        if job.kind == "apps" {
            match job.state {
                JobState::Running | JobState::Waiting => self.apps.insert(job.id.clone(), job),
                _ => self.apps.remove(&job.id),
            };
            return;
        }
        if job.kind != "build" {
            return;
        }
        // An older build may go on for a while and end after a newer one has begun. That one counts.
        if self.build.as_ref().is_some_and(|b| place(b) > place(&job)) {
            return;
        }
        match job.state {
            JobState::Running | JobState::Waiting => self.build = Some(job),
            _ => self.build = None,
        }
    }

    pub fn say(&self, apps: &Catalog) -> Changes {
        let Some(status) = &self.status else {
            return if self.gone {
                Changes::Unavailable
            } else {
                Changes::Loading
            };
        };
        let line = self.line(status, apps);
        if let Some(version) = &status.visiting {
            return Changes::Visiting {
                version: super::plain(&version.message, 200),
                line,
            };
        }
        let new: u32 = status
            .incoming
            .iter()
            .fold(0, |sum, from| sum.saturating_add(from.versions));
        // Whoever still has several computers in one profile wants to know which one it was.
        let several = status.computers.len() > 1;
        let from: Vec<&str> = status
            .incoming
            .iter()
            .filter(|from| from.versions > 0)
            .map(|from| from.computer.as_str())
            .collect();
        Changes::Here {
            count: status.uncommitted.len(),
            new: (new > 0).then(|| {
                let words = match several {
                    true => format!("New from {}", super::list(&from)),
                    false => "New in your repository".into(),
                };
                (new, words)
            }),
            line,
        }
    }

    /// The one thing that matters most: what went wrong, what is going on, what waits.
    fn line(&self, status: &Status, apps: &Catalog) -> Option<Line> {
        let line = |text: String, tone: Tone, percent: Option<u8>| {
            Some(Line {
                text,
                tone,
                percent,
            })
        };
        let in_state = |state: PendingState| -> Vec<&Pending> {
            status.pending.iter().filter(|p| p.state == state).collect()
        };
        if let Some(notice) = &status.notice {
            return line(super::plain(notice, 300), Tone::Bad, None);
        }
        // The apps of the set come by themselves, and the rest is built together.
        let building = in_state(PendingState::Building).into_iter();
        let (coming, building): (Vec<&Pending>, Vec<&Pending>) =
            building.partition(|pending| pending.app_of_the_set().is_some());
        if !building.is_empty() || (self.build.is_some() && coming.is_empty()) {
            let text = match (building.as_slice(), &self.build) {
                ([one], _) if app(one).is_some() => format!("Building {}", name(one, apps)),
                ([], Some(job)) if !job.text.trim().is_empty() => super::plain(&job.text, 100),
                ([] | [_], _) => "Building".into(),
                (several, _) => format!("Building {} changes", several.len()),
            };
            let percent = self.build.as_ref().and_then(|job| job.percent);
            return line(text, Tone::Plain, Some(percent.unwrap_or(0).min(100)));
        }
        // Another version has other apps, and brings them along.
        if self.switching.is_none()
            && let Some(first) = coming.first()
        {
            let job = |pending: &Pending| {
                let app = pending.app_of_the_set();
                self.apps.values().find(|job| job.about.as_deref() == app)
            };
            // One of several, and not one that only stands in line.
            let one = coming.iter().find(|one| job(one).is_some());
            // Or all of them together, such as after a system update.
            let mut together = self.apps.values().filter(|job| job.about.is_none());
            let together = together.find(|job| one.is_none() && !job.text.trim().is_empty());
            let one = one.unwrap_or(first);
            let name = name(one, apps);
            let text = match (together, one.difference.text.ends_with("removed")) {
                (Some(job), _) => super::plain(&job.text, 100),
                (None, true) => format!("Taking {name} out"),
                (None, false) => format!("Getting {name} ready"),
            };
            let percent = together.or(job(one)).and_then(|job| job.percent);
            return line(text, Tone::Plain, Some(percent.unwrap_or(0).min(100)));
        }
        match in_state(PendingState::Failed).as_slice() {
            [] => {}
            [one] if app(one).is_some() => {
                return line(format!("{} wasn't built", name(one, apps)), Tone::Bad, None);
            }
            _ => return line("The build failed".into(), Tone::Bad, None),
        }
        // The files are those of the new version already, and the system isn't yet. What waits now won't in a moment.
        if self.switching.is_some() {
            return None;
        }
        match in_state(PendingState::Built).as_slice() {
            [] => {}
            [one] if app(one).is_some() => {
                let is = if one.difference.text.ends_with("removed") {
                    "can be removed"
                } else {
                    "is built"
                };
                return line(format!("{} {is}", name(one, apps)), Tone::Good, None);
            }
            [_] => return line("One change is built".into(), Tone::Good, None),
            several => {
                return line(
                    format!("{} changes are built", several.len()),
                    Tone::Good,
                    None,
                );
            }
        }
        let waits = in_state(PendingState::NeedsRestart);
        if !waits.is_empty() {
            // A part that only shows at the next start is nothing that anybody has to see to.
            return match waits.iter().all(|pending| pending.shows_at_next_start()) {
                true => line("A part waits for a restart".into(), Tone::Plain, None),
                false => line("Waits for a restart".into(), Tone::Attention, None),
            };
        }
        if !in_state(PendingState::NeedsSignIn).is_empty() {
            return line("Waits for a sign-in".into(), Tone::Attention, None);
        }
        None
    }
}

/// Jobs are numbered in the order in which they start.
fn place(job: &Job) -> Option<u64> {
    job.id.rsplit('-').next()?.parse().ok()
}

/// The name in the profile, if this change installs or removes an app.
fn app(pending: &Pending) -> Option<&str> {
    pending.difference.key.strip_prefix("software.apps.")
}

/// What it calls itself, or what the profile calls it while it isn't there yet.
fn name(pending: &Pending, apps: &Catalog) -> String {
    let app = app(pending).unwrap_or_default();
    let known = apps.find(app).map(|app| app.name);
    known.unwrap_or_else(|| super::plain(&app_title(app), 100))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_bus::types::{IncomingFrom, Reach, Uncommitted, Version};
    use doma_profile::{Activation, Difference};

    fn difference(key: &str, text: &str) -> Difference {
        Difference {
            key: key.into(),
            text: text.into(),
            activation: Activation::Rebuild,
            sensitive: false,
            computers: vec!["desktop".into(), "thinkpad".into()],
        }
    }

    fn pending(key: &str, text: &str, state: PendingState) -> Pending {
        Pending {
            difference: difference(key, text),
            state,
            snapshot: None,
            error: None,
            log: None,
        }
    }

    fn job(id: &str, state: JobState, percent: Option<u8>) -> Job {
        Job {
            id: id.into(),
            kind: "build".into(),
            about: None,
            state,
            text: "Building Blender".into(),
            percent,
            error: None,
            code: None,
            result: None,
        }
    }

    fn known(status: Status) -> Known {
        Known {
            status: Some(status),
            ..Known::default()
        }
    }

    fn line(known: &Known) -> Option<(String, Tone)> {
        match known.say(&Catalog::default()) {
            Changes::Here { line, .. } | Changes::Visiting { line, .. } => {
                line.map(|line| (line.text, line.tone))
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn before_the_first_answer_nothing_is_claimed() {
        let mut known = Known::default();
        assert_eq!(known.say(&Catalog::default()), Changes::Loading);
        known.gone = true;
        assert_eq!(known.say(&Catalog::default()), Changes::Unavailable);
    }

    #[test]
    fn counts_changes_and_new_versions() {
        let uncommitted = |id: &str| Uncommitted {
            id: id.into(),
            difference: difference(id, id),
            files: vec![],
            when: None,
        };
        let from = |computer: &str, versions| IncomingFrom {
            computer: computer.into(),
            versions,
        };
        let mut known = known(Status {
            uncommitted: vec![uncommitted("a"), uncommitted("b"), uncommitted("c")],
            incoming: vec![from("thinkpad", 2), from("studio", 1), from("old", 0)],
            ..Status::default()
        });
        let says = |known: &Known, words: &str| {
            let here = Changes::Here {
                count: 3,
                new: Some((3, words.into())),
                line: None,
            };
            assert_eq!(known.say(&Catalog::default()), here);
        };
        says(&known, "New in your repository");
        // A profile that still holds several computers says which one it was.
        known.status.as_mut().unwrap().computers = vec!["desktop".into(), "thinkpad".into()];
        says(&known, "New from thinkpad and studio");
    }

    #[test]
    fn a_build_shows_its_progress_and_then_its_result() {
        let blender = |state| pending("software.apps.blender", "Blender installed", state);
        let mut known = known(Status {
            pending: vec![blender(PendingState::Building)],
            ..Status::default()
        });
        known.job(job("job-1", JobState::Running, Some(40)));
        let Changes::Here {
            line: Some(bar), ..
        } = known.say(&Catalog::default())
        else {
            panic!("a line");
        };
        assert_eq!(
            (bar.text.as_str(), bar.percent),
            ("Building Blender", Some(40))
        );

        known.job(job("job-1", JobState::Done, Some(100)));
        assert_eq!(known.build, None);
        known.status.as_mut().unwrap().pending = vec![blender(PendingState::Built)];
        assert_eq!(line(&known), Some(("Blender is built".into(), Tone::Good)));
        known.status.as_mut().unwrap().pending = vec![blender(PendingState::Failed)];
        assert_eq!(
            line(&known),
            Some(("Blender wasn't built".into(), Tone::Bad))
        );
        known.status.as_mut().unwrap().pending = vec![blender(PendingState::NeedsRestart)];
        assert_eq!(
            line(&known),
            Some(("Waits for a restart".into(), Tone::Attention))
        );
        let screen = pending("next-start.screen", "", PendingState::NeedsRestart);
        known.status.as_mut().unwrap().pending = vec![screen];
        assert_eq!(
            line(&known),
            Some(("A part waits for a restart".into(), Tone::Plain))
        );
    }

    /// An app of the set.
    fn coming(app: &str, what: &str, state: PendingState) -> Pending {
        let mut pending = pending(&format!("software.apps.{app}"), what, state);
        pending.difference.activation = Activation::Live;
        pending
    }

    #[test]
    fn an_app_on_its_way_shows_how_far_it_is_itself() {
        let mut known = known(Status {
            pending: vec![
                coming("blender", "Blender installed", PendingState::Building),
                coming("gimp", "GIMP installed", PendingState::Building),
                coming("krita", "Krita removed", PendingState::Building),
            ],
            ..Status::default()
        });
        let about = |id: &str, app: &str, state, percent| Job {
            kind: "apps".into(),
            about: Some(app.into()),
            ..job(id, state, percent)
        };
        let bar = |known: &Known| match known.say(&Catalog::default()) {
            Changes::Here {
                line: Some(line), ..
            } => (line.text, line.tone, line.percent),
            other => panic!("{other:?}"),
        };
        let blender = "Getting Blender ready".to_owned();
        assert_eq!(bar(&known), (blender, Tone::Plain, Some(0)));
        let mut all = about("job-0", "", JobState::Running, Some(20));
        (all.about, all.text) = (None, "Getting your apps ready".into());
        known.job(all.clone());
        assert_eq!(bar(&known), (all.text, Tone::Plain, Some(20)));
        // GIMP comes first, and the build of something else has another number. It isn't over before the apps are there.
        known.job(job("job-1", JobState::Running, Some(90)));
        known.job(about("job-2", "gimp", JobState::Running, Some(40)));
        let gimp = "Getting GIMP ready".to_owned();
        assert_eq!(bar(&known), (gimp, Tone::Plain, Some(40)));
        known.job(about("job-2", "gimp", JobState::Done, None));
        known.job(job("job-1", JobState::Done, None));
        known.job(about("job-0", "", JobState::Done, None));
        assert!(known.apps.is_empty());
        let pending = &mut known.status.as_mut().unwrap().pending;
        pending.drain(..2);
        let krita = "Taking Krita out".to_owned();
        assert_eq!(bar(&known), (krita, Tone::Plain, Some(0)));
        // Nothing is left to do for the owner once it is over.
        known.status.as_mut().unwrap().pending.clear();
        assert_eq!(line(&known), None);
    }

    #[test]
    fn what_is_built_and_what_cant_be_had_shows_beside_apps() {
        let steam = |state| pending("software.apps.steam", "Steam installed", state);
        let blender = |state| coming("blender", "Blender installed", state);
        let say = |pending: Vec<Pending>| {
            let status = Status {
                pending,
                ..Status::default()
            };
            line(&known(status)).map(|(text, _)| text)
        };
        use PendingState::{Building, Built, Failed, Waiting};
        let says = |text: &str| Some(text.to_owned());
        assert_eq!(
            say(vec![blender(Building), steam(Building)]),
            says("Building Steam")
        );
        assert_eq!(
            say(vec![blender(Building), steam(Built)]),
            says("Getting Blender ready")
        );
        assert_eq!(
            say(vec![blender(Failed), steam(Built)]),
            says("Blender wasn't built")
        );
        assert_eq!(say(vec![blender(Waiting)]), None);
    }

    #[test]
    fn an_older_build_that_ends_late_changes_nothing() {
        let mut known = known(Status::default());
        known.job(job("job-1", JobState::Running, Some(90)));
        known.job(job("job-2", JobState::Running, Some(5)));
        known.job(job("job-1", JobState::Running, Some(95)));
        known.job(job("job-1", JobState::Cancelled, None));
        assert_eq!(known.build.as_ref().map(|b| b.id.as_str()), Some("job-2"));
        let mut push = job("job-3", JobState::Running, None);
        push.kind = "push".into();
        known.job(push);
        assert_eq!(known.build.as_ref().map(|b| b.id.as_str()), Some("job-2"));
    }

    #[test]
    fn several_changes_are_counted() {
        let several = |state| Status {
            pending: vec![
                pending("software.apps.gimp", "GIMP installed", state),
                pending("services.printing", "Printing turned on", state),
            ],
            ..Status::default()
        };
        let say = |state| line(&known(several(state))).unwrap().0;
        assert_eq!(say(PendingState::Building), "Building 2 changes");
        assert_eq!(say(PendingState::Built), "2 changes are built");
        assert_eq!(say(PendingState::Failed), "The build failed");
        assert_eq!(line(&known(several(PendingState::Waiting))), None);
    }

    #[test]
    fn a_visit_says_which_version_it_is() {
        let known = known(Status {
            visiting: Some(Version {
                id: "abc".into(),
                message: "Firefox and printing\n".into(),
                computer: "desktop".into(),
                time: String::new(),
                current: true,
                reach: Reach::RightAway,
                local: false,
            }),
            ..Status::default()
        });
        assert_eq!(
            known.say(&Catalog::default()),
            Changes::Visiting {
                version: "Firefox and printing".into(),
                line: None
            }
        );
    }

    #[test]
    fn a_notice_comes_before_everything_else() {
        let known = known(Status {
            notice: Some("Your profile can't be read.".into()),
            pending: vec![pending("software.apps.gimp", "", PendingState::Built)],
            ..Status::default()
        });
        assert_eq!(
            line(&known),
            Some(("Your profile can't be read.".into(), Tone::Bad))
        );
    }

    #[test]
    fn while_another_version_is_put_in_place_nothing_seems_to_wait() {
        let mut known = known(Status {
            pending: vec![pending(
                "software.apps.blender",
                "Blender removed",
                PendingState::Built,
            )],
            ..Status::default()
        });
        let visit = |id: &str, state| Job {
            kind: "visit".into(),
            ..job(id, state, None)
        };
        assert!(line(&known).is_some());
        known.job(visit("1", JobState::Running));
        assert_eq!(line(&known), None);
        // The end of an earlier one says nothing about this one.
        known.job(visit("0", JobState::Done));
        assert_eq!(line(&known), None);
        known.job(visit("1", JobState::Failed));
        assert!(line(&known).is_some());

        let blender = coming("blender", "Blender removed", PendingState::Building);
        known.status.as_mut().unwrap().pending = vec![blender];
        assert!(line(&known).is_some());
        known.job(visit("2", JobState::Running));
        assert_eq!(line(&known), None);
    }
}
