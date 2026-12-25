//! Share as an app: windows, and what a click means to the model.

use crate::ask::Passphrase;
use crate::link::{Back, Link};
use crate::model::{Act, Dialog, Effect, Form, Mode, Row, Share};
use crate::ui;
use crate::view::{self, ids, short_id};
use doma_toolkit::*;
use serde_json::Value as Json;

pub const APP: AppInfo = AppInfo {
    id: "share",
    name: "Share",
};

const MAIN: &str = "share";
const QUESTION: &str = "question";

pub struct ShareApp {
    share: Share,
    link: Link<Back>,
    /// The row the keyboard is at.
    at: Option<usize>,
}

impl ShareApp {
    /// Opens the window at once. Everything it shows comes later.
    pub fn start(start: Start, cx: &mut Cx<Back>) -> ShareApp {
        let link = Link::to_the_bus(APP.id, cx, |back| back);
        ShareApp::with(link, start, cx)
    }

    pub fn with(link: Link<Back>, start: Start, cx: &mut Cx<Back>) -> ShareApp {
        let saved = start.saved.is_some().then(|| start.saved_as());
        let mut app = ShareApp {
            share: Share::new(saved),
            link,
            at: None,
        };
        app.carry(cx);
        app
    }

    /// Does what the model left to do.
    fn carry(&mut self, cx: &mut Cx<Back>) {
        self.link.send(self.share.take_asks(), cx);
        for effect in self.share.take_effects() {
            match effect {
                Effect::Copy(link) => cx.copy(link),
            }
        }
        if self.at.is_some_and(|at| at >= self.share.rows().len()) {
            self.at = None;
        }
    }

    /// What using a row does: the same as its button.
    fn open(&self, row: usize) -> Option<Act> {
        match self.share.rows().get(row)? {
            Row::Folder { path, .. } => Some(Act::Unfold(path.clone())),
            Row::Warning(caution) if caution.can_be_left_out => {
                let path = caution.path.clone()?;
                Some(match caution.left_out {
                    true => Act::PutBack(path),
                    false => Act::LeaveOut(path),
                })
            }
            _ => None,
        }
    }

    fn act_for(&self, event: &Event) -> Option<Act> {
        let id = event.id.as_str();
        if let Some(Dialog::Choosing(chooser)) = self.share.dialog()
            && event.window == QUESTION
        {
            return ui::chooser_event(chooser, id, &event.what).map(Act::Chooser);
        }
        match &event.what {
            // A radio button tells only that it is on now.
            What::Activate | What::Change(Value::Bool(_)) => {}
            What::Open(row) if id == ids::LIST => return self.open(*row),
            What::Change(Value::Text(text)) if id == ids::PASSPHRASE => {
                return Some(Act::Passphrase(Passphrase::new(text.as_str())));
            }
            What::Change(Value::Text(text)) if id == ids::REPEAT => {
                return Some(Act::Repeat(Passphrase::new(text.as_str())));
            }
            What::Close if event.window == QUESTION => return Some(Act::CloseDialog),
            _ => return None,
        }
        if let Some(form) = id.strip_prefix(ids::FORM) {
            return Form::ALL
                .into_iter()
                .find(|f| f.id() == form)
                .map(Act::Form);
        }
        if let Some(mode) = id.strip_prefix(ids::MODE) {
            return Mode::ALL
                .into_iter()
                .find(|m| m.id() == mode)
                .map(Act::Mode);
        }
        if let Some(short) = id.strip_prefix(ids::LEAVE_OUT) {
            let rows = self.share.rows();
            let at = rows.iter().position(|row| {
                matches!(row, Row::Warning(c) if c.path.as_deref().is_some_and(|p| short_id(p, rows) == short))
            });
            return self.open(at?);
        }
        if let Some(folder) = id.strip_prefix(ids::UNFOLD) {
            return Some(Act::Unfold(folder.into()));
        }
        if let Some(drive) = id.strip_prefix(ids::DRIVE) {
            return Some(Act::Drive(drive.into()));
        }
        if let Some(path) = id.strip_prefix(ids::REMOVE) {
            return Some(Act::RemoveFile(path.into()));
        }
        Some(match id {
            ids::PUBLISH => Act::Publish,
            ids::COPY_LINK => Act::CopyLink,
            ids::CHOOSE_REPOSITORY => Act::ChooseRepository,
            ids::SAVE => Act::Save,
            ids::STOP => Act::Stop,
            ids::SHOW => Act::ShowResult,
            ids::TRY_AGAIN => Act::TryAgain,
            ids::OTHER_FILES => Act::OtherFiles,
            ids::AS_FILE => Act::AsFolder(false),
            ids::AS_FOLDER => Act::AsFolder(true),
            ids::SAVE_HERE => Act::SaveHere,
            ids::ELSEWHERE => Act::SaveElsewhere,
            ids::A_FILE => Act::ToFile,
            ids::A_DRIVE => Act::ToDrive,
            ids::LOOK_AGAIN => Act::LookForDrives,
            ids::NEXT => Act::ChooseDrive,
            ids::ERASE => Act::Erase,
            ids::ADD => Act::AddFiles,
            ids::ENCRYPT => match self.share.dialog() {
                Some(Dialog::OtherFiles(files)) => Act::Encrypt(!files.encrypt),
                _ => return None,
            },
            ids::DONE => Act::ExtrasDone,
            ids::CANCEL => Act::CloseDialog,
            _ => return None,
        })
    }
}

