//! Reads what programs write, and writes what the person types. On a thread for each tab, so that no amount of output
//! holds up the window, and nothing in the window holds up a program.

use std::{
    collections::VecDeque,
    io,
    os::fd::{AsFd, OwnedFd},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender as Queue, channel},
    },
    time::Instant,
};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    sync::FairMutex,
    term::ClipboardType,
    vte::ansi::{NamedColor, Processor, Rgb},
};
use rustix::{
    event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll},
    io::Errno,
};

use crate::{
    guard::{Endless, Guard},
    shell::{Room, Shell},
    words,
};

/// What a tab has to tell the window. There is at most one of each kind on its way for every tab, however much a program
/// writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    /// The screen is different.
    Output,
    /// Something else is, see [`News`].
    News,
}

/// What has happened in a tab since the window looked.
#[derive(Debug, Default, PartialEq)]
pub struct News {
    /// A new title, or none any more.
    pub title: Option<Option<String>>,
    pub bell: bool,
    /// For the clipboard.
    pub copied: Option<String>,
    /// For the middle button.
    pub marked: Option<String>,
    /// The program has ended, with this code if it wasn't stopped by force.
    pub ended: Option<Option<i32>>,
}

/// Something that a program wants to know, answered with what it has written right before.
enum Question {
    Color(usize, Arc<dyn Fn(Rgb) -> String + Sync + Send>),
    Size(Arc<dyn Fn(WindowSize) -> String + Sync + Send>),
    Answered(String),
}

/// Hears what the emulation has to say while it works.
#[derive(Clone)]
pub struct Ear(Arc<Said>);

struct Said {
    call: Box<dyn Fn(Call) + Send + Sync>,
    news: Mutex<News>,
    questions: Mutex<Vec<Question>>,
    /// The window knows that there is output, and hasn't looked yet.
    told_output: AtomicBool,
    told_news: AtomicBool,
}

/// More than this isn't copied by a program, but written by mistake or to do harm.
const MOST_COPIED: usize = 8 * 1024 * 1024;
const LONGEST_TITLE: usize = 200;

fn lock<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Ear {
    pub fn new(call: impl Fn(Call) + Send + Sync + 'static) -> Ear {
        Ear(Arc::new(Said {
            call: Box::new(call),
            news: Mutex::default(),
            questions: Mutex::default(),
            told_output: AtomicBool::new(false),
            told_news: AtomicBool::new(false),
        }))
    }

    /// The window looks at the screen now, and wants to hear of whatever comes after this.
    pub fn looked(&self) {
        self.0.told_output.store(false, Ordering::Release);
    }

    pub fn take_news(&self) -> News {
        self.0.told_news.store(false, Ordering::Release);
        std::mem::take(&mut lock(&self.0.news))
    }

    fn output(&self) {
        if !self.0.told_output.swap(true, Ordering::AcqRel) {
            (self.0.call)(Call::Output);
        }
    }

    fn news(&self, change: impl FnOnce(&mut News)) {
        change(&mut lock(&self.0.news));
        if !self.0.told_news.swap(true, Ordering::AcqRel) {
            (self.0.call)(Call::News);
        }
    }
}

impl EventListener for Ear {
    fn send_event(&self, event: Event) {
        let question = match event {
            Event::Title(title) => {
                let title =
                    Some(words::plain(&title, LONGEST_TITLE)).filter(|title| !title.is_empty());
                return self.news(|news| news.title = Some(title));
            }
            Event::ResetTitle => return self.news(|news| news.title = Some(None)),
            Event::Bell => return self.news(|news| news.bell = true),
            Event::ClipboardStore(place, text) if text.len() <= MOST_COPIED => {
                return self.news(|news| match place {
                    ClipboardType::Clipboard => news.copied = Some(text),
                    ClipboardType::Selection => news.marked = Some(text),
                });
            }
            Event::ColorRequest(index, answer) => Question::Color(index, answer),
            Event::TextAreaSizeRequest(answer) => Question::Size(answer),
            Event::PtyWrite(answer) => Question::Answered(answer),
            _ => return,
        };
        lock(&self.0.questions).push(question);
    }
}

/// What the window wants of the thread.
#[derive(Debug)]
enum Order {
    Write(Vec<u8>),
    Resize(Room),
    End,
}

/// The way from the window to the thread of a tab. The thread ends when this is dropped, and its program with it.
pub struct Line {
    orders: Queue<Order>,
    bell: Arc<OwnedFd>,
}

impl Line {
    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            self.order(Order::Write(bytes));
        }
    }

    pub fn resize(&self, room: Room) {
        self.order(Order::Resize(room));
    }

    fn order(&self, order: Order) {
        if self.orders.send(order).is_ok() {
            let _ = rustix::io::write(&self.bell, &1u64.to_ne_bytes());
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.order(Order::End);
    }
}

