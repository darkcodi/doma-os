//! Bluetooth, connected to the radio.

use std::sync::Arc;

use doma_platform::bluetooth::{self as platform, BluetoothState, Question};
use doma_toolkit::{Event, View, ViewCx};
use serde_json::Value;
use tokio::sync::oneshot;

use super::bluetooth::{self, Ask, Bluetooth, LOOK_FOR, Seen};
use super::system::System;
use super::{Failure, Ticket, view};
use crate::desk::Desk;
use crate::page::{Cx, Page, Watch, Wish};
use crate::service::Fault;

pub enum Msg {
    /// Bluetooth can be asked from now on.
    Ready(Result<Arc<dyn platform::Bluetooth>, Fault>),
    Seen(BluetoothState),
    Done(Ticket, Result<(), Failure>),
    Enough(Ticket),
    /// An answer has arrived. The state shows what comes of it.
    Answered,
}

pub struct BluetoothPage {
    pub model: Bluetooth,
    system: Arc<dyn System>,
    bluetooth: Option<Arc<dyn platform::Bluetooth>>,
    starting: bool,
    visible: bool,
    watch: Option<Watch>,
    /// The question that the page has seen already.
    question: Option<Question>,
    // A page that goes out of sight can't ask for anything any more, but what it has started has to stop. So each of these
    // stops something when it is dropped.
    looking: Option<oneshot::Sender<()>>,
    pairing: Option<oneshot::Sender<()>>,
}

impl BluetoothPage {
    pub fn new(system: Arc<dyn System>) -> BluetoothPage {
        BluetoothPage {
            // Nothing says how long ago a day was before `show` has said what today is.
            model: Bluetooth::new(bluetooth::Saved::default(), jiff::civil::Date::default()),
            system,
            bluetooth: None,
            starting: false,
            visible: false,
            watch: None,
            question: None,
            looking: None,
            pairing: None,
        }
    }

    /// Does something on the page, such as `page.act(cx, Bluetooth::toggle)`.
    pub fn act(&mut self, cx: &mut Cx<Msg>, run: impl FnOnce(&mut Bluetooth) -> Vec<Ask>) {
        for ask in run(&mut self.model) {
            self.carry_out(ask, cx);
        }
    }

    /// **Try again** after the service was gone.
    pub fn again(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.model.again();
        self.bluetooth = None;
        self.model.open(desk.now().date());
        self.follow(cx);
    }

    fn carry_out(&mut self, ask: Ask, cx: &mut Cx<Msg>) {
        let Some(bluetooth) = self.bluetooth.clone() else {
            return;
        };
        let done = |ticket: Ticket, result: doma_platform::Result<()>| {
            Msg::Done(
                ticket,
                result.map_err(|error| Failure::Said(error.to_string())),
            )
        };
        match ask {
            Ask::Switch { ticket, on } => {
                cx.ask(async move { done(ticket, bluetooth.set_on(on).await) });
            }
            Ask::Connect { ticket, address } => {
                cx.ask(async move { done(ticket, bluetooth.connect(&address).await) });
            }
            Ask::Disconnect { ticket, address } => {
                cx.ask(async move { done(ticket, bluetooth.disconnect(&address).await) });
            }
            Ask::Forget { ticket, address } => {
                cx.ask(async move { done(ticket, bluetooth.forget(&address).await) });
            }
            Ask::Look(ticket) => {
                let (looking, over) = oneshot::channel::<()>();
                self.looking = Some(looking);
                let tell = cx.sender();
                cx.wish(Wish::Watch(Box::pin(async move {
                    let result = bluetooth.look().await;
                    let looks = result.is_ok();
                    tell.send(done(ticket, result));
                    if looks {
                        // Nobody ever sends anything. The error says that the other end is gone.
                        let _ = over.await;
                        let _ = bluetooth.rest().await;
                    }
                })));
            }
            Ask::Rest => self.looking = None,
            Ask::Pair { ticket, address } => {
                let (pairing, over) = oneshot::channel::<()>();
                self.pairing = Some(pairing);
                cx.ask(async move {
                    let mut pair = bluetooth.pair(&address);
                    let result = tokio::select! {
                        biased;
                        result = &mut pair => result,
                        _ = over => {
                            bluetooth.give_up().await;
                            pair.await
                        }
                    };
                    done(ticket, result)
                });
            }
            Ask::GiveUp => self.pairing = None,
            Ask::Answer(answer) => cx.ask(async move {
                // If the device has gone meanwhile, pairing fails and says so.
                let _ = bluetooth.answer(answer).await;
                Msg::Answered
            }),
            Ask::Enough(ticket) => cx.after(LOOK_FOR, Msg::Enough(ticket)),
        }
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        let Some(bluetooth) = &self.bluetooth else {
            if !std::mem::replace(&mut self.starting, true) {
                let bluetooth = self.system.bluetooth();
                cx.ask(async move { Msg::Ready(bluetooth.await) });
            }
            return;
        };
        let mut state = bluetooth.state();
        let now = state.borrow_and_update().clone();
        self.watch = Some(cx.watch(|tell| async move {
            while state.changed().await.is_ok() {
                let now = state.borrow_and_update().clone();
                tell.send(Msg::Seen(now));
            }
        }));
        self.take(now, cx);
    }

    fn take(&mut self, state: BluetoothState, cx: &mut Cx<Msg>) {
        if !state.available {
            self.question = None;
            self.model.gone(
                "Bluetooth isn't available. Either this computer has none, or its service isn't running.".into(),
            );
            return;
        }
        let seen = Seen {
            radio: state.radio,
            devices: state.devices,
        };
        self.act(cx, |bluetooth| bluetooth.seen(seen));
        if self.question != state.question {
            self.question = state.question;
            if let Some(Question { address, ask }) = self.question.clone() {
                self.act(cx, |bluetooth| bluetooth.question(&address, ask));
            }
        }
    }
}

impl Page for BluetoothPage {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "bluetooth"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.visible = true;
        self.model.open(desk.now().date());
        self.follow(cx);
    }

    fn hide(&mut self) {
        self.visible = false;
        self.watch = None;
        self.question = None;
        self.model.leave();
        self.looking = None;
        self.pairing = None;
        self.bluetooth = None;
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Ready(ready) => {
                self.starting = false;
                match ready {
                    Ok(_) if !self.visible => {}
                    Ok(bluetooth) => {
                        self.bluetooth = Some(bluetooth);
                        self.follow(cx);
                    }
                    Err(fault) => self.model.gone(fault.text),
                }
            }
            Msg::Seen(state) => self.take(state, cx),
            Msg::Done(ticket, result) => self.act(cx, |model| model.done(ticket, result)),
            Msg::Enough(ticket) => self.act(cx, |model| model.enough(ticket)),
            Msg::Answered => {}
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        ["on", "devices", "add"]
            .contains(&place)
            .then(|| format!("settings.bluetooth.{place}"))
    }

    fn view(&self, _: &Desk, cx: &ViewCx) -> View {
        view::bluetooth::view(self, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::bluetooth::event(self, event, desk, cx);
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        view::bluetooth::row_of(self, list, name)
    }

    fn save(&self) -> Value {
        serde_json::to_value(self.model.save()).unwrap_or_default()
    }

    fn restore(&mut self, saved: &Value) {
        if let Ok(saved) = serde_json::from_value(saved.clone()) {
            self.model = Bluetooth::new(saved, jiff::civil::Date::default());
        }
    }
}
