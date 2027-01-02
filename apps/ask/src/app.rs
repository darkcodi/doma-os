//! One window for the oldest question, and none while nobody asks.

use crate::bus::{self, News};
use crate::guard::{AFTER_KEYS, Guard, LOOK_FIRST, Wait};
use crate::queue::{Queue, Said, Ticket};
use crate::sheet::Tick;
use crate::view::{self, CLOSE, Icon};
use doma_taskbar::installed::Places;
use doma_taskbar::pictures;
use doma_toolkit::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

pub const APP: AppInfo = AppInfo {
    id: "ask",
    name: "Doma",
};

/// The program ends when nobody has asked for this long. The bus starts it again.
const STAY: Duration = Duration::from_secs(30);

/// A question that is open for longer is a no that nobody remembers. The app doesn't wait forever.
const LONGEST: Duration = Duration::from_secs(5 * 60);

pub enum Msg {
    News(News),
    /// The window has been there for a moment.
    Looked(Wait),
    /// This question has been open for too long.
    TooLong(Ticket),
    /// Nothing happened since so many questions had been asked.
    Idle(u64),
    /// The icon with this name was found.
    Icon(String, Icon),
}

pub struct Ask {
    queue: Queue,
    answers: HashMap<Ticket, oneshot::Sender<Said>>,
    /// The question on screen.
    shown: Option<Ticket>,
    guard: Guard,
    icons: HashMap<String, Icon>,
    asked: u64,
    /// Without the bus, nobody can ask.
    ended: bool,
}

impl Ask {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Ask {
        Ask::on(None, start, cx)
    }

    /// Takes questions on another bus than the session's. For tests.
    pub fn on(address: Option<String>, _: Start, cx: &mut Cx<Msg>) -> Ask {
        cx.listen(|sender| async move {
            let news = sender.clone();
            let serving = bus::serve(address.as_deref(), move |said| news.send(Msg::News(said)));
            let why = match serving.await {
                // Dropping the connection would give the name back.
                Ok(connection) => {
                    connection.closed().await;
                    "the bus has gone".into()
                }
                Err(error) => error.to_string(),
            };
            sender.send(Msg::News(News::Closed(why)));
        });
        cx.after(STAY, Msg::Idle(0));
        Ask {
            queue: Queue::new(std::env::var("HOME").ok()),
            answers: HashMap::new(),
            shown: None,
            guard: Guard::default(),
            icons: HashMap::new(),
            asked: 0,
            ended: false,
        }
    }

    fn answer(&mut self, ticket: Ticket, said: Option<Said>, cx: &mut Cx<Msg>) {
        if let Some(said) = said {
            if let Some(answer) = self.answers.remove(&ticket) {
                // Whoever asked may have gone. Then there is nobody to tell.
                let _ = answer.send(said);
            }
            self.show_next(cx);
        }
    }

    /// Every question gets a window of its own, so that a click on the last one can't reach the next.
    fn show_next(&mut self, cx: &mut Cx<Msg>) {
        let next = self.queue.front().map(|open| open.ticket);
        if next == self.shown {
            return;
        }
        self.shown = next;
        match next {
            Some(ticket) => {
                cx.after(LOOK_FIRST, Msg::Looked(self.guard.begin()));
                cx.after(LONGEST, Msg::TooLong(ticket));
            }
            None => cx.after(STAY, Msg::Idle(self.asked)),
        }
    }

    /// Looks for the icon beside the interface. Until it is there, the one of any app shows.
    fn find_icon(&mut self, name: &str, cx: &mut Cx<Msg>) {
        if name.is_empty() || self.icons.contains_key(name) {
            return;
        }
        self.icons.insert(name.to_owned(), Icon::default());
        let name = name.to_owned();
        cx.work(move || {
            let icon = find_icon(&name).unwrap_or_default();
            Msg::Icon(name, icon)
        });
    }
}