/// The colors that programs hear of when they ask. The window changes them.
pub type Colors = Arc<Mutex<Box<dyn Fn(usize) -> Rgb + Send>>>;

struct Feed {
    shell: Shell,
    term: Arc<FairMutex<Term<Ear>>>,
    ear: Ear,
    colors: Colors,
    room: Room,
    parser: Processor,
    endless: Endless,
    orders: Receiver<Order>,
    bell: Arc<OwnedFd>,
    /// What the program hasn't read yet.
    typed: VecDeque<u8>,
    read: Vec<u8>,
    /// Nobody has the terminal open any more, but the program goes on.
    is_left: bool,
}

/// Answers for a program that doesn't read them. It gets no more of them after that.
const MOST_ANSWERS: usize = 64 * 1024;

/// As much as is taken in before anybody else gets a turn: the window, which wants to draw, and what was typed.
const AT_ONCE: usize = 64 * 1024;

pub fn start(
    shell: Shell,
    room: Room,
    term: Arc<FairMutex<Term<Ear>>>,
    ear: Ear,
    colors: Colors,
) -> io::Result<Line> {
    let bell = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
    let (orders, given) = channel();
    let feed = Feed {
        shell,
        term,
        ear,
        colors,
        room,
        parser: Processor::new(),
        endless: Endless::default(),
        orders: given,
        bell: bell.clone(),
        typed: VecDeque::new(),
        read: vec![0; AT_ONCE],
        is_left: false,
    };
    std::thread::Builder::new()
        .name("shell".into())
        .spawn(move || feed.run())?;
    Ok(Line { orders, bell })
}

impl Feed {
    fn run(mut self) {
        loop {
            let Some(ready) = self.wait() else { continue };
            // First what the person wants: Ctrl+C has to get through, whatever comes from the other side.
            loop {
                match self.orders.try_recv() {
                    Ok(Order::Write(bytes)) => self.typed.extend(bytes),
                    Ok(Order::Resize(room)) => {
                        self.room = room;
                        self.shell.resize(room);
                    }
                    Ok(Order::End) => return,
                    Err(_) => break,
                }
            }
            self.write();
            if ready.output {
                self.take_in();
            }
            if ready.ended {
                // What it wrote at the very end is still on its way. Others in there may go on writing for ever.
                for _ in 0..64 {
                    if !self.take_in() {
                        break;
                    }
                }
                let code = self.shell.code();
                self.ear.news(|news| news.ended = Some(code));
                return;
            }
        }
    }

    /// Sleeps until there is something to do.
    fn wait(&mut self) -> Option<Ready> {
        let until = self.parser.sync_timeout().sync_timeout();
        let left = until.map(|until| until.saturating_duration_since(Instant::now()));
        let left = left.and_then(|left| Timespec::try_from(left).ok());
        let wanted = match self.typed.is_empty() {
            true => PollFlags::IN,
            false => PollFlags::IN | PollFlags::OUT,
        };
        let mut fds = [
            PollFd::new(&*self.bell, PollFlags::IN),
            PollFd::new(&self.shell.ended, PollFlags::IN),
            PollFd::new(&self.shell.terminal, wanted),
        ];
        let count = if self.is_left { 2 } else { 3 };
        match poll(&mut fds[..count], left.as_ref()) {
            Ok(0) => {
                // A program began a picture and didn't finish it in time.
                self.parser
                    .stop_sync(&mut Guard::new(&mut self.term.lock()));
                self.ear.output();
                return None;
            }
            Ok(_) => {}
            Err(_) => return None,
        }
        let terminal = fds[2].revents();
        let ready = Ready {
            output: terminal.contains(PollFlags::IN),
            ended: fds[1].revents().contains(PollFlags::IN),
        };
        self.is_left |= terminal.contains(PollFlags::HUP) && !ready.output;
        if !fds[0].revents().is_empty() {
            let _ = rustix::io::read(&self.bell, &mut [0; 8]);
        }
        Some(ready)
    }

    /// Reads what is there. False if that was nothing.
    fn take_in(&mut self) -> bool {
        let mut count = 0;
        while count < self.read.len() {
            match rustix::io::read(&self.shell.terminal, &mut self.read[count..]) {
                Ok(0) => break,
                Ok(more) => count += more,
                Err(Errno::INTR) => {}
                // Nothing more at the moment, or nobody is left in there.
                Err(_) => break,
            }
        }
        if count == 0 {
            return false;
        }
        let answers = {
            let mut term = self.term.lock();
            let mut guard = Guard::new(&mut term);
            let parser = &mut self.parser;
            self.endless.pass(&self.read[..count], |bytes| {
                parser.advance(&mut guard, bytes)
            });
            self.answers(&term)
        };
        if self.typed.len() < MOST_ANSWERS {
            self.typed.extend(answers.into_bytes());
        }
        self.write();
        // Not for a picture that a program hasn't finished.
        if self.parser.sync_bytes_count() < count {
            self.ear.output();
        }
        true
    }

