//! Users and Passwords, with the windows for a picture and for another password.

use super::{chooser, recovery, users_photo};
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::users::password::{Field, Password, State, Wrong, how_good};
use crate::pages::users::recovery::RECOVERY;
use crate::pages::users::{
    CHANGE_PASSWORD, CHANGE_PICTURE, FILE, Msg, NAME, PASSWORD, PICTURE, Users,
};
use doma_lock::card::CAPS_LOCK;
use doma_lock::change::{Outcome, Step};
use doma_lock::cover::layout_in_use;
use doma_lock::face::{Face, drawing, face};
use doma_lock::field::{Pastes, edit, new_field, wants_paste};
use doma_lock::layouts::Layouts;
use doma_profile::Portrait;
use doma_toolkit::{
    Align, Control, Event, Input, InputCx, Key, Kit, Lay, Len, Look, Part, Track, Value, View,
    ViewCx, What, WindowSpec, balloon, button, buttons, check_box, column, dialog, form, group,
    icon, in_the_middle, label, line, paragraph, progress, row, separator, spacer, stack, text,
    text_field,
};
use zeroize::Zeroizing;

const SHOW: &str = "settings.users.show";
const OK: &str = "settings.users.ok";
const CANCEL: &str = "settings.users.cancel";
const CLOSE_PICTURES: &str = "settings.users.pictures.close";
const PICTURE_IS: &str = "settings.users.picture.";

/// How many pictures stand beside each other.
pub const ACROSS: usize = 4;

/// Around what is in the two dialogs, and how wide the words before a field are.
const PADDING: f32 = 12.0;
const LABELS: f32 = 92.0;
/// Without the frame.
const PASSWORD_WIDTH: f32 = 394.0;
const PICTURE_WIDTH: f32 = 382.0;

pub fn view(page: &Users, desk: &Desk, cx: &ViewCx) -> View {
    let ready = desk.setup().is_some();
    let what = "Who uses this computer, and what it asks for before it lets anybody in.";
    let head = row([icon("key", 32.0), paragraph(what).grow()])
        .gap(12.0)
        .align(Align::Center)
        .rigid();
    let picture = column([
        face(
            "settings.users.face",
            page.picture(desk).as_ref(),
            cx.look(),
        ),
        button(CHANGE_PICTURE, "Change…")
            .enabled(ready)
            .profile_key("account.picture"),
    ])
    .gap(6.0)
    .align(Align::Center)
    .rigid();
    let name = text_field(NAME, page.name(desk))
        .hint(page.account(desk))
        .enabled(ready)
        .tells_leave()
        .profile_key("account.full-name");
    let lines = form([
        line("Name:", name.grow()),
        line(
            "Account:",
            label("settings.users.account", page.account(desk)),
        ),
        line(
            "Rights:",
            label("settings.users.rights", "Can change everything"),
        ),
    ])
    .label_width(Track::Is(Len::Px(54.0)));
    let you = row([picture, lines.grow()]).gap(14.0).align(Align::Start);
    let why = "Signs you in and unlocks the screen. Your saved passwords open with it, too.";
    let password = row([
        icon("lock", 32.0),
        paragraph(why).grow(),
        button(CHANGE_PASSWORD, "Change Password…").rigid(),
    ])
    .gap(12.0)
    .align(Align::Center);
    column([
        head,
        group("settings.users.you", "You", [you]),
        group(
            "settings.users.of",
            format!("Password for {}", page.called(desk)),
            [password],
        ),
        recovery::part(page),
    ])
}

pub fn windows(page: &Users) -> Vec<WindowSpec> {
    let picture = page.is_choosing().then(|| {
        WindowSpec::dialog(PICTURE, "Choose a Picture", WINDOW, PICTURE_WIDTH).icon("person")
    });
    let password = page.password().map(|_| {
        WindowSpec::dialog(PASSWORD, "Change Password", WINDOW, PASSWORD_WIDTH).icon("lock")
    });
    let file = page.chooser().map(|_| users_photo::window(FILE, PICTURE));
    let recovery = page
        .recovery
        .step()
        .map(|_| WindowSpec::dialog(RECOVERY, "Recovery Key", WINDOW, 520.0).icon("key"));
    picture
        .into_iter()
        .chain(password)
        .chain(file)
        .chain(recovery)
        .collect()
}

