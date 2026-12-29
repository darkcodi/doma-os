//! Who is asking, and what the owner has chosen so far. Nothing here draws or talks to anybody.

use crate::sheet::{Picks, Sheet, Tick, unanswered};
use doma_permissions::{Answer, FirstStart, Kind, Level, Question};
use std::collections::VecDeque;

/// Tells questions apart. Whoever takes them in gives each one of its own.
pub type Ticket = u64;

/// How many questions wait at most. An app that asks in a loop is turned away, not given a thousand windows.
const MOST: usize = 16;

/// What the service wants to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Question(Question),
    FirstStart(FirstStart),
}

/// What the owner says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Answer(Answer),
    FirstStart(FirstStart),
}

impl Asked {
    fn app(&self) -> &str {
        match self {
            Asked::Question(question) => &question.app,
            Asked::FirstStart(first) => &first.app,
        }
    }

    /// What it means if nobody answers.
    pub fn unanswered(&self) -> Said {
        match self {
            Asked::Question(_) => Said::Answer(unanswered()),
            Asked::FirstStart(first) => Said::FirstStart(FirstStart {
                start: false,
                ..first.clone()
            }),
        }
    }
}

/// The rows of the first start, as in its approved picture.
pub const ROWS: [(Kind, &str, &str); 7] = [
    (Kind::Internet, "internet", "Internet"),
    (Kind::Home, "home", "Devices at home"),
    (Kind::Folders, "folders", "Your folders"),
    (Kind::Programs, "programs", "Other programs"),
    (Kind::Screen, "screen", "Screen"),
    (Kind::Camera, "camera", "Camera"),
    (Kind::Microphone, "microphone", "Microphone"),
];

/// What a row can say, from left to right.
pub const LEVELS: [(Level, &str, &str); 3] = [
    (Level::No, "no", "No"),
    (Level::Ask, "ask", "Ask"),
    (Level::Yes, "yes", "Yes"),
];

/// A question with what is chosen in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub ticket: Ticket,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Question {
        question: Question,
        sheet: Box<Sheet>,
        picks: Picks,
    },
    FirstStart(FirstStart),
}

impl Open {
    /// `None` if this is nothing to ask here.
    fn new(ticket: Ticket, asked: Asked, home: Option<&str>) -> Option<Open> {
        let what = match asked {
            Asked::Question(question) => {
                let sheet = Box::new(Sheet::new(&question, home)?);
                let picks = sheet.picks();
                What::Question {
                    question,
                    sheet,
                    picks,
                }
            }
            Asked::FirstStart(mut first) => {
                for (kind, ..) in ROWS {
                    first.levels.entry(kind).or_insert(kind.at_first());
                }
                What::FirstStart(first)
            }
        };
        Some(Open { ticket, what })
    }

    fn asked(&self) -> Asked {
        match &self.what {
            What::Question { question, .. } => Asked::Question(question.clone()),
            What::FirstStart(first) => Asked::FirstStart(first.clone()),
        }
    }

    /// The name of the app's icon, or the path of a file with it.
    pub fn icon(&self) -> &str {
        match &self.what {
            What::Question { question, .. } => &question.icon,
            What::FirstStart(first) => &first.icon,
        }
    }

    /// A box was ticked, or not any more.
    pub fn tick(&mut self, tick: Tick, on: bool) {
        if let What::Question { picks, .. } = &mut self.what {
            picks.ticked.retain(|other| *other != tick);
            if on {
                picks.ticked.push(tick);
            }
        }
    }

    /// How far a yes goes.
    pub fn choose(&mut self, at: usize) {
        if let What::Question { picks, sheet, .. } = &mut self.what
            && at < sheet.reach.len()
        {
            picks.reach = at;
        }
    }

    /// A row of the first start says something else now.
    pub fn level(&mut self, row: &str, level: &str) {
        if let What::FirstStart(first) = &mut self.what
            && let Some((kind, ..)) = ROWS.iter().find(|(_, id, _)| *id == row)
            && let Some((level, ..)) = LEVELS.iter().find(|(_, id, _)| *id == level)
        {
            first.levels.insert(*kind, *level);
        }
    }

    /// What this button says. `None` if there is no such button.
    fn said(&self, button: &str) -> Option<Said> {
        match &self.what {
            What::Question { sheet, picks, .. } => sheet.answer(button, picks).map(Said::Answer),
            What::FirstStart(first) if button == "start" => Some(Said::FirstStart(FirstStart {
                start: true,
                ..first.clone()
            })),
            What::FirstStart(_) => (button == "cancel").then(|| self.asked().unanswered()),
        }
    }
}

/// All questions, the oldest first. Only that one shows.
#[derive(Debug, Default)]
pub struct Queue {
    waiting: VecDeque<Open>,
    /// The owner's folder.
    home: Option<String>,
}

impl Queue {
    pub fn new(home: Option<String>) -> Queue {
        Queue {
            home,
            ..Queue::default()
        }
    }

