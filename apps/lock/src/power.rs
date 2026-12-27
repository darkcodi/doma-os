//! The power button at the lock screen and at the sign-in: what should the computer do?
//!
//! Once somebody has signed in, the taskbar asks the same. It also says which files would be gone, and that is nobody's
//! business here.

use crate::cover::Words;
use doma_bus::SessionProxy;
use doma_toolkit::{
    Align, Justify, Kit, Paint, Part, View, ViewCx, button, buttons, column, label, paragraph, row,
    text,
};
use zbus::Connection;

/// The X symbol of the button.
pub const BUTTON: u32 = 0x1008_ff2a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    ShutDown,
    Restart,
}

impl Leave {
    fn word(self) -> &'static str {
        match self {
            Leave::ShutDown => "shut-down",
            Leave::Restart => "restart",
        }
    }

    /// By the last part of the button's ID.
    pub fn named(name: &str) -> Option<Leave> {
        let all = [Leave::ShutDown, Leave::Restart];
        all.into_iter().find(|leave| leave.word() == name)
    }
}

/// Ends the session, and with it this program. Returns only if the computer stays on.
pub async fn leave(how: Leave) -> Result<(), String> {
    let why = |e: zbus::Error| e.to_string();
    let bus = Connection::session().await.map_err(why)?;
    let session = SessionProxy::new(&bus).await.map_err(why)?;
    session.leave(how.word()).await.map_err(why)
}

/// What there is to know before an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    /// Nobody has signed in, so there is nothing to lose.
    Nothing,
    /// Somebody's programs are open.
    Programs,
    /// It was answered, and something is in the way. That can be an app and its files, so it isn't said here.
    Stays,
}

/// In place of the dialog with the password.
pub fn question(words: Words, about: About, cx: &ViewCx) -> View {
    let look = cx.look();
    let frame = &look.size.window;
    let more = match about {
        About::Nothing => None,
        About::Programs => Some(paragraph(
            "All programs close. Temporary folders are empty after the next start.",
        )),
        About::Stays => {
            Some(paragraph("The computer stays on. Unlock it to see why.").ink(Paint::Warn))
        }
    };
    // Nobody closes programs by pressing Return.
    let safe = about == About::Nothing;
    let choice = |name: &str, words_: &str| button(words.id(&format!("leave.{name}")), words_);
    let foot = buttons([
        choice("shut-down", "Shut down").when(safe, |view| view.on_return().first_focus()),
        choice("restart", "Restart"),
        choice("cancel", "Cancel")
            .on_escape()
            .when(!safe, |view| view.on_return().first_focus()),
    ]);
    let title = "Shut down";
    let window = column([
        row([text(title)])
            .surface(Part::Title)
            .selected(true)
            .height(frame.title)
            .paddings(0.0, 0.0, 0.0, 2.0 * frame.title_left)
            .margins(0.0, 0.0, frame.title_below, 0.0),
        column(
            [label(
                words.id("leave"),
                "What do you want the computer to do?",
            )]
            .into_iter()
            .chain(more.map(|more| more.margins(6.0, 0.0, 0.0, 0.0)))
            .chain([foot.margins(14.0, 0.0, 0.0, 0.0)]),
        )
        .padding(look.size.sign_in.padding[1]),
    ])
    .surface(Part::Window)
    .padding(frame.frame)
    .role(Kit::Dialog)
    .name(title)
    .width(look.size.sign_in.window[0]);
    column([window])
        .align(Align::Center)
        .justify(Justify::Center)
        .pinned(0, 0, 0, 0)
}