/// Doma has drawings of its own for well-known apps. The others come from the icon theme, or from the file that the service names.
pub fn find_icon(name: &str) -> Option<Icon> {
    if !name.starts_with('/') {
        let last = name.rsplit('.').next().unwrap_or(name).to_lowercase();
        if doma_look::icon_names().any(|known| known == last) {
            return Some(Icon::Look(last));
        }
    }
    let places = Places::from_environment(|name| std::env::var_os(name));
    let picture = pictures::read(&places.icon(name, None)?)?;
    Some(Icon::Picture(Arc::new(picture)))
}

fn key(ticket: Ticket) -> String {
    format!("ask-{ticket}")
}

impl App for Ask {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let shown = self.shown.filter(|_| !self.ended);
        shown
            .map(|ticket| view::window(key(ticket)))
            .into_iter()
            .collect()
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        let Some(open) = self.queue.front() else {
            return View::new();
        };
        let icon = self.icons.get(open.icon()).cloned().unwrap_or_default();
        view::question(open, &icon, self.guard.is_ready())
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        // The window says which question it is about, not whatever is on top by now.
        let Some(ticket) = self.shown.filter(|ticket| key(*ticket) == event.window) else {
            return;
        };
        match event.what {
            // It got the keyboard, or came back from behind the lock screen: what is typed now began before that.
            What::Active(true) | What::Shown(true) => {
                return cx.after(LOOK_FIRST, Msg::Looked(self.guard.begin()));
            }
            What::Active(false) | What::Shown(false) | What::Resized { .. } => return,
            // Not a click: the window itself is over.
            What::Close => {
                let said = self.queue.close(ticket);
                return self.answer(ticket, said, cx);
            }
            _ if !self.guard.is_ready() => return self.guard.typed(),
            _ => {}
        }
        let id = event.id.strip_prefix("ask.").unwrap_or_default();
        match event.what {
            What::Cancel => {
                let said = self.queue.close(ticket);
                self.answer(ticket, said, cx);
            }
            What::Activate if event.id == CLOSE => {
                let said = self.queue.close(ticket);
                self.answer(ticket, said, cx);
            }
            What::Activate => {
                let said = self.queue.click(ticket, id);
                self.answer(ticket, said, cx);
            }
            What::Change(Value::Bool(on)) => {
                let Some(open) = self.queue.front_mut(ticket) else {
                    return;
                };
                let ticks = [Tick::Change, Tick::UntilClosed, Tick::Again];
                if let Some(tick) = ticks
                    .into_iter()
                    .find(|tick| view::tick_id(*tick) == event.id)
                {
                    open.tick(tick, on);
                } else if let Some((row, choice)) = id.split_once('.').filter(|_| on) {
                    match choice.parse() {
                        Ok(at) if row == "reach" => open.choose(at),
                        _ => open.level(row, choice),
                    }
                }
            }
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::News(News::Asked(ticket, asked, answer)) => {
                self.asked += 1;
                // Too many wait already, or it is none for here: dropping the answer says no.
                if self.queue.ask(ticket, asked) {
                    self.answers.insert(ticket, answer);
                    self.show_next(cx);
                }
                if let Some(name) = self.queue.front().map(|open| open.icon().to_owned()) {
                    self.find_icon(&name, cx);
                }
            }
            Msg::News(News::Gone(ticket)) => {
                self.queue.forget(ticket);
                self.answers.remove(&ticket);
                self.show_next(cx);
            }
            Msg::News(News::AppGone(app)) => {
                for (ticket, said) in self.queue.forget_app(&app) {
                    if let Some(answer) = self.answers.remove(&ticket) {
                        let _ = answer.send(said);
                    }
                }
                self.show_next(cx);
            }
            Msg::News(News::Closed(why)) => {
                tracing::error!("Nobody can ask here: {why}");
                self.ended = true;
                cx.quit();
            }
            Msg::Looked(wait) => {
                if let Some(again) = self.guard.over(wait) {
                    cx.after(AFTER_KEYS, Msg::Looked(again));
                }
            }
            Msg::TooLong(ticket) => {
                let said = self.queue.close(ticket);
                self.answer(ticket, said, cx);
            }
            Msg::Icon(name, icon) => {
                self.icons.insert(name, icon);
            }
            Msg::Idle(asked) => {
                if asked == self.asked && self.queue.is_empty() {
                    cx.quit();
                }
            }
        }
    }

    fn stays_without_windows(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;
