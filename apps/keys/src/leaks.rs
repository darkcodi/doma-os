//! **Check for leaked passwords…**: asks a list on the internet, after a click, with five letters of a checksum for each password. The service
//! compares the answers, so this never knows which one was meant. Package 9.

use crate::part::{self, Msg, Part as Window, Stays};
use crate::rows::icon;
use doma_guard::clean;
use doma_keys::{About, Event as Happened, Kind, Refusal, Reply, Request, State};
use doma_toolkit::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

const KEY: &str = "leaks";
const LIST: &str = "leaks.list";

/// [Have I Been Pwned](https://haveibeenpwned.com/API/v3#PwnedPasswords). The five letters come behind it.
const PWNED: &str = "https://api.pwnedpasswords.com/range/";

const QUESTIONS: u32 = 1;
const ONE_MORE: u32 = 2;
const FINISHED: u32 = 3;

/// An answer has about two thousand lines of 40 letters, and never more than ten times that.
const LARGEST: u64 = 1 << 20;
/// How many are on their way at the same time.
const AT_ONCE: usize = 4;

enum Page {
    /// What it does, and the button.
    About,
    Looks,
    Done(Vec<Found>),
}

/// A password that somebody has published.
struct Found {
    title: String,
    about: String,
    times: u32,
}

pub struct Leaks {
    /// Where the list is. Tests have one of their own.
    list: String,
    page: Page,
    questions: Option<Vec<String>>,
    answered: usize,
    stops: Arc<AtomicBool>,
    trouble: String,
}

pub fn open() -> Option<Box<dyn Window>> {
    Some(at(PWNED))
}

/// The same with another list.
#[doc(hidden)]
pub fn at(list: &str) -> Box<dyn Window> {
    Box::new(Leaks {
        list: list.into(),
        page: Page::About,
        questions: None,
        answered: 0,
        stops: Arc::default(),
        trouble: String::new(),
    })
}

/// What a look came to. `Err` is a sentence.
struct Looked(Result<Vec<Found>, String>);

/// Asks one question after the other, and hands each answer to the service as it came.
fn look(
    list: &str,
    socket: Option<PathBuf>,
    questions: &[String],
    stops: &AtomicBool,
    one_more: &(dyn Fn(usize) + Sync),
) -> Result<Vec<Found>, String> {
    let agent = doma_download::agent();
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let trouble: Mutex<Option<String>> = Mutex::default();
    let is_over = || {
        let trouble = trouble.lock().unwrap_or_else(PoisonError::into_inner);
        trouble.is_some() || stops.load(Ordering::Relaxed)
    };
    let fetch = |question: &String| -> Result<(), String> {
        let nobody =
            |_| "The list of leaked passwords can't be reached. Try again later.".to_owned();
        let address = format!("{list}{question}");
        // With made-up lines, so that nobody can tell from the size of an answer what the question was.
        let request = agent.get(&address).header("Add-Padding", "true");
        let mut answer = request.call().map_err(nobody)?;
        if answer.status().as_u16() != 200 {
            return Err(format!(
                "The list of leaked passwords said no ({}). Try again later.",
                answer.status().as_u16()
            ));
        }
        let body = answer.body_mut().with_config().limit(LARGEST);
        let answer = body.read_to_string().map_err(nobody)?;
        let request = Request::Leaked {
            question: question.clone(),
            answer,
        };
        let taken = part::with_client(socket.clone(), |keys| keys.ask(&request));
        taken.map(drop).map_err(|why| why.to_string())
    };
    std::thread::scope(|threads| {
        for _ in 0..AT_ONCE.min(questions.len()) {
            threads.spawn(|| {
                while !is_over()
                    && let Some(question) = questions.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    match fetch(question) {
                        Ok(()) => one_more(done.fetch_add(1, Ordering::Relaxed) + 1),
                        Err(why) => {
                            let mut first = trouble.lock().unwrap_or_else(PoisonError::into_inner);
                            first.get_or_insert(why);
                        }
                    }
                }
            });
        }
    });
    if let Some(why) = trouble.into_inner().unwrap_or_else(PoisonError::into_inner) {
        return Err(why);
    }
    found(socket).map_err(|why| why.to_string())
}

