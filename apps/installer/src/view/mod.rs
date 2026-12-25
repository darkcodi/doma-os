//! Draws the model with Doma's toolkit, and passes on what the owner does.

mod pages;
mod parts;

use crate::engine::{Engine, Secret, Trouble, TroubleKind};
use crate::ids;
use crate::model::{Act, Answer, Load, Mark, Model, News, Outline, Question, Saved, Source};
use crate::run::{ForWindow, Runner};
use crate::words;
use doma_platform::network::Network;
use doma_toolkit::*;
use std::sync::Arc;

pub const APP: AppInfo = AppInfo {
    id: "installer",
    name: "Installer",
};

/// The one window, and the question over it.
const MAIN: &str = "main";
const ASK: &str = "question";

pub struct Installer {
    model: Model,
    runner: Runner,
    network: Arc<dyn Network>,
    closed: bool,
}

impl Installer {
    pub fn new(
        engine: Arc<dyn Engine>,
        network: Arc<dyn Network>,
        start: Start,
        cx: &mut Cx<News>,
    ) -> Installer {
        let mut state = network.state();
        cx.listen(move |sender| async move {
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
        let (model, work) = Model::start(start.saved.as_ref());
        let mut installer = Installer {
            model,
            runner,
            network,
            closed: false,
        };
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
            if let Some(first) = pages::first_field(&self.model) {
                cx.focus(MAIN, first);
            }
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
                        let joined = network
                            .join(&id, password.as_ref().map(Secret::expose))
                            .await;
                        News::Answer(ticket, Box::new(Answer::Joined(joined.map_err(trouble))))
                    });
                }
                ForWindow::LookForNetworks(ticket) => {
                    let network = self.network.clone();
                    cx.spawn(async move {
                        let looked = network.scan().await;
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

    fn outline(&self, look: &Look) -> View {
        let lines = self.model.outline();
        let before: Vec<View> = lines
            .iter()
            .filter(|line| !line.writes)
            .map(|line| self.step(line, look))
            .collect();
        let writing: Vec<View> = lines
            .iter()
            .filter(|line| line.writes)
            .map(|line| self.step(line, look))
            .collect();
        let files = &look.size.files;
        // The same edge as in Files: solid ground above, and below it nothing stays as it was.
        let ledge = column([
            parts::fill(Paint::Kept).height(files.kept_line),
            row([text("Erases the disk")
                .small()
                .surface(Part::LedgeLabel)
                .paddings(0.0, 4.0, 0.0, 4.0)])
            .paddings(0.0, 4.0, 0.0, files.icon_gap)
            .height(files.ledge)
            .surface(Part::Ledge),
        ])
        .rigid();
        column([
            column(before)
                .paddings(4.0, 0.0, 6.0, 0.0)
                .surface(Part::Kept),
            ledge,
            column(writing)
                .paddings(4.0, 0.0, 6.0, 0.0)
                .surface(Part::Temporary)
                .grow(),
        ])
        .id(ids::STEPS)
        .role(Kit::List)
        .name("Steps")
        .surface(Part::Sunk)
        .width(OUTLINE)
    }

    fn step(&self, line: &Outline, look: &Look) -> View {
        let mark = match line.mark {
            Mark::Done => glyph("check").ink(Paint::Yes),
            Mark::Trouble => glyph("close").ink(Paint::No),
            Mark::Busy(Some(percent)) => text(format!("{percent}%")).small().soft(),
            Mark::Busy(None) => glyph("clock").soft(),
            Mark::Ahead => View::new(),
        };
        let number = line
            .number
            .map(|number| number.to_string())
            .unwrap_or_default();
        let step = row([
            text(number).soft().text_right().width(10.0).rigid(),
            text(line.title).when(line.current, View::strong).grow(),
            mark.rigid(),
        ])
        .gap(7.0)
        .paddings(
            0.0,
            look.size.list.item_padding,
            0.0,
            look.size.list.item_padding,
        )
        .height(look.size.settings.page_row)
        .surface(Part::Row)
        .id(ids::step(line.key))
        .role(Kit::ListItem)
        .name(line.title)
        .value(line.mark.value())
        .selected(line.current);
        // The one that is open needs no click, and one that can't be reached yet takes none.
        match line.page {
            Some(_) if !line.current => step.clickable(),
            _ if line.current => step,
            _ => step.soft(),
        }
    }

    fn foot(&self) -> View {
        let model = &self.model;
        let peg = if model.has_written() {
            Part::PegTemporary
        } else {
            Part::PegKept
        };
        let mut parts = vec![
            View::new().surface(peg).size(9.0, 9.0).rigid(),
            label(ids::STATUS, model.status())
                .value(if model.has_written() {
                    "changed"
                } else {
                    "untouched"
                })
                .grow(),
        ];
        parts.extend(pages::buttons(model));
        row(parts)
            .gap(9.0)
            .paddings(10.0, 12.0, 12.0, 12.0)
            .surface(Part::Section)
    }
}

/// Wide enough for the longest step.
const OUTLINE: f32 = 176.0;

impl App for Installer {
    type Msg = News;

    fn windows(&self) -> Vec<WindowSpec> {
        if self.closed {
            return Vec::new();
        }
        let mut windows =
            vec![WindowSpec::framed(MAIN, words::TITLE, [700.0, 500.0]).min_size(620.0, 460.0)];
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
        let look = cx.look();
        if window == ASK {
            return self
                .model
                .question()
                .map_or_else(View::new, |question| pages::question(question));
        }
        let margin = look.size.settings.pages_margin;
        let [above, side] = look.size.settings.padding;
        let page = column([
            pages::notice(&self.model).unwrap_or_default(),
            pages::page(&self.model, cx),
        ])
        .gap(look.size.settings.gap)
        .paddings(above, side, above, side)
        .grow();
        column([
            row([
                column([self.outline(look).grow()])
                    .paddings(margin, 0.0, margin, margin)
                    .rigid(),
                page,
            ])
            .align(Align::Stretch)
            .grow(),
            self.foot(),
        ])
    }

    fn event(&mut self, event: Event, cx: &mut Cx<News>) {
        if let Some(act) = act_of(&self.model, &event) {
            self.act(act, cx);
        }
    }

    fn message(&mut self, news: News, cx: &mut Cx<News>) {
        self.runner.heard(&news);
        let work = self.model.hear(news);
        self.hand_out(work, cx);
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
        What::Open(row) if id == ids::COMPUTER_APPS => {
            let app = model.offered_apps().get(*row)?;
            Some(Act::App {
                name: app.name.clone(),
                wanted: !model.has_app(&app.name),
            })
        }
        What::Activate | What::Change(Value::Bool(_)) => Some(match id {
            ids::NEXT => Act::Next,
            ids::BACK => Act::Back,
            ids::CANCEL => Act::Cancel,
            ids::NOTICE_SHOW => Act::Go(model.notice()?.about?),
            ids::SOURCE_DRIVE => Act::Source(Source::Drive),
            ids::SOURCE_REPOSITORY => Act::Source(Source::Repository),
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
            ids::SECRETS_PUSH => Act::Push(!model.pushes()),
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
                } else if let Some(name) = id.strip_prefix(&ids::app("")) {
                    Act::App {
                        name: name.into(),
                        wanted: !model.has_app(name),
                    }
                } else {
                    let key = id.strip_prefix(&ids::step(""))?;
                    Act::Go(
                        model
                            .outline()
                            .into_iter()
                            .find(|line| line.key == key)?
                            .page?,
                    )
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