impl App for ShareApp {
    type Msg = Back;

    fn windows(&self) -> Vec<WindowSpec> {
        let look = Look::built_in();
        let main = WindowSpec::framed(MAIN, "Share", look.size.open.share).min_size(560.0, 420.0);
        let mut windows = vec![main];
        if let Some(dialog) = self.share.dialog() {
            let (title, width) = view::dialog_window(dialog, look);
            let mut window = WindowSpec::dialog(QUESTION, title, MAIN, width);
            if matches!(dialog, Dialog::Choosing(_)) {
                window.size = Extent::Fixed(ui::CHOOSER.0, ui::CHOOSER.1);
                window.resizable = true;
                window.min_size = (300.0, 220.0);
            }
            windows.push(window);
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match self.share.dialog() {
            Some(dialog) if window == QUESTION => view::dialog_view(&self.share, dialog, cx),
            _ => view::main_view(&self.share, self.at, cx),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Back>) {
        match (&event.what, event.id.as_str()) {
            // What is on its way goes on in the service, and is there again next time.
            (What::Close, _) if event.window == MAIN => return cx.quit(),
            (What::Select(selection), ids::LIST) => {
                self.at = selection.lead;
                return;
            }
            _ => {}
        }
        if let Some(act) = self.act_for(&event) {
            self.share.act(act);
            self.carry(cx);
        }
    }

    fn message(&mut self, message: Back, cx: &mut Cx<Back>) {
        match message {
            Back::Answer(ticket, reply) => self.share.answer(ticket, reply),
            Back::News(news) => self.share.news(news),
            // There is one window, and it is open.
            Back::Called(_) => cx.raise(MAIN),
            back => self.link.heard(back, cx),
        }
        self.carry(cx);
    }

    fn row_of(&self, _window: &str, list: &str, name: &str) -> Option<usize> {
        if let Some(Dialog::Choosing(chooser)) = self.share.dialog()
            && list == ui::choose::LIST
        {
            let entries = chooser.entries();
            return entries.ready()?.iter().position(|e| e.name == name);
        }
        self.share.rows().iter().position(|row| match row {
            Row::Setting(setting) => setting.name == name,
            Row::Folder { name: n, .. } | Row::File { name: n, .. } => n == name,
            Row::Warning(caution) => caution.title == name,
            Row::Gone { path } => path == name,
            Row::Missing { text } => text == name,
        })
    }

    fn save(&self) -> Json {
        serde_json::to_value(self.share.save()).unwrap_or_default()
    }
}
