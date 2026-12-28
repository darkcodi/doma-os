//! Users and Passwords: who sits here, as the sign-in and the lock screen show them, and their password.
//!
//! The name and the picture are settings of the profile. The password is none, and nothing about it leaves this program but
//! through the pipes of [`doma_lock::change`].
//!
//! A photo of your own is a file of the profile and no setting, see [`doma_profile::PHOTO`]. So this page looks for it itself.

pub mod password;
pub mod photo;

use super::scope::Scope;
use crate::chooser::{Chooser, Listed, Wanted};
use crate::desk::{Desk, Reach};
use crate::folders::Folders;
use crate::page::{Cx, Latest, Page};
use crate::service::{Fault, FaultKind};
use crate::view;
use doma_lock::change::{Outcome, Programs, Step, Ways, change};
use doma_lock::face::Face;
use doma_lock::person::Person;
use doma_lock::secret::Secret;
use doma_look::Picture;
use doma_profile::{Change, PHOTO_SIDE, PICTURE_KEY, Portrait};
use doma_toolkit::{Event, Key, View, ViewCx, WindowSpec};
use password::{Password, Start};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tempfile::TempPath;

/// The windows of this page.
pub const PASSWORD: &str = "users.password";
pub const PICTURE: &str = "users.picture";
/// Where a file is chosen for a photo.
pub const FILE: &str = "users.file";

pub const NAME: &str = "settings.users.name";
pub const CHANGE_PICTURE: &str = "settings.users.picture";
pub const CHANGE_PASSWORD: &str = "settings.users.password";

const ACCOUNT_KEY: &str = "account.name";
const NAME_KEY: &str = "account.full-name";

/// What changes a password on this computer, or why nothing can.
pub type FindWays = Arc<dyn Fn() -> Result<Box<dyn Ways>, String> + Send + Sync>;

/// The programs of this computer, found once somebody needs them.
pub fn programs() -> FindWays {
    Arc::new(|| {
        let own =
            doma_beside::program().map_err(|e| format!("Doma can't find its own folder: {e}."))?;
        Ok(Box::new(Programs::here(&own)?))
    })
}

pub enum Msg {
    /// The change with this number goes on.
    Step(u64, Step),
    Ended(u64, Outcome),
    /// The photo that the profile has, if it isn't the one that is known already.
    Found(u64, Option<Option<Own>>),
    Listed(Listed),
    /// The middle of the file that is selected, or what is wrong with it.
    Read(u64, Result<Arc<Picture>, String>),
    /// The profile has a photo now, or none any more, or why not.
    Kept(u64, Result<(), Fault>),
}

/// The file that is selected in the window for a photo.
#[derive(Debug)]
struct Tried {
    file: PathBuf,
    /// Its middle, once it is read.
    photo: Option<Arc<Picture>>,
    /// **Choose** was quicker than that.
    wanted: bool,
}

/// The photo in the profile.
#[derive(Debug, Clone)]
pub struct Own {
    file: PathBuf,
    /// When it was written, to notice another one.
    from: Option<SystemTime>,
    picture: Arc<Picture>,
}

pub struct Users {
    pub scope: Scope,
    /// Whoever runs this program. The profile may know more about them.
    me: Person,
    ways: FindWays,
    /// What stands in the field for the name, if it isn't what the profile has.
    typed: Option<String>,
    /// The window with the pictures is open.
    choosing: bool,
    /// The window for the password is open.
    password: Option<Password>,
    changes: Latest,
    folders: Folders,
    photo: Option<Own>,
    /// The window with the files, for a photo.
    chooser: Option<Chooser>,
    tried: Option<Tried>,
    /// The last look for the photo, the last file that was read, and the last change of the photo.
    looks: Latest,
    reads: Latest,
    wishes: Latest,
    /// The profile doesn't have the last one of them yet, so its photo isn't the one to show.
    keeps: bool,
}

impl Users {
    pub fn new(me: Person, ways: FindWays, folders: Folders) -> Users {
        Users {
            scope: Scope::of_these(&[NAME_KEY, PICTURE_KEY]),
            me,
            ways,
            typed: None,
            choosing: false,
            password: None,
            changes: Latest::default(),
            folders,
            photo: None,
            chooser: None,
            tried: None,
            looks: Latest::default(),
            reads: Latest::default(),
            wishes: Latest::default(),
            keeps: false,
        }
    }

    // What there is to see.

    /// `ana`
    pub fn account<'a>(&'a self, desk: &'a Desk) -> &'a str {
        let account = desk.setup().and_then(|setup| setup.account.as_ref());
        account.map_or(&self.me.account, |account| &account.name)
    }