pub fn window_view(page: &Users, window: &str, desk: &Desk, cx: &ViewCx) -> View {
    match (window, page.password()) {
        (PICTURE, _) => pictures(page.picture(desk).as_ref(), cx.look()),
        (FILE, _) => page.chooser().map_or_else(View::new, |files| {
            let beside = users_photo::beside(page.tried());
            chooser::view_beside(files, page.folders(), Vec::new(), Some(beside), cx)
        }),
        (PASSWORD, Some(password)) => match password.state() {
            State::Ended(outcome) => ended(outcome, page.account(desk)),
            state => typing(
                password,
                state,
                &[page.called(desk), page.account(desk)],
                cx,
            ),
        },
        (RECOVERY, _) => page
            .recovery
            .step()
            .map_or_else(View::new, recovery::recovery),
        _ => View::new(),
    }
}

// The pictures.

pub fn picture_id(picture: Portrait) -> String {
    format!("{PICTURE_IS}{}", picture.name())
}

fn pictures(face: Option<&Face>, look: &Look) -> View {
    let (chosen, photo) = match face {
        Some(Face::Drawing(drawing)) => (Some(*drawing), None),
        Some(Face::Photo(photo)) => (None, Some(photo)),
        None => (None, None),
    };
    let lead = chosen.unwrap_or(Portrait::ALL[0]);
    let one = |picture: &Portrait| {
        let is = chosen == Some(*picture);
        let pick = Pick {
            chosen: is,
            lead: lead == *picture,
        };
        let inside = row([drawing(*picture)])
            .surface(Part::Sunk)
            .padding(2.0)
            .rigid();
        let view = View::of(picture_id(*picture), Kit::RadioButton, pick)
            .name(picture.title())
            .checked(is)
            .tooltip(picture.title())
            .profile_key("account.picture")
            .child(inside);
        match lead == *picture {
            true => view.first_focus(),
            false => view,
        }
    };
    let rows = Portrait::ALL
        .chunks(ACROSS)
        .map(|some| row(some.iter().map(one)).gap(4.0));
    let drawings = column(rows)
        .gap(4.0)
        .align(Align::Center)
        .role(Kit::RadioGroup)
        .name("Pictures");
    let close = buttons([button(CLOSE_PICTURES, "Close").on_return().on_escape()]);
    column(
        [users_photo::line(photo, look), separator(), drawings]
            .into_iter()
            .chain(photo.map(|_| users_photo::what_a_drawing_does()))
            .chain([close.margins(PADDING - 9.0, 0.0, 0.0, 0.0)]),
    )
    .gap(9.0)
    .padding(PADDING)
}

/// One picture of the window where one is chosen.
#[derive(Debug, PartialEq)]
struct Pick {
    chosen: bool,
    /// `Tab` leads to this one, and the arrow keys to the others.
    lead: bool,
}

impl Control for Pick {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            padding: [Some(Len::Px(3.0)); 4],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(match self.chosen {
            true => Part::Held,
            false => Part::Flat,
        })
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if let Input::Key(press) = input
            && press.mods.is_none()
            && matches!(
                press.key,
                Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End
            )
        {
            cx.tell(What::Key(press.clone()));
            return true;
        }
        doma_toolkit::click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        self.lead
    }

    fn interactive(&self) -> bool {
        true
    }
}

// The password.

/// What the system is doing. From the moment on when both could count, it says so.
fn doing(step: Step) -> &'static str {
    match step {
        Step::Checking => "Checking the old password",
        Step::Swapping => "Changing it. Until this is done, remember both passwords.",
        Step::Trying => "Trying the new one. Until this is done, remember both.",
        Step::PuttingBack => "The new one doesn't sign you in. Putting the old one back.",
        Step::Storing => "Storing it for the next start. Until this is done, remember both.",
    }
}