    fn answers(&self, term: &Term<Ear>) -> String {
        let questions = std::mem::take(&mut *lock(&self.ear.0.questions));
        let answer = |question| match question {
            Question::Answered(answer) => answer,
            Question::Color(index, answer) => {
                let set = (index <= NamedColor::Cursor as usize).then(|| term.colors()[index]);
                answer(set.flatten().unwrap_or_else(|| lock(&self.colors)(index)))
            }
            Question::Size(answer) => answer(WindowSize {
                num_lines: self.room.rows as u16,
                num_cols: self.room.columns as u16,
                cell_width: self.room.cell.0,
                cell_height: self.room.cell.1,
            }),
        };
        questions.into_iter().map(answer).collect()
    }

    fn write(&mut self) {
        while !self.typed.is_empty() {
            match rustix::io::write(self.shell.terminal.as_fd(), self.typed.as_slices().0) {
                Ok(0) => return,
                Ok(count) => drop(self.typed.drain(..count)),
                Err(Errno::INTR) => {}
                // The program doesn't read. It gets the rest when it does.
                Err(Errno::AGAIN) => return,
                Err(_) => return self.typed.clear(),
            }
        }
    }
}

struct Ready {
    output: bool,
    ended: bool,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use alacritty_terminal::{
        grid::Dimensions,
        index::{Column, Line as Row, Point},
        term::Config,
    };

    use super::*;

    const ROOM: Room = Room {
        columns: 80,
        rows: 24,
        cell: (8, 17),
    };

    struct Bench {
        term: Arc<FairMutex<Term<Ear>>>,
        ear: Ear,
        line: Line,
        calls: Receiver<Call>,
    }

    impl Bench {
        fn new(script: &str) -> Bench {
            let order = crate::shell::Order {
                command: ["sh", "-c", script].map(String::from).to_vec(),
                folder: None,
            };
            let shell = Shell::start(&order, ROOM).unwrap();
            let (sender, calls) = channel();
            let ear = Ear::new(move |call| _ = sender.send(call));
            let term = Term::new(Config::default(), &ROOM, ear.clone());
            let term = Arc::new(FairMutex::new(term));
            let black = Rgb { r: 0, g: 0, b: 0 };
            let colors: Colors = Arc::new(Mutex::new(Box::new(move |_| black)));
            let line = start(shell, ROOM, term.clone(), ear.clone(), colors).unwrap();
            Bench {
                term,
                ear,
                line,
                calls,
            }
        }

        fn screen(&self) -> String {
            let term = self.term.lock();
            term.bounds_to_string(
                Point::new(Row(0), Column(0)),
                Point::new(term.bottommost_line(), term.last_column()),
            )
        }

        /// Waits until the program has ended, and says how. Returns how often there was output.
        fn end(&self) -> (Option<i32>, usize) {
            let mut outputs = 0;
            loop {
                match self.calls.recv_timeout(Duration::from_secs(20)).unwrap() {
                    Call::Output => outputs += 1,
                    Call::News => {
                        if let Some(code) = self.ear.take_news().ended {
                            return (code, outputs);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_flood_calls_once_until_somebody_looks() {
        let bench = Bench::new("seq 200000; echo the end");
        assert_eq!(bench.end(), (Some(0), 1));
        assert!(bench.screen().contains("200000\nthe end"));
    }

    #[test]
    fn ctrl_c_gets_through_a_flood() {
        let bench = Bench::new("trap 'echo caught; exit 3' INT; yes flood");
        while !bench.screen().contains("flood") {
            bench.calls.recv_timeout(Duration::from_secs(20)).unwrap();
            bench.ear.looked();
        }
        bench.line.write("\x03");
        assert_eq!(bench.end().0, Some(3));
        assert!(bench.screen().contains("caught"));
    }

    #[test]
    fn answers_that_nobody_reads_hold_nothing_up() {
        // Ten times as much as fits.
        let bench =
            Bench::new("stty raw; yes \"$(printf '\\033[6n')\" | head -n 200000; echo the end");
        assert_eq!(bench.end().0, Some(0));
        assert!(bench.screen().contains("the end"));
    }

    #[test]
    fn a_program_that_leaves_its_terminal_can_still_end() {
        let bench = Bench::new("exec <&- >&- 2>&-; sleep 0.1; exit 4");
        assert_eq!(bench.end().0, Some(4));
    }
}