    /// Another question. `false` if too many wait already, or if it is none for this window.
    #[must_use]
    pub fn ask(&mut self, ticket: Ticket, asked: Asked) -> bool {
        if self.waiting.len() >= MOST {
            return false;
        }
        let Some(open) = Open::new(ticket, asked, self.home.as_deref()) else {
            return false;
        };
        self.waiting.push_back(open);
        true
    }

    /// The question that shows.
    pub fn front(&self) -> Option<&Open> {
        self.waiting.front()
    }

    pub fn front_mut(&mut self, ticket: Ticket) -> Option<&mut Open> {
        self.waiting
            .front_mut()
            .filter(|open| open.ticket == ticket)
    }

    /// The owner has clicked this button of the question that shows. A late click on a window that has given way to the next one
    /// answers nothing.
    pub fn click(&mut self, ticket: Ticket, button: &str) -> Option<Said> {
        let said = self.front_mut(ticket)?.said(button)?;
        self.waiting.pop_front();
        Some(said)
    }

    /// The window was closed, or nobody has answered for too long.
    pub fn close(&mut self, ticket: Ticket) -> Option<Said> {
        let said = self.front_mut(ticket)?.asked().unanswered();
        self.waiting.pop_front();
        Some(said)
    }

    /// Whoever asked has gone, or doesn't want to know any more.
    pub fn forget(&mut self, ticket: Ticket) {
        self.waiting.retain(|open| open.ticket != ticket);
    }

    /// The app has ended. Returns its questions, and what is said to them.
    pub fn forget_app(&mut self, app: &str) -> Vec<(Ticket, Said)> {
        let waiting = std::mem::take(&mut self.waiting).into_iter();
        let (gone, stay): (Vec<Open>, Vec<Open>) =
            waiting.partition(|open| open.asked().app() == app);
        self.waiting = stay.into();
        gone.iter()
            .map(|open| (open.ticket, open.asked().unanswered()))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permissions::Request;

    fn camera(app: &str) -> Asked {
        Asked::Question(Question {
            app: app.into(),
            name: app.into(),
            icon: String::new(),
            request: Request::Camera,
        })
    }

    #[test]
    fn the_portal_asks_about_the_screen_and_nobody_here() {
        let mut asked = camera("obs");
        if let Asked::Question(question) = &mut asked {
            question.request = Request::Screen;
        }
        let mut queue = Queue::default();
        assert!(!queue.ask(0, asked));
        assert!(queue.is_empty());
    }

    #[test]
    fn one_after_the_other_and_not_too_many() {
        let mut queue = Queue::default();
        for ticket in 0..MOST as Ticket {
            assert!(queue.ask(ticket, camera("a")));
        }
        assert!(!queue.ask(99, camera("a")));
        assert_eq!(queue.click(1, "allow"), None, "it doesn't show yet");
        assert_eq!(queue.click(0, "open"), None, "there is no such button");
        assert!(matches!(queue.click(0, "allow"), Some(Said::Answer(answer)) if answer.allow));
        assert_eq!(queue.click(0, "allow"), None, "it is over");
        assert_eq!(queue.close(1), Some(Said::Answer(unanswered())));
        queue.forget(2);
        assert_eq!(queue.front().unwrap().ticket, 3);
    }

    #[test]
    fn the_questions_of_an_app_end_with_it() {
        let mut queue = Queue::default();
        for (ticket, app) in [(1, "a"), (2, "b"), (3, "a")] {
            assert!(queue.ask(ticket, camera(app)));
        }
        let gone = queue.forget_app("a");
        assert_eq!(gone.iter().map(|(t, _)| *t).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(queue.front().unwrap().ticket, 2);
    }

    #[test]
    fn the_first_start_comes_back_with_what_was_chosen() {
        let first = FirstStart {
            app: "blender".into(),
            levels: [(Kind::Internet, Level::Yes), (Kind::Clipboard, Level::Ask)].into(),
            ..FirstStart::default()
        };
        let mut queue = Queue::default();
        assert!(queue.ask(1, Asked::FirstStart(first.clone())));
        let open = queue.front_mut(1).unwrap();
        open.level("home", "yes");
        open.level("nothing", "yes");
        let Some(Said::FirstStart(said)) = queue.click(1, "start") else {
            panic!("no answer");
        };
        assert!(said.start);
        assert_eq!(said.levels[&Kind::Internet], Level::Yes);
        assert_eq!(said.levels[&Kind::Home], Level::Yes);
        assert_eq!(said.levels[&Kind::Folders], Level::Ask);
        assert_eq!(said.levels[&Kind::Clipboard], Level::Ask, "it isn't lost");
        assert!(queue.ask(2, Asked::FirstStart(first)));
        assert!(matches!(queue.click(2, "cancel"), Some(Said::FirstStart(said)) if !said.start));
    }
}