fn typing(password: &Password, state: &State, names: &[&str], cx: &ViewCx) -> View {
    let look = cx.look();
    let busy = password.is_busy();
    let field = |field: Field, name: &str| {
        let pastes = match field {
            Field::Again => Pastes::SaysNo,
            _ => Pastes::Yes,
        };
        let typed = password.typed(field);
        let view = new_field(field.id(), name, typed, password.shows, pastes)
            .disabled(busy)
            .width(170.0);
        match field {
            Field::Old => view.first_focus(),
            _ => view,
        }
    };
    let fields = form([
        line("Old password:", field(Field::Old, "Old password")),
        line("New password:", field(Field::New, "New password")),
        line("New one again:", field(Field::Again, "New password again")),
        line(
            "",
            check_box(SHOW, "Show what I type", password.shows).disabled(busy),
        ),
    ])
    .label_width(Track::Is(Len::Px(LABELS)));
    let good = how_good(password.typed(Field::New), names);
    let good = row([
        text("How good it is:").width(LABELS - 4.0).rigid(),
        progress("settings.users.good", "How good it is", good.part)
            .busy(false)
            .value(good.words)
            .height(look.size.progress.height_small)
            .width(96.0)
            .rigid(),
        label("settings.users.good.words", good.words),
    ])
    .gap(8.0)
    .align(Align::Center);
    let caps_lock = cx.caps_lock().then(|| {
        row([
            icon("warning", 16.0),
            label("settings.users.caps-lock", CAPS_LOCK),
        ])
        .gap(6.0)
        .align(Align::Center)
        .rigid()
    });
    let layouts = Layouts::of(cx);
    let keyboard = layout_in_use("settings.users.keyboard", &layouts)
        .into_iter()
        .chain([spacer()])
        .chain(caps_lock);
    let more = match state {
        State::Busy(step) => label("settings.users.step", doing(*step)).value("busy"),
        _ => label(
            "settings.users.disk",
            "The passphrase of the disk is another one and stays as it is.",
        )
        .soft(),
    };
    let foot = buttons([
        button(CANCEL, "Cancel").on_escape().disabled(busy),
        button(OK, "OK").on_return().enabled(password.can_begin()),
    ]);
    let content = column([
        fields,
        good,
        row(keyboard).align(Align::Center).height(18.0),
        more.wrapped(),
        foot.margins(6.0, 0.0, 0.0, 0.0),
    ])
    .gap(9.0)
    .padding(PADDING);
    let wrong = match state {
        State::Typing(Some(wrong)) => Some(says(*wrong, look)),
        _ => None,
    };
    stack([content].into_iter().chain(wrong))
}

/// The balloon below the field, with its tail in there.
fn says(wrong: Wrong, look: &Look) -> View {
    let (title, more) = match wrong {
        Wrong::Old => (
            "The old password isn't right",
            "Nothing has changed. Try again.",
        ),
        Wrong::Same => (
            "That is the old password",
            "Nothing has changed. Think of a new one.",
        ),
        Wrong::Different => ("That wasn't the same", "Type the new password once more."),
        Wrong::TooLong => (
            "That is too long",
            "500 letters fit, and fewer of some alphabets.",
        ),
        Wrong::Pasted => ("Type this one", "Where you sign in, nothing can be pasted."),
    };
    let sizes = &look.size;
    let line = sizes.field.height + sizes.settings.label_gap[1];
    let below = PADDING + line * (wrong.field() as u8 as f32) + sizes.field.height - 4.0;
    balloon("settings.users.wrong", "warning", title, more)
        .tail_up_at(14.0)
        .at(PADDING + LABELS + sizes.settings.label_gap[0], below)
}