/// The names of those that were in the list. Also the ignored ones, or it would say that there are none.
fn found(socket: Option<PathBuf>) -> Result<Vec<Found>, Refusal> {
    part::with_client(socket, |keys| {
        let (hints, rows) = (keys.found_leaks()?, keys.rows()?);
        let leaked = hints.into_iter().filter_map(|hint| match hint.about {
            About::Leaked(times) => Some((hint.id?, times)),
            _ => None,
        });
        let found = leaked.filter_map(|(id, times)| {
            let row = rows.iter().find(|row| row.id == id)?;
            Some(Found {
                title: clean(&row.title, 80),
                about: clean(&row.about, 80),
                times,
            })
        });
        Ok(found.collect())
    })
}

/// `10,434,004`
fn number(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

impl Leaks {
    fn begin(&mut self, cx: &mut Cx<Msg>) {
        let Some(questions) = self.questions.clone() else {
            return;
        };
        (self.page, self.answered) = (Page::Looks, 0);
        self.trouble.clear();
        self.stops = Arc::default();
        let (list, socket, stops) = (self.list.clone(), part::socket(), self.stops.clone());
        cx.work_with(move |sender| {
            let say = |what, done: Box<dyn std::any::Any + Send>| {
                let to = KEY;
                sender.send(Msg::Done { to, what, done });
            };
            let one_more = |count: usize| say(ONE_MORE, Box::new(count));
            let looked = look(&list, socket, &questions, &stops, &one_more);
            say(FINISHED, Box::new(Looked(looked)));
        });
    }

    fn says(&self, otherwise: &str) -> View {
        let is_trouble = !self.trouble.is_empty();
        let words = if is_trouble { &self.trouble } else { otherwise };
        let line = label("leaks.says", words).wrapped();
        match is_trouble {
            true => line.ink(Paint::Warn),
            false => line.soft(),
        }
    }

    fn about(&self) -> View {
        let count = self.questions.as_ref().map(Vec::len);
        let size = match count {
            None => String::new(),
            Some(0) => "There are no passwords in Doma Keys yet.".into(),
            // Each answer has about 80 kB.
            Some(count) => {
                let one = match count {
                    1 => "password",
                    _ => "different passwords",
                };
                let size = match (count * 80).div_ceil(1000) {
                    1 => String::new(),
                    size => format!(" The answers are about {size} MB."),
                };
                format!("You have {} {one}.{size}", number(count))
            }
        };
        dialog(
            "shield-on",
            [
                paragraph(
                    "Doma asks Have I Been Pwned whether your passwords are in one of the lists that thieves have published.",
                ),
                paragraph(
                    "It gets five letters of a checksum for each password, and those fit hundreds of others. It never gets a password, \
                     a name or a website.",
                )
                .margins(8.0, 0.0, 8.0, 0.0),
                self.says(&size),
            ],
            [
                button("leaks.check", "Check").on_return().enabled(count > Some(0)),
                button("leaks.close", "Cancel").on_escape(),
            ],
        )
    }

    fn looks(&self) -> View {
        let all = self.questions.as_ref().map_or(1, Vec::len).max(1);
        let done = self.answered as f64 / all as f64;
        dialog(
            "shield-on",
            [
                label(
                    "leaks.count",
                    format!("{} of {}", number(self.answered), number(all)),
                )
                .margins(0.0, 0.0, 6.0, 0.0),
                progress("leaks.progress", "Looking up your passwords", done),
            ],
            [button("leaks.close", "Cancel").on_escape()],
        )
    }

    fn done(&self, found: &[Found], cx: &ViewCx) -> View {
        let all = self.questions.as_ref().map_or(0, Vec::len);
        let close = button("leaks.close", "Close").on_return().on_escape();
        if found.is_empty() {
            let words = match all {
                1 => "Your password isn't in any of these lists.".to_owned(),
                all => format!("None of your {} passwords is in these lists.", number(all)),
            };
            return dialog("ok", [label("leaks.result", words).wrapped()], [close]);
        }
        let sizes = &cx.look().size.keys_parts;
        let [name, about, times] = sizes.leaked;
        let columns = Columns::new([
            Column::growing("name", "Name", name).unsorted(),
            Column::new("about", "For", about).unsorted(),
            Column::new("times", "Published", times).unsorted(),
        ])
        .fit(cx, LIST);
        let list = List::new(LIST, found.len())
            .name("Published passwords")
            .columns(&columns)
            .show(cx, |at| {
                let one = &found[at];
                let times = match one.times {
                    1 => "once".to_owned(),
                    times => format!("{} times", number(times as usize)),
                };
                let cells = [
                    named(icon(&Kind::Login), one.title.as_str(), false),
                    text(one.about.as_str()),
                    text(times),
                ];
                columns
                    .row(cx, cells)
                    .id(format!("leaks.line.{at}"))
                    .role(Kit::ListItem)
                    .name(one.title.as_str())
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .height(sizes.leaked_list);
        let words = match found.len() {
            1 => "One password is in these lists. Change it on its website, and wherever else you use it.".to_owned(),
            count => format!(
                "{} passwords are in these lists. Change them on their websites, and wherever else you use them.",
                number(count)
            ),
        };
        dialog(
            "warning",
            [
                label("leaks.result", words).wrapped(),
                list.margins(8.0, 0.0, 8.0, 0.0),
                self.says(match found.len() {
                    1 => "It stays in To look at until you have changed or ignored it.",
                    _ => "They stay in To look at until you have changed or ignored them.",
                }),
            ],
            [close],
        )
    }
}

impl Window for Leaks {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        let width = Look::built_in().size.keys_parts.leaks;
        WindowSpec::dialog(KEY, "Check for Leaked Passwords", "keys", width).icon("key")
    }

    fn view(&self, cx: &ViewCx) -> View {
        match &self.page {
            Page::About => self.about(),
            Page::Looks => self.looks(),
            Page::Done(found) => self.done(found, cx),
        }
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        part::ask(cx, KEY, QUESTIONS, Request::LeakQuestions);
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) | ("leaks.close", What::Activate) => {
                self.stops.store(true, Ordering::Relaxed);
                return Stays::Closes;
            }
            ("leaks.check", What::Activate) => self.begin(cx),
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Happened(Happened::Status(status)) if status.state != State::Open => {
                self.stops.store(true, Ordering::Relaxed);
            }
            Msg::Answer {
                what: QUESTIONS,
                answer,
                ..
            } => match answer {
                Ok(Reply::Leaks(questions)) => self.questions = Some(questions),
                Ok(_) => self.trouble = "Doma Keys gave an odd answer.".into(),
                Err(why) => self.trouble = why.to_string(),
            },
            Msg::Done { what, done, .. } => match what {
                ONE_MORE => {
                    if let Ok(count) = done.downcast::<usize>() {
                        // Two threads can say theirs in the other order.
                        self.answered = self.answered.max(*count);
                    }
                }
                FINISHED => {
                    if let Ok(looked) = done.downcast::<Looked>() {
                        self.page = match looked.0 {
                            Ok(found) => Page::Done(found),
                            Err(why) => {
                                self.trouble = why;
                                Page::About
                            }
                        };
                    }
                }
                _ => {}
            },
            _ => {}
        }
        Stays::Open
    }

    fn locked(&mut self) -> Stays {
        self.stops.store(true, Ordering::Relaxed);
        Stays::Closes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers_can_be_read() {
        for (count, shown) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1,000"),
            (10_434_004, "10,434,004"),
        ] {
            assert_eq!(number(count), shown);
        }
    }
}
