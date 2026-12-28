//! Draws the model with Doma's toolkit, and passes on what the owner does.

mod pages;
mod parts;

use crate::engine::{Engine, Secret, Trouble, TroubleKind};
use crate::ids;
use crate::model::{Act, Answer, Load, Model, News, Page, Question, Saved, Source};
use crate::networks::Networks;
use crate::run::{ForWindow, Runner};
use crate::words;
use doma_platform::awake;
use doma_toolkit::*;
use parts::Tables;
use std::sync::Arc;

pub const APP: AppInfo = AppInfo {
    id: "installer",
    name: "Installer",
};

/// Every page of the wizard, without the frame.
const SIZE: [f32; 2] = [560.0, 450.0];

/// The one window, and the question over it.
const MAIN: &str = "main";
const ASK: &str = "question";

pub struct Installer {
    model: Model,
    runner: Runner,
    network: Networks,
    /// Where the keyboard is in the list of apps.
    app: Selection,
    /// The pointer is over the list of networks.
    over_networks: bool,
    tables: Tables,
    closed: bool,
}

impl Installer {
    pub fn new(
        engine: Arc<dyn Engine>,
        network: Networks,
        start: Start,
        cx: &mut Cx<News>,
    ) -> Installer {
        let finding = network.clone();
        cx.listen(move |sender| async move {
            let Some(network) = finding.get().await else {
                sender.send(News::Network(Box::default()));
                return;
            };
            let mut state = network.state();
            loop {
                let now = state.borrow_and_update().clone();
                sender.send(News::Network(Box::new(now)));
                if state.changed().await.is_err() {
                    return;
                }
            }
        });
        let sender = cx.sender();
        let runner = Runner::new(engine, move |news| sender.send(news));
        let (going_on, why) = (runner.going_on(), "Doma is being installed.");
        cx.listen(move |_| awake::while_going_on(going_on, "Doma Installer", why));
        let (model, work) = Model::start(start.saved.as_ref());
        let mut installer = Installer {
            model,
            runner,
            network,
            app: Selection::none(),
            over_networks: false,
            tables: Tables::default(),
            closed: false,
        };
        // Not where it was the last time. That may have been Cancel, and `Return` would close the window again.
        cx.focus(MAIN, pages::first_field(&installer.model));
        installer.hand_out(work, cx);
        installer
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    fn act(&mut self, act: Act, cx: &mut Cx<News>) {
        let page = self.model.page();
        let asked = self.model.question().is_some();
        let work = self.model.act(act);
        self.hand_out(work, cx);
        if self.model.page() != page {
            cx.focus(MAIN, pages::first_field(&self.model));
        } else if self.model.question().is_some() && !asked {
            // The careful answer has the keyboard first.
            cx.focus(ASK, ids::QUESTION_NO);
        }
    }

    fn hand_out(&mut self, work: Vec<crate::model::Do>, cx: &mut Cx<News>) {
        let rest = self
            .runner
            .take(work, &mut |job| cx.work_with(move |_| job()));
        for rest in rest {
            match rest {
                ForWindow::Join(ticket, id, password) => {
                    let network = self.network.clone();
                    cx.spawn(async move {
                        let joined = match network.get().await {
                            Some(network) => {
                                network
                                    .join(&id, password.as_ref().map(Secret::expose))
                                    .await
                            }
                            None => Err(no_service()),
                        };
                        News::Answer(ticket, Box::new(Answer::Joined(joined.map_err(trouble))))
                    });
                }
                ForWindow::LookForNetworks(ticket) => {
                    let network = self.network.clone();
                    cx.spawn(async move {
                        let looked = match network.get().await {
                            Some(network) => network.scan().await,
                            None => Err(no_service()),
                        };
                        News::Answer(ticket, Box::new(Answer::Looked(looked.map_err(trouble))))
                    });
                }
                ForWindow::Copy(text) => cx.copy(text),
                ForWindow::Close => {
                    self.closed = true;
                    cx.quit();
                }
            }
        }
    }
}

impl App for Installer {
    type Msg = News;