/// How it ended, and which password counts now.
fn ended(outcome: &Outcome, account: &str) -> View {
    let both = "Remember both passwords.";
    let (sign, what, more) = match outcome {
        Outcome::Done { behind } => {
            let more = match behind {
                false => "It is stored for the next start, too.",
                true => {
                    "It is stored for the next start, too. An app may still ask for the old one, to open the passwords that it has saved."
                }
            };
            let what = "Your password is changed. Doma has tried it, and it signs you in.";
            ("ok", what, more.to_owned())
        }
        Outcome::Unchecked(why) => (
            "warning",
            "Your password hasn't changed. The old one counts.",
            format!("Doma couldn't check the old one. {why}"),
        ),
        // The window with the fields says this one.
        Outcome::WrongOld => ("warning", "The old password isn't right.", String::new()),
        Outcome::Refused(why) => (
            "warning",
            "Your password hasn't changed. The old one counts.",
            format!("The system didn't take the new one: {why}"),
        ),
        Outcome::PutBack { stored } => (
            "warning",
            "Your old password counts again. The new one didn't sign you in.",
            match stored {
                true => "Doma has put the old one back, also for the next start.".into(),
                false => format!(
                    "Doma has put the old one back, but couldn't store it for the next start. {both}"
                ),
            },
        ),
        Outcome::NotStored(why) => (
            "warning",
            "Your new password counts now, but only until the next restart.",
            format!(
                "It couldn't be stored for the next start: {why} After a restart, the old one counts again. {both}"
            ),
        ),
        Outcome::Unclear => (
            "error",
            "Doma can't find out which of the two passwords counts now.",
            format!(
                "{both} Lock the screen only after you have set a new one: type “sudo passwd {account}” in Terminal. It doesn't ask for the old one."
            ),
        ),
    };
    let words = [
        paragraph(what).id("settings.users.ended"),
        paragraph(more)
            .id("settings.users.ended.more")
            .margins(8.0, 0.0, 0.0, 0.0),
    ];
    in_the_middle(dialog(
        sign,
        words,
        [button("settings.users.done", "OK").on_return().on_escape()],
    ))
}

pub fn event(page: &mut Users, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    let id = event.id.as_str();
    if event.window == FILE {
        let done = chooser::event(page.chooser_mut(), event);
        page.look_at_selected(cx);
        return match done {
            Some(chooser::Done::Close) => page.close_chooser(),
            Some(chooser::Done::Up) => page.up(cx),
            Some(chooser::Done::Choose(path)) => page.pick(&path, desk, cx),
            None => {}
        };
    }
    if let Some(field) = Field::named(id) {
        if let Some(edit) = edit(event.what.clone()) {
            page.with_password(|password| password.edit(field, edit));
        } else if wants_paste(&event.what) {
            page.with_password(Password::has_to_be_typed);
        }
        return;
    }
    if let Some(picture) = id.strip_prefix(PICTURE_IS).and_then(Portrait::named) {
        return match &event.what {
            What::Activate => {
                page.set_picture(picture, desk, cx);
                cx.focus_in(PICTURE, id);
            }
            What::Key(press) => page.step_to(press.key, picture, desk, cx),
            _ => {}
        };
    }
    match (id, &event.what) {
        (NAME, What::Change(Value::Text(name))) => page.type_name(name.clone()),
        (NAME, What::Submit | What::Leave) => page.typing_ends(desk, cx),
        (NAME, What::Cancel) => page.forget_typed(),
        (CHANGE_PICTURE, What::Activate) => page.choose(true),
        (CLOSE_PICTURES, What::Activate) => page.choose(false),
        (users_photo::BROWSE, What::Activate) => page.browse(cx),
        (CHANGE_PASSWORD, What::Activate) => page.change_password(),
        (recovery::KEY, What::Activate) => page.recovery.open(cx),
        ("settings.recovery.cancel" | "settings.recovery.done", What::Activate) => {
            page.recovery.close()
        }
        ("", What::Close | What::Cancel) if event.window == RECOVERY => page.recovery.close(),
        (recovery::COPY, What::Activate) => page.recovery.copy(cx),
        ("settings.recovery.back", What::Activate) => page.recovery.back(),
        ("settings.recovery.next", What::Activate) | (recovery::TYPED, What::Submit) => {
            page.recovery.next(cx)
        }
        (recovery::TYPED, What::Change(Value::Text(words))) => {
            page.recovery.type_words(Zeroizing::new(words.clone()))
        }
        (SHOW, What::Change(Value::Bool(on))) => page.with_password(|p| p.shows = *on),
        (OK, What::Activate) => page.submit(cx),
        (CANCEL | "settings.users.done", What::Activate) => page.close_password(),
        ("", What::Close | What::Cancel) if event.window == PICTURE => page.choose(false),
        ("", What::Close | What::Cancel) if event.window == PASSWORD => page.close_password(),
        _ => {}
    }
}