    /// What the profile has as their name. Empty if it has none.
    fn full_name<'a>(&self, desk: &'a Desk) -> &'a str {
        let account = desk.setup().and_then(|setup| setup.account.as_ref());
        account
            .and_then(|account| account.full_name.as_deref())
            .unwrap_or_default()
    }

    /// What the field shows.
    pub fn name<'a>(&'a self, desk: &'a Desk) -> &'a str {
        self.typed
            .as_deref()
            .unwrap_or_else(|| self.full_name(desk))
    }

    /// `Ana Sommer`, or the account if there is no name.
    pub fn called<'a>(&'a self, desk: &'a Desk) -> &'a str {
        match self.full_name(desk) {
            "" => self.account(desk),
            name => name,
        }
    }

    /// What stands beside the name: a photo, or else the drawing.
    pub fn picture(&self, desk: &Desk) -> Option<Face> {
        let photo = self.photo.as_ref().map(|own| own.picture.clone());
        let drawing = || desk.setup()?.account.as_ref()?.picture;
        photo
            .map(Face::Photo)
            .or_else(|| drawing().map(Face::Drawing))
    }

    pub fn is_choosing(&self) -> bool {
        self.choosing
    }

    pub fn password(&self) -> Option<&Password> {
        self.password.as_ref()
    }

    // What a person does.

    pub fn type_name(&mut self, name: String) {
        self.typed = Some(name);
    }

    /// `Esc` in the field: what is there again.
    pub fn forget_typed(&mut self) {
        self.typed = None;
    }

    /// `Return` in the field, or the keyboard goes elsewhere.
    pub fn typing_ends(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(name) = self.typed.take() else {
            return;
        };
        let name = name.trim();
        if name == self.full_name(desk) {
            return;
        }
        let name = (!name.is_empty()).then(|| Value::from(name));
        self.set(NAME_KEY, name, desk, cx);
    }

    pub fn choose(&mut self, choosing: bool) {
        self.choosing = choosing;
        if !choosing {
            self.close_chooser();
        }
    }

    pub fn set_picture(&mut self, picture: Portrait, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.picture(desk) == Some(picture.into()) {
            return;
        }
        let changes = self.changes_to(PICTURE_KEY, Some(picture.name().into()), desk);
        match self.photo.take() {
            // The profile service takes the photo out.
            Some(_) => self.keep(changes, None, cx),
            None => cx.apply(changes),
        }
    }

    // A photo.

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    pub fn chooser(&self) -> Option<&Chooser> {
        self.chooser.as_ref()
    }

    pub fn chooser_mut(&mut self) -> Option<&mut Chooser> {
        self.chooser.as_mut()
    }

    /// The middle of the file that is selected.
    pub fn tried(&self) -> Option<&Arc<Picture>> {
        self.tried.as_ref()?.photo.as_ref()
    }

    /// **Browse…**
    pub fn browse(&mut self, cx: &mut Cx<Msg>) {
        let pictures = self.folders.home.join("Pictures");
        self.chooser = Some(Chooser::new(Wanted::Picture, pictures, cx, Msg::Listed));
    }

    pub fn close_chooser(&mut self) {
        self.chooser = None;
        self.tried = None;
        self.reads.forget();
    }

    pub fn up(&mut self, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &mut self.chooser {
            chooser.up(cx, Msg::Listed);
        }
    }

    /// Reads the file that is selected, unless it is the same as before.
    pub fn look_at_selected(&mut self, cx: &mut Cx<Msg>) {
        let selected = self.chooser.as_ref().and_then(|chooser| {
            let path = chooser.selected()?;
            let entry = chooser.entries().iter().find(|entry| entry.path == path)?;
            (!entry.folder).then(|| path.to_owned())
        });
        if self.tried.as_ref().map(|tried| &tried.file) == selected.as_ref() {
            return;
        }
        let number = self.reads.next();
        self.tried = selected.map(|file| {
            let from = file.clone();
            cx.block(move || Msg::Read(number, photo::read(&from)));
            Tried {
                file,
                photo: None,
                wanted: false,
            }
        });
    }

    /// **Choose**: opens a folder, or takes the photo. The window with the files stays until it is read: it says what is
    /// wrong with one.
    pub fn pick(&mut self, path: &Path, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        if chooser.choose(path, cx, Msg::Listed).is_some()
            && let Some(tried) = &mut self.tried
        {
            tried.wanted = true;
            self.take_photo(desk, cx);
        }
    }

    fn read(&mut self, photo: Result<Arc<Picture>, String>, desk: &Desk, cx: &mut Cx<Msg>) {
        match (photo, &mut self.tried, &mut self.chooser) {
            (Ok(photo), Some(tried), _) => {
                tried.photo = Some(photo);
                self.take_photo(desk, cx);
            }
            (Err(why), _, Some(chooser)) => chooser.refuse(why),
            _ => {}
        }
    }

    /// Once a photo is both chosen and read, it shows at once, and the profile gets it as if it were a value of the picture.
    fn take_photo(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let ready = self.tried.as_ref().filter(|tried| tried.wanted);
        let Some(picture) = ready.and_then(|tried| tried.photo.clone()) else {
            return;
        };
        self.close_chooser();
        let file = match photo::write(&picture) {
            Ok(file) => file,
            Err(why) => return cx.report(Fault::new(why)),
        };
        let Some(path) = file.to_str() else {
            return cx.report(Fault::new(
                "The folder for temporary files has an odd name.",
            ));
        };
        let changes = self.changes_to(PICTURE_KEY, Some(path.into()), desk);
        self.photo = Some(Own {
            file: PathBuf::new(),
            from: None,
            picture,
        });
        self.keep(changes, Some(file), cx);
    }

    /// Changes something about the photo. Its file goes away once there is an answer.
    fn keep(&mut self, changes: Vec<Change>, file: Option<TempPath>, cx: &mut Cx<Msg>) {
        let number = self.wishes.next();
        self.looks.forget();
        self.keeps = true;
        cx.apply_then(changes, move |result| {
            let _until_now = &file;
            Msg::Kept(number, result)
        });
    }

    fn kept(&mut self, result: Result<(), Fault>, desk: &Desk, cx: &mut Cx<Msg>) {
        self.keeps = false;
        if let Err(fault) = result {
            self.photo = None;
            if fault.kind != FaultKind::Declined {
                cx.report(fault);
            }
        }
        self.look(desk, cx);
    }

    /// Which photo the profile has. It can come from another computer.
    fn look(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.keeps {
            return;
        }
        let number = self.looks.next();
        let root = self.folders.profile.clone();
        let here = desk.here().map(str::to_owned);
        let own_drawing = desk.is_own(PICTURE_KEY);
        let known = self.photo.clone();
        cx.block(move || {
            let place = doma_profile::photo_in(&root, here.as_deref(), own_drawing);
            let file = place.map(|place| root.join(place));
            let written = |file: &PathBuf| std::fs::metadata(file).and_then(|m| m.modified()).ok();
            let from = file.as_ref().and_then(written);
            let same = match (&known, &file) {
                (Some(known), Some(file)) => (&known.file, known.from) == (file, from),
                (known, file) => known.is_none() && file.is_none(),
            };
            if same {
                return Msg::Found(number, None);
            }
            let own = file.and_then(|file| {
                let small = doma_pictures::square(&file, PHOTO_SIDE)
                    .inspect_err(|problem| tracing::warn!("{}: {problem}", file.display()))
                    .ok()?;
                let picture = Arc::new(Picture {
                    width: small.width,
                    height: small.height,
                    pixels: small.pixels.into(),
                });
                Some(Own {
                    file,
                    from,
                    picture,
                })
            });
            Msg::Found(number, Some(own))
        });
    }

    /// The arrow keys lead from one picture to the next, and choose it.
    pub fn step_to(&mut self, key: Key, from: Portrait, desk: &Desk, cx: &mut Cx<Msg>) {
        let at = Portrait::ALL.iter().position(|one| *one == from);
        let to = at.and_then(|at| match key {
            Key::Left => at.checked_sub(1),
            Key::Right => Some(at + 1),
            Key::Up => at.checked_sub(view::users::ACROSS),
            Key::Down => Some(at + view::users::ACROSS),
            Key::Home => Some(0),
            Key::End => Some(Portrait::ALL.len() - 1),
            _ => None,
        });
        if let Some(picture) = to.and_then(|to| Portrait::ALL.get(to)) {
            self.set_picture(*picture, desk, cx);
            cx.focus_in(PICTURE, view::users::picture_id(*picture));
        }
    }

    fn set(&self, key: &str, value: Option<Value>, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(self.changes_to(key, value, desk));
    }

    fn changes_to(&self, key: &str, value: Option<Value>, desk: &Desk) -> Vec<Change> {
        let computers = self.scope.computers(desk);
        let mut changes = Vec::new();
        // Nothing can be said about somebody whose account the profile doesn't have.
        if desk.setup().is_some_and(|setup| setup.account.is_none()) {
            changes.push(Change::Set {
                key: ACCOUNT_KEY.into(),
                value: self.me.account.clone().into(),
                computers: computers.clone(),
            });
        }
        let key = key.to_owned();
        changes.push(match value {
            Some(value) => Change::Set {
                key,
                value,
                computers,
            },
            None => Change::Unset { key, computers },
        });
        changes
    }

    /// For which computers the changes count.
    pub fn count_for(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        if reach == self.scope.reach(desk) {
            return;
        }
        if reach == Reach::Here {
            return self.scope.only_here();
        }
        let name = self.full_name(desk).to_owned();
        let picture = match (&self.photo, self.picture(desk)) {
            // The file in the profile, which is only for this computer until now.
            (Some(own), _) => own
                .file
                .to_str()
                .filter(|file| !file.is_empty())
                .map(Value::from),
            (_, Some(Face::Drawing(drawing))) => Some(drawing.name().into()),
            _ => None,
        };
        self.scope.for_all(desk, cx, |key| {
            let value = match key {
                NAME_KEY if !name.is_empty() => name.clone().into(),
                PICTURE_KEY => picture.clone()?,
                _ => return None,
            };
            Some(Change::Set {
                key: key.into(),
                value,
                computers: desk.reach(Reach::All),
            })
        });
    }

    // The password.

    pub fn change_password(&mut self) {
        if self.password.is_none() {
            self.password = Some(Password::new());
        }
    }

    /// **Cancel**, or the end of it. While the password changes, the window stays.
    pub fn close_password(&mut self) {
        if !self.is_changing() {
            self.password = None;
        }
    }

    fn is_changing(&self) -> bool {
        self.password.as_ref().is_some_and(Password::is_busy)
    }

    /// Something in the window for the password.
    pub fn with_password(&mut self, run: impl FnOnce(&mut Password)) {
        if let Some(password) = &mut self.password {
            run(password);
        }
    }

    /// **OK**
    pub fn submit(&mut self, cx: &mut Cx<Msg>) {
        let Some(password) = &mut self.password else {
            return;
        };
        let (old, new) = match password.begin() {
            Start::With(old, new) => (old, new),
            Start::Not(field) => return cx.focus_in(PASSWORD, field.id()),
        };
        let number = self.changes.next();
        let (ways, tell) = (self.ways.clone(), cx.sender());
        cx.block(move || {
            let step = |step| tell.send(Msg::Step(number, step));
            let outcome = match ways() {
                Ok(mut ways) => change(&mut *ways, &old, &new, &step),
                Err(why) => Outcome::Unchecked(why),
            };
            Msg::Ended(number, outcome)
        });
    }
}