    fn windows(&self) -> Vec<WindowSpec> {
        if self.closed {
            return Vec::new();
        }
        let mut windows = vec![WindowSpec {
            resizable: false,
            ..WindowSpec::new(MAIN, words::TITLE, SIZE[0], SIZE[1])
        }];
        if let Some(question) = self.model.question() {
            let title = match question {
                Question::Erase(_) => "Erase this disk?",
                Question::Stop => "Stop the installation?",
            };
            windows.push(WindowSpec::alert(ASK, title, MAIN));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        if window == ASK {
            return self
                .model
                .question()
                .map_or_else(View::new, |question| pages::question(&self.model, question));
        }
        pages::wizard_page(&self.model, &self.app, &self.tables, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<News>) {
        if let What::Columns(columns) = event.what {
            self.tables.set(&event.id, columns);
            return;
        }
        if self.in_the_apps(&event, cx) {
            return;
        }
        if event.id == ids::NETWORK_LIST {
            match event.what {
                What::Hover(over) => {
                    self.over_networks = over;
                    self.model.pointer_in_networks(over);
                }
                What::Leave => self.model.keyboard_in_networks(false),
                // The arrow keys. A click has the pointer there already.
                What::Select(_) if !self.over_networks => self.model.keyboard_in_networks(true),
                _ => {}
            }
        }
        if let Some(act) = act_of(&self.model, &event) {
            self.act(act, cx);
        }
    }

    fn message(&mut self, news: News, cx: &mut Cx<News>) {
        self.runner.heard(&news);
        let before = pages::refused(&self.model);
        let work = self.model.hear(news);
        self.hand_out(work, cx);
        // To type it again, wherever the button that tried it was.
        if let (None, Some(field)) = (before, pages::refused(&self.model)) {
            cx.focus(MAIN, field);
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        match list {
            ids::COMPUTER_APPS => self
                .model
                .offered_apps()
                .iter()
                .position(|app| app.title == name || app.name == name),
            ids::REPOSITORY_VERSIONS => self
                .model
                .versions
                .ready()?
                .iter()
                .position(|v| v.message == name || v.id == name),
            ids::NETWORK_LIST => self
                .model
                .wifi_networks()
                .iter()
                .position(|network| network.name == name || network.id == name),
            ids::DISK_LIST => self
                .model
                .disks
                .ready()?
                .iter()
                .position(|disk| disk.model == name || disk.id == name),
            _ => None,
        }
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value::<Saved>(self.model.save()).unwrap_or_default()
    }
}

impl Installer {
    /// The list of apps to untick. It has one place for the keyboard, the arrow keys go through it, and `Space` ticks.
    fn in_the_apps(&mut self, event: &Event, cx: &mut Cx<News>) -> bool {
        if self.model.page() != Page::Computer || self.model.known.is_some() {
            return false;
        }
        match (event.id.as_str(), &event.what) {
            (ids::COMPUTER_APPS, What::Select(row)) => self.app = row.clone(),
            ("", What::Key(press)) if event.window == MAIN && press.is(Key::Char(' ')) => {
                let row = self.app.lead.or(self.app.single());
                let Some(app) = row.and_then(|row| self.model.offered_apps().get(row)) else {
                    return false;
                };
                let act = Act::App {
                    name: app.name.clone(),
                    wanted: !self.model.has_app(&app.name),
                };
                self.act(act, cx);
            }
            (id, What::Change(Value::Bool(_))) => {
                // A click on one ticks it, and the arrow keys go on from there.
                let mut apps = self.model.offered_apps().iter();
                if let Some(row) = apps.position(|app| ids::app(&app.name) == id) {
                    self.app = Selection::one(row);
                }
                return false;
            }
            _ => return false,
        }
        true
    }
}

fn no_service() -> doma_platform::Error {
    doma_platform::Error::Unavailable("The network service isn't running.".into())
}

fn trouble(error: doma_platform::Error) -> Trouble {
    let kind = match error {
        doma_platform::Error::WrongPassword(_) => TroubleKind::WrongSecret,
        doma_platform::Error::NotFound(_) => TroubleKind::Gone,
        _ => TroubleKind::Network,
    };
    Trouble::new(kind, error.to_string(), "")
}

/// What the owner meant by using this control.
fn act_of(model: &Model, event: &Event) -> Option<Act> {
    let id = event.id.as_str();
    if event.window == ASK {
        return match (id, &event.what) {
            (ids::QUESTION_YES, What::Activate) => Some(Act::Yes),
            (ids::QUESTION_NO, What::Activate) | (_, What::Cancel | What::Close) => Some(Act::No),
            _ => None,
        };
    }
    match &event.what {
        What::Close => Some(Act::Cancel),
        What::Change(Value::Text(typed)) => {
            let secret = || Secret::new(typed.clone());
            Some(match id {
                ids::NETWORK_PASSWORD => Act::NetworkPassword(secret()),
                ids::REPOSITORY_ADDRESS => Act::Address(typed.clone()),
                ids::COMPUTER_NAME => Act::ComputerName(typed.clone()),
                ids::ACCOUNT_FULL_NAME => Act::FullName(typed.clone()),
                ids::ACCOUNT_LOGIN => Act::Login(typed.clone()),
                ids::ACCOUNT_PASSWORD => Act::Password(secret()),
                ids::ACCOUNT_REPEAT => Act::PasswordAgain(secret()),
                ids::FILES_PASSPHRASE => Act::FilesPassphrase(secret()),
                ids::SECRETS_KEY => Act::RecoveryKey(secret()),
                ids::CONFIRM_PASSPHRASE => Act::Passphrase(secret()),
                ids::CONFIRM_REPEAT => Act::PassphraseAgain(secret()),
                _ => return None,
            })
        }
        What::Select(rows) => {
            let row = rows.lead.or(rows.single())?;
            match id {
                ids::NETWORK_LIST => {
                    Some(Act::PickNetwork(model.wifi_networks().get(row)?.id.clone()))
                }
                ids::REPOSITORY_VERSIONS => Some(Act::PickVersion(
                    model.versions.ready()?.get(row)?.id.clone(),
                )),
                ids::DISK_LIST => Some(Act::PickDisk(model.disks.ready()?.get(row)?.id.clone())),
                _ => None,
            }
        }
        What::Open(_) if id == ids::NETWORK_LIST => Some(Act::Join),
        What::Open(_) if matches!(id, ids::DISK_LIST | ids::REPOSITORY_VERSIONS) => Some(Act::Next),
        What::Open(_) if id == ids::COMPUTER_APPS && model.known.is_none() => Some(Act::Next),
        What::Activate | What::Change(Value::Bool(_)) => Some(match id {
            ids::NEXT => Act::Next,
            ids::BACK => Act::Back,
            ids::CANCEL => Act::Cancel,
            ids::NOTICE_SHOW => Act::Go(model.notice()?.about?),
            ids::SOURCE_DRIVE => Act::Source(Source::Drive),
            ids::SOURCE_REPOSITORY => Act::Source(Source::Repository),
            ids::SOURCE_AGAIN => Act::ReadDrive,
            ids::NETWORK_SHOW => Act::ShowNetworks,
            ids::NETWORK_JOIN => Act::Join,
            ids::NETWORK_LOOK => Act::LookForNetworks,
            ids::REPOSITORY_COPY_KEY => Act::CopyKey,
            ids::REPOSITORY_CONNECT => Act::Connect,
            ids::COMPUTER_NEW => Act::PickComputer(None),
            ids::HARDWARE_AGAIN => Act::CheckHardware,
            ids::DRIVE_AGAIN => Act::Verify,
            ids::FILES_OPEN => Act::OpenFiles,
            ids::FILES_LEAVE_OUT => Act::LeaveFilesOut(!model.files_left_out),
            ids::SECRETS_OPEN => Act::OpenSecrets,
            ids::REPOSITORY_PUSH => Act::Push(!model.pushes()),
            ids::DISK_AGAIN => Act::LookForDisks,
            ids::CONFIRM_ENCRYPT => Act::Encrypt(!model.encrypted()),
            ids::CONFIRM_INSTALL => Act::Install,
            ids::DETAILS_SHOW => Act::ShowDetails(!model.details),
            ids::DETAILS_COPY => Act::CopyDetails,
            ids::RETRY => Act::Retry,
            ids::OTHER_DISK => Act::OtherDisk,
            ids::RESTART => Act::Restart,
            _ => {
                if let Some(name) = id.strip_prefix(&ids::computer("")) {
                    Act::PickComputer(Some(name.into()))
                } else {
                    let name = id.strip_prefix(&ids::app(""))?;
                    Act::App {
                        name: name.into(),
                        wanted: !model.has_app(name),
                    }
                }
            }
        }),
        _ => None,
    }
}

/// Words about something that is being fetched, and what a test reads.
fn state_of<T>(load: &Load<T>) -> &'static str {
    match load {
        Load::Idle => "",
        Load::Waiting(..) => "waiting",
        Load::Ready(_) => "ready",
        Load::Failed(_) => "failed",
    }
}