impl Page for Users {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "users"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.look(desk, cx);
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.look(desk, cx);
    }

    /// Whoever types a name and closes the window means it.
    fn leave(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.typing_ends(desk, cx);
    }

    fn hide(&mut self) {
        self.typed = None;
        self.choose(false);
        self.photo = None;
        self.keeps = false;
        for latest in [&mut self.looks, &mut self.reads, &mut self.wishes] {
            latest.forget();
        }
        self.password = None;
        self.changes.forget();
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Step(number, step) if self.changes.is(number) => {
                self.with_password(|password| password.goes_on(step));
            }
            Msg::Ended(number, outcome) if self.changes.is(number) => {
                if let Some(password) = &mut self.password
                    && let Some(field) = password.end(outcome)
                {
                    cx.focus_in(PASSWORD, field.id());
                }
            }
            Msg::Found(number, Some(own)) if self.looks.is(number) => self.photo = own,
            Msg::Listed(listed) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.listed(listed);
                }
            }
            Msg::Read(number, photo) if self.reads.is(number) => self.read(photo, desk, cx),
            Msg::Kept(number, result) if self.wishes.is(number) => self.kept(result, desk, cx),
            // The page has moved on.
            _ => {}
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let id = match place {
            "name" => NAME,
            "picture" => CHANGE_PICTURE,
            "password" => CHANGE_PASSWORD,
            _ => return None,
        };
        Some(id.into())
    }

    fn takes_back(&self, id: &str, _: &Desk) -> bool {
        id == NAME && self.typed.is_some()
    }

    /// The window has no tabs.
    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &[]
    }

    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::users::view(self, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::users::event(self, event, desk, cx);
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::users::windows(self)
    }

    fn waits_for_answer(&self) -> bool {
        self.is_changing()
    }

    fn window_view(&self, window: &str, desk: &Desk, cx: &ViewCx) -> View {
        view::users::window_view(self, window, desk, cx)
    }
}

/// A secret of its own with the same text.
pub(crate) fn copy(secret: &Secret) -> Secret {
    Secret::new(secret.expose())
}
