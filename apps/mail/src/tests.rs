//! The real window, with answers from the mail worker supplied one by one.
//! `DOMA_PICTURES=folder` keeps the pictures of the windows for review.

use super::{APP, app::Window, worker::*};
use doma_mail_core::{Draft, Error, Header, Id, Inbox, Message, Sent};
use doma_toolkit::{Harness, Sender};
use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::mpsc, time::Duration};

const HOME: &str = "sasha.volkov@gmail.com";
const WORK: &str = "sasha.at.work@gmail.com";
const FIRST: &str = "mail.letter.42.100";
mod search;

struct Desk {
    app: Harness<Window>,
    downloads: mpsc::Receiver<crate::app::pictures::Download>,
    requests: mpsc::Receiver<Request>,
    tell: Sender<Msg>,
}

fn letters(address: &str) -> Inbox {
    let samples = [
        ("Vera Morozova", "Saturday at the lake", true),
        ("Dmitri Kuznetsov", "Re: The first few pages", false),
        ("Train tickets", "Your tickets to Helsinki", true),
        ("Nina Petrova", "The keys are with Paul", true),
        ("Doma project", "Notes from our meeting", false),
        ("Elias Berg", "Some ideas for the cover", false),
        ("Ava Robinson", "Coffee on Tuesday?", true),
        ("City Library", "Two books are ready for you", false),
        ("Sofia Russo", "Fwd: Summer concert dates", false),
        ("Ben Wilson", "Re: Workshop photos", true),
        ("North Coast", "A parcel is waiting for you", false),
        ("Eva Jones", "Dinner with everybody", false),
        ("Sam Parker", "A new map of the town", false),
    ];
    let messages = samples
        .into_iter()
        .enumerate()
        .map(|(at, (name, subject, unread))| {
            let from = format!("{}@example.org", name.to_lowercase().replace(' ', "."));
            Header {
                id: Id {
                    all_mail: false,
                    account: address.to_string(),
                    validity: 42,
                    uid: 100 - at as u32,
                },
                sender: name.into(),
                from,
                subject: subject.into(),
                date: 1_797_856_800 - at as i64 * 29863,
                unread,
            }
        })
        .collect();
    Inbox {
        messages,
        total: 103,
    }
}

fn example(id: &Id) -> Letter {
    let header = letters(&id.account)
        .messages
        .into_iter()
        .find(|header| header.id == *id)
        .unwrap();
    Letter::new(Message {
        reply_to: header.from.clone(), header,
        body: "Hi Sasha,\n\nThe forecast finally looks good for Saturday. Shall we take the early train and spend the day at the lake?\n\nThe 8:40 gets in just before ten. We can walk from the station to the old boathouse, take the ferry across and have lunch on the other side. I found a little bakery by the pier that opens at eleven.\n\nI'll bring tea and a blanket. Could you bring your camera? The light on the way back should be lovely.\n\nLet me know which train suits you and I'll get the tickets.\n\nVera".into(),
        ..Message::default()
    })
}

impl Desk {
    fn start() -> Self {
        Self::start_with(|_, _| {})
    }

    fn start_with(install: impl Fn(&mut Window, Sender<Msg>) + 'static) -> Self {
        let (send, requests) = mpsc::channel();
        let (pictures, downloads) = mpsc::channel();
        let cell = Rc::new(RefCell::new(None));
        let share = cell.clone();
        let app = Harness::new(APP, move |start, cx| {
            *share.borrow_mut() = Some(cx.sender());
            let mut window = Window::with(start, send.clone());
            install(&mut window, cx.sender());
            window.downloads = Some(pictures.clone());
            window
        });
        let desk = Self {
            app,
            downloads,
            requests,
            tell: cell.take().unwrap(),
        };
        assert!(matches!(desk.next(), Request::Profile(accounts) if accounts.is_empty()));
        desk
    }

    fn open(accounts: &[&str], google: bool) -> Self {
        let mut desk = Self::start();
        desk.done(News::Open(Ok((
            accounts.iter().map(|x| x.to_string()).collect(),
            google,
        ))));
        desk
    }

    fn inbox() -> Self {
        let mut desk = Self::open(&[HOME, WORK], false);
        let Request::Inbox {
            address,
            ticket,
            limit,
            ..
        } = desk.next()
        else {
            panic!()
        };
        assert_eq!(address, HOME);
        assert_eq!(limit, 50);
        desk.done(News::Inbox(ticket, Ok(letters(HOME))));
        desk.deliver();
        desk
    }

    fn deliver(&mut self) {
        let Request::Preview(id) = self.next() else {
            panic!("no preview")
        };
        let letter = example(&id);
        self.done(News::Preview(id, Ok(letter)));
    }

    fn next(&self) -> Request {
        self.requests.try_recv().expect("no pending command")
    }

    fn idle(&self) {
        assert!(matches!(
            self.requests.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
    }

    fn done(&mut self, news: News) {
        self.tell.send(Msg::Done(news));
        self.app.settle();
    }

    fn picture(&mut self, name: &str) {
        if let Some(root) = std::env::var_os("DOMA_PICTURES") {
            self.app
                .save_picture(PathBuf::from(root).join(format!("mail-{name}.png")))
                .unwrap();
        }
    }

    fn reply(&mut self, text: &str, conflict: Option<&str>) {
        self.app.click("mail.reply");
        let Request::Draft(parent) = self.next() else {
            panic!("no request for a draft")
        };
        assert_eq!(parent.header.id.account, HOME);
        self.done(News::Draft(Ok(Editing {
            draft: Draft {
                text: text.to_string(),
                conflict: conflict.map(str::to_string),
                ..Draft::default()
            },
            offline: false,
        })));
    }
}

#[test]
fn trouble_opening_accounts_or_the_network_does_not_make_an_empty_inbox() {
    let mut desk = Desk::start();
    assert!(desk.app.has("mail.opening"));
    desk.done(News::Open(Err(Error::Storage)));
    assert!(desk.app.has("mail.failed"));
    desk.picture("storage");
    desk.app.click("mail.retry-open");
    assert!(matches!(desk.next(), Request::Profile(accounts) if accounts.is_empty()));
    desk.done(News::Open(Ok((vec![HOME.into()], false))));
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.app.resize("main", 532.0, 256.0);
    desk.done(News::Inbox(ticket, Err(Error::SignIn)));
    assert_eq!(
        desk.app.node("mail.warning").name,
        Error::SignIn.to_string()
    );
    desk.app.click("mail.reconnect");
    assert_eq!(desk.app.node("mail.address").value.as_deref(), Some(HOME));
    desk.app.press("Escape");
    desk.app.click("mail.dismiss");
    assert_ne!(desk.app.node("mail.empty.what").name, "Your inbox is empty");
    desk.app.press("F5");
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    desk.deliver();
    assert!(desk.app.has("mail.body"));
    assert!(!desk.app.has("mail.warning"));
}

#[test]
fn preview_keeps_messages_unread_and_replies_use_the_same_account() {
    let mut desk = Desk::inbox();
    desk.picture("inbox");
    assert_eq!(desk.app.node("mail.subject").name, "Saturday at the lake");
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    assert!(
        desk.app
            .node("mail.body")
            .value
            .unwrap()
            .contains("Hi Sasha")
    );
    desk.idle();
    desk.reply(
        "Hi Vera,\n\nThe early train sounds great. I'll bring the camera.\n\nSasha",
        None,
    );
    desk.picture("reply");
    assert_eq!(desk.app.node("mail.sender").name, HOME);
    assert_eq!(
        desk.app.node("mail.recipient").value.as_deref(),
        Some("vera.morozova@example.org")
    );
}

#[test]
fn login_hides_the_password_and_passes_it_only_to_the_worker() {
    let mut desk = Desk::open(&[], false);
    desk.picture("sign-in");
    desk.app.click("mail.address");
    desk.app.type_text(HOME);
    desk.app.click("mail.password");
    desk.app.type_text("abcd efgh ijkl mnop");
    assert_eq!(
        desk.app.node("mail.password").value.as_deref(),
        Some("hidden")
    );
    assert!(!desk.app.saved().to_string().contains("abcd"));
    desk.app.click("mail.sign-in");
    let Request::Add(address, Some(password)) = desk.next() else {
        panic!()
    };
    assert_eq!(address, HOME);
    assert_eq!(*password, "abcd efgh ijkl mnop");
    desk.done(News::Added(Ok(address)));
    assert!(matches!(desk.next(), Request::Inbox { .. }));
}

#[test]
fn selecting_another_account_clears_everything_even_if_the_uid_is_the_same() {
    let mut desk = Desk::inbox();
    desk.app.click("mail.letter.42.99");
    let Request::Preview(old) = desk.next() else {
        panic!()
    };
    desk.app.click("mail.account");
    desk.app.click("mail.account.1");
    assert_eq!(desk.app.node("mail.account").value.as_deref(), Some(WORK));
    assert!(!desk.app.has(FIRST));
    assert!(!desk.app.has("mail.body"));
    desk.done(News::Preview(old.clone(), Ok(example(&old))));
    assert!(!desk.app.has("mail.body"));
    let Request::Inbox {
        address,
        ticket,
        cached,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert!(cached);
    assert_eq!(address, WORK);
    let mut second = letters(WORK);
    second.messages[0].subject = "Quarterly results".into();
    desk.done(News::Inbox(ticket, Ok(second)));
    let Request::Preview(new) = desk.next() else {
        panic!()
    };
    assert_eq!(new.account, WORK);
    desk.done(News::Preview(new.clone(), Ok(example(&new))));
    assert_eq!(desk.app.node("mail.subject").name, "Quarterly results");
    assert!(desk.app.saved()["app"].is_null());
    desk.app.press("Ctrl+R");
    let Request::Draft(letter) = desk.next() else {
        panic!()
    };
    assert_eq!(letter.header.id.account, WORK);
}

#[test]
fn picking_another_message_while_waiting_opens_only_the_last_one() {
    let mut desk = Desk::inbox();
    desk.app.press("Down");
    let Request::Preview(before) = desk.next() else {
        panic!()
    };
    desk.app.press("Down");
    desk.app.press("Down");
    desk.done(News::Preview(before.clone(), Ok(example(&before))));
    assert!(desk.app.has("mail.loading"));
    let Request::Preview(now) = desk.next() else {
        panic!()
    };
    assert_eq!(now.uid, 97);
    desk.done(News::Preview(now.clone(), Err(Error::Offline)));
    assert!(!desk.app.has("mail.reply-error"));
    assert!(desk.app.node("mail.reply").disabled);
    desk.picture("cant-read");
    desk.app.click("mail.retry-read");
    desk.deliver();
    assert_eq!(desk.app.node("mail.subject").name, "The keys are with Paul");
    desk.idle();
}

#[test]
fn refresh_does_not_drop_a_preview_waiting_for_its_turn() {
    let mut desk = Desk::inbox();
    desk.app.press("Down");
    let Request::Preview(previous) = desk.next() else {
        panic!()
    };
    desk.app.press("Down");
    desk.app.press("F5");
    desk.done(News::Preview(previous.clone(), Ok(example(&previous))));
    desk.deliver();
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    assert_eq!(
        desk.app.node("mail.subject").name,
        "Your tickets to Helsinki"
    );
    assert!(desk.app.has("mail.body"));
    desk.idle();
}

#[test]
fn marks_and_moves_only_the_chosen_letter_after_gmail_accepts() {
    let mut desk = Desk::inbox();
    desk.app.press("Ctrl+Q");
    let Request::Change(id, Action::Read) = desk.next() else {
        panic!()
    };
    assert_eq!(id.uid, 100);
    assert!(desk.app.node("mail.mark").disabled);
    desk.done(News::Change(id.clone(), Action::Read, Err(Error::Offline)));
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    assert!(!desk.app.node("mail.mark").disabled);
    desk.app.click("mail.mark");
    assert!(matches!(desk.next(), Request::Change(_, Action::Read)));
    desk.done(News::Change(id.clone(), Action::Read, Ok(())));
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Read"));
    assert!(desk.app.node("mail.mark").disabled);
    assert!(desk.app.node("mail.unread").name.starts_with("4 unread"));
    desk.app.click("mail.spam");
    assert!(matches!(desk.next(), Request::Change(_, Action::Spam)));
    desk.done(News::Change(id.clone(), Action::Spam, Err(Error::Rejected)));
    assert!(desk.app.has(FIRST));
    desk.app.click("mail.spam");
    assert!(matches!(desk.next(), Request::Change(_, Action::Spam)));
    desk.done(News::Change(id, Action::Spam, Ok(())));
    desk.deliver();
    assert!(!desk.app.has(FIRST));
    assert_eq!(
        desk.app.node("mail.subject").name,
        "Re: The first few pages"
    );
    desk.app.press("Delete");
    let Request::Change(next, Action::Trash) = desk.next() else {
        panic!()
    };
    assert_eq!(next.uid, 99);
    desk.done(News::Change(next, Action::Trash, Ok(())));
    desk.deliver();
    assert_eq!(
        desk.app.node("mail.subject").name,
        "Your tickets to Helsinki"
    );
}

#[test]
fn refreshing_keeps_the_selected_message_and_can_fetch_an_older_page() {
    let mut desk = Desk::inbox();
    desk.app.click("mail.letter.42.98");
    desk.deliver();
    desk.app.press("F5");
    let Request::Inbox {
        ticket,
        cached: false,
        ..
    } = desk.next()
    else {
        panic!()
    };
    let mut refreshed = letters(HOME);
    refreshed.messages.remove(0);
    desk.done(News::Inbox(ticket, Ok(refreshed)));
    assert_eq!(
        desk.app.node("mail.subject").name,
        "Your tickets to Helsinki"
    );
    assert!(desk.app.node("mail.letter.42.98").selected);
    desk.idle();
    desk.app.click("mail.older");
    let Request::Inbox { ticket, limit, .. } = desk.next() else {
        panic!()
    };
    assert_eq!(limit, 100);
    let mut all = letters(HOME);
    all.total = all.messages.len();
    desk.done(News::Inbox(ticket, Ok(all)));
    assert!(!desk.app.has("mail.older"));
    assert!(desk.app.node("mail.letter.42.98").selected);
}

#[test]
fn cached_headers_are_available_during_a_refresh_and_after_going_offline() {
    let mut desk = Desk::open(&[HOME], false);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.tell.send(Msg::Cached(ticket, letters(HOME)));
    desk.app.settle();
    assert!(desk.app.has(FIRST));
    desk.done(News::Inbox(ticket, Err(Error::Offline)));
    let Request::Preview(id) = desk.next() else {
        panic!()
    };
    desk.done(News::Preview(id.clone(), Ok(example(&id))));
    assert!(desk.app.has("mail.warning"));
    assert!(desk.app.has("mail.body"));
    desk.picture("offline");
    desk.app.click("mail.dismiss");
    desk.app.press("Ctrl+R");
    assert!(matches!(desk.next(), Request::Draft(_)));
    desk.done(News::Draft(Ok(Editing {
        draft: Draft::default(),
        offline: true,
    })));
    assert!(desk.app.node("mail.draft").name.contains("Offline"));
    desk.app.type_text("Hello");
    desk.app.close("reply");
    let Request::Write {
        revision,
        how: Write::Here,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.done(News::Written(revision, Write::Here, Ok(Receipt::Here)));
    let Request::Write {
        revision,
        text,
        how: Write::Close,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(text.as_ref(), "Hello");
    desk.done(News::Written(
        revision,
        Write::Close,
        Ok(Receipt::HereOnly(Error::Offline)),
    ));
    assert_eq!(desk.app.active_window(), "main");
    assert!(
        desk.app
            .node("mail.warning")
            .name
            .contains("saved on this computer")
    );
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    desk.app.pass(Duration::from_secs(30));
    desk.idle();
}

#[test]
fn closing_mail_waits_for_the_last_edit_and_a_failed_save_keeps_the_text() {
    let mut desk = Desk::inbox();
    desk.reply("", None);
    let text = "A change before closing Mail";
    desk.app.type_text(text);
    let Request::Write {
        revision,
        how: Write::Here,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.app.close("main");
    desk.app.close("reply");
    assert!(!desk.app.has_quit());
    desk.done(News::Written(revision, Write::Here, Ok(Receipt::Here)));
    let Request::Write {
        revision,
        text: latest,
        how: Write::Close,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(latest.as_ref(), text);
    desk.done(News::Written(revision, Write::Close, Err(Error::Storage)));
    assert!(!desk.app.has_quit());
    assert_eq!(desk.app.node("mail.edit").value.as_deref(), Some(text));
    assert!(desk.app.has("mail.reply-error"));
    desk.app.close("main");
    assert!(!desk.app.has_quit());
    let Request::Write {
        revision,
        text: latest,
        how: Write::Close,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(latest.as_ref(), text);
    desk.done(News::Written(
        revision,
        Write::Close,
        Ok(Receipt::HereOnly(Error::Offline)),
    ));
    assert!(desk.app.has_quit());
    desk.idle();
}

#[test]
fn a_close_during_submission_waits_for_gmail_and_never_sends_twice() {
    let mut desk = Desk::inbox();
    desk.reply("Yes", None);
    desk.app.click("mail.send");
    let Request::Write {
        revision,
        how: Write::Send,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.app.close("main");
    desk.app.close("reply");
    desk.app.press("Ctrl+Return");
    assert!(!desk.app.has_quit());
    desk.done(News::Written(revision, Write::Send, Err(Error::Refused)));
    assert!(!desk.app.has_quit());
    assert_eq!(desk.app.node("mail.edit").value.as_deref(), Some("Yes"));
    desk.idle();
    desk.app.click("mail.send");
    let Request::Write {
        revision,
        how: Write::Send,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.done(News::Written(
        revision,
        Write::Send,
        Ok(Receipt::Sent(Sent {
            read_failed: false,
            warning: Some("The draft might still be in Gmail.".into()),
        })),
    ));
    assert_eq!(desk.app.active_window(), "main");
    assert!(desk.app.node("mail.mark").disabled);
    assert!(
        desk.app
            .node("mail.warning")
            .name
            .starts_with("Reply sent.")
    );
    desk.app.pass(Duration::from_secs(30));
    desk.idle();
}

#[test]
fn a_sent_reply_with_unconfirmed_flags_can_still_be_marked_read_without_resending() {
    let mut desk = Desk::inbox();
    desk.reply("Yes", None);
    desk.app.click("mail.send");
    let Request::Write {
        revision,
        how: Write::Send,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.done(News::Written(
        revision,
        Write::Send,
        Ok(Receipt::Sent(Sent {
            read_failed: true,
            warning: Some("Mail couldn't mark the original as read.".into()),
        })),
    ));
    assert_eq!(desk.app.active_window(), "main");
    assert!(
        desk.app
            .node("mail.warning")
            .name
            .starts_with("Reply sent.")
    );
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    desk.app.click("mail.mark");
    let Request::Change(id, Action::Read) = desk.next() else {
        panic!()
    };
    desk.done(News::Change(id, Action::Read, Ok(())));
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Read"));
    desk.idle();
}

#[test]
fn a_real_reply_saves_the_latest_edit_and_only_sends_once() {
    let mut desk = Desk::inbox();
    desk.reply("", None);
    assert!(desk.app.node("mail.send").disabled);
    assert_eq!(
        desk.app.node("mail.original").name,
        "Re: Saturday at the lake"
    );
    desk.app.type_text("Looks good!\nSasha");
    let Request::Write {
        revision,
        how: Write::Here,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.done(News::Written(revision, Write::Here, Ok(Receipt::Here)));
    let Request::Write {
        revision,
        text,
        how: Write::Here,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(text.as_ref(), "Looks good!\nSasha");
    desk.done(News::Written(revision, Write::Here, Ok(Receipt::Here)));
    desk.app.pass(Duration::from_secs(5));
    let Request::Write {
        revision,
        how: Write::Sync,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.done(News::Written(revision, Write::Sync, Ok(Receipt::Synced)));
    assert_eq!(desk.app.node("mail.draft").name, "Draft saved in Gmail");
    desk.app.press("Ctrl+Return");
    let Request::Write {
        revision,
        text,
        letter,
        how: Write::Send,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(text.as_ref(), "Looks good!\nSasha");
    assert_eq!(letter.header.id.account, HOME);
    assert!(desk.app.node("mail.send").disabled);
    desk.app.press("Ctrl+Return");
    desk.app.click("mail.send");
    desk.done(News::Written(
        revision,
        Write::Send,
        Ok(Receipt::Sent(Sent::default())),
    ));
    assert_eq!(desk.app.node("mail.status").name, "Reply sent");
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Read"));
    assert!(desk.app.node("mail.mark").disabled);
    desk.app.pass(Duration::from_secs(30));
    desk.idle();
}

#[test]
fn both_drafts_can_be_compared_and_neither_goes_without_send() {
    let mut desk = Desk::inbox();
    desk.reply("I can make the 8:40.", Some("I'll take a later train."));
    desk.picture("conflict");
    desk.app.resize("reply", 414.0, 256.0);
    assert!(desk.app.has("mail.mine") && desk.app.has("mail.theirs"));
    assert!(!desk.app.has("mail.send"));
    desk.app.click("mail.google");
    assert!(matches!(desk.next(), Request::Choose(_, true)));
    desk.done(News::Draft(Err(Error::Storage)));
    assert!(desk.app.has("mail.reply-error"));
    assert!(desk.app.has("mail.mine") && desk.app.has("mail.theirs"));
    desk.app.click("mail.google");
    assert!(matches!(desk.next(), Request::Choose(_, true)));
    desk.done(News::Draft(Ok(Editing {
        draft: Draft {
            text: "I'll take a later train.".into(),
            conflict: None,
            ..Draft::default()
        },
        offline: false,
    })));
    assert_eq!(
        desk.app.node("mail.edit").value.as_deref(),
        Some("I'll take a later train.")
    );
    desk.app.click("mail.send");
    let Request::Write {
        revision,
        how: Write::Send,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.done(News::Written(revision, Write::Send, Err(Error::Conflict)));
    assert!(matches!(desk.next(), Request::Draft(_)));
    desk.done(News::Draft(Ok(Editing {
        draft: Draft {
            text: "I'll take a later train.".into(),
            conflict: Some("Still coming?".into()),
            ..Draft::default()
        },
        offline: false,
    })));
    assert!(desk.app.has("mail.conflict"));
    desk.app.press("Escape");
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    desk.idle();
}

#[test]
fn refused_send_leaves_text_and_an_uncertain_send_is_never_retried() {
    let mut desk = Desk::inbox();
    desk.reply("See you then.", None);
    for error in [Error::Refused, Error::Unconfirmed] {
        desk.app.click("mail.send");
        let Request::Write {
            revision,
            how: Write::Send,
            ..
        } = desk.next()
        else {
            panic!()
        };
        desk.done(News::Written(revision, Write::Send, Err(error.clone())));
        assert_eq!(desk.app.node("mail.reply-error").name, error.to_string());
        assert_eq!(
            desk.app.node("mail.edit").value.as_deref(),
            Some("See you then.")
        );
        assert_eq!(
            desk.app.node("mail.send").disabled,
            error == Error::Unconfirmed
        );
        desk.app.pass(Duration::from_secs(10));
        desk.idle();
    }
}

#[test]
fn add_replace_and_remove_accounts_without_disturbing_another_inbox() {
    let mut desk = Desk::inbox();
    desk.app.click("mail.file");
    desk.app.click("mail.add");
    assert_eq!(desk.app.active_window(), "login");
    desk.app.press("Escape");
    desk.app.click("mail.file");
    desk.app.click("mail.again");
    assert_eq!(desk.app.node("mail.address").value.as_deref(), Some(HOME));
    assert!(desk.app.node("mail.address").disabled);
    desk.app.press("Escape");
    desk.app.click("mail.file");
    desk.app.click("mail.remove");
    desk.picture("remove");
    desk.app.click("mail.confirm-remove");
    assert!(matches!(desk.next(), Request::Remove(s) if s == HOME));
    desk.done(News::Removed(Err(Error::Keyring)));
    assert!(
        desk.app
            .node("mail.removal.more")
            .name
            .contains("passwords")
    );
    desk.app.click("mail.confirm-remove");
    assert!(matches!(desk.next(), Request::Remove(s) if s == HOME));
    desk.done(News::Removed(Ok(())));
    let Request::Inbox {
        address, ticket, ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(address, WORK);
    assert!(!desk.app.has(FIRST));
    desk.done(News::Inbox(ticket, Ok(Inbox::default())));
    desk.picture("empty");
    assert_eq!(desk.app.node("mail.empty.what").name, "Your inbox is empty");
}

#[test]
fn a_google_login_uses_the_browser_and_can_switch_to_an_app_password() {
    let mut desk = Desk::open(&[], true);
    assert!(desk.app.has("mail.password"));
    desk.app.type_text(HOME);
    desk.app.click("mail.use-other");
    desk.picture("google");
    desk.app.press("Return");
    assert!(matches!(desk.next(), Request::Add(address, None) if address == HOME));
    desk.done(News::Added(Err(Error::SignIn.to_string())));
    assert!(desk.app.has("mail.account-error"));
    desk.app.click("mail.use-other");
    assert!(desk.app.has("mail.password"));
    assert_eq!(desk.app.node("mail.address").value.as_deref(), Some(HOME));
    desk.app.click("mail.passwords");
    assert!(matches!(desk.next(), Request::PasswordPage));
    desk.done(News::PasswordPage(false));
    desk.picture("browser-error");
    desk.app.press("Escape");
    desk.picture("welcome");
    desk.app.click("mail.start");
    assert_eq!(desk.app.active_window(), "login");
}

#[test]
fn a_long_message_scrolls_and_new_mail_starts_at_the_top_at_each_scale() {
    let mut desk = Desk::open(&[HOME], false);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    let mut inbox = letters(HOME);
    let h = &mut inbox.messages[0];
    h.subject = "A long subject: 東京からのお知らせ, with a proposal for tomorrow".repeat(5);
    h.sender = "An unusual name with an extremely long address".repeat(3);
    let header = h.clone();
    let id = header.id.clone();
    desk.done(News::Inbox(ticket, Ok(inbox)));
    assert!(matches!(desk.next(), Request::Preview(_)));
    let message = Message {
        header,
        body: format!(
            "At the beginning.\n{}The end.",
            "A delivery of books for the library.\n".repeat(1500)
        ),
        attachments: vec!["a long filename for the attachment to this note.pdf".repeat(6)],
        ..Message::default()
    };
    desk.done(News::Preview(id, Ok(Letter::new(message))));
    assert!(desk.app.node("mail.reply").disabled);
    for scale in [1.0, 1.25, 1.5, 2.0] {
        desk.app.set_scale(scale);
        desk.app.resize("main", 1310.0, 634.0);
        if scale == 1.0 {
            desk.picture("wide");
        }
        desk.app.scroll("mail.body", 100_000.0);
        desk.app.resize("main", 532.0, 256.0);
        desk.app.scroll("mail.body", -100_000.0);
    }
    desk.picture("small");
    desk.app.click("mail.letter.42.99");
    desk.deliver();
    assert!(
        desk.app
            .node("mail.body")
            .value
            .as_deref()
            .unwrap()
            .starts_with("Hi Sasha")
    );
    desk.app.click("mail.body");
    desk.app.press("Ctrl+A");
    desk.app.press("Ctrl+C");
    assert!(desk.app.clipboard().contains("The forecast"));
    desk.app.type_text("No changes");
    assert!(
        desk.app
            .node("mail.body")
            .value
            .as_deref()
            .unwrap()
            .starts_with("Hi Sasha")
    );
    desk.idle();
}

#[test]
fn idle_and_the_five_minute_check_coalesce_without_changing_the_open_message() {
    let mut desk = Desk::inbox();
    desk.app.pass(Duration::from_secs(299));
    desk.tell.send(Msg::Changed(WORK.into()));
    desk.app.settle();
    desk.idle();
    desk.app.pass(Duration::from_secs(1));
    let Request::Inbox {
        address,
        ticket,
        cached: false,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(address, HOME);
    for _ in 0..3 {
        desk.tell.send(Msg::Changed(HOME.into()));
    }
    desk.app.settle();
    desk.idle();
    let mut inbox = letters(HOME);
    let mut new = inbox.messages[0].clone();
    new.id.uid += 1;
    new.subject = "New arrival".into();
    inbox.messages.insert(0, new);
    desk.done(News::Inbox(ticket, Ok(inbox.clone())));
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(inbox)));
    assert!(desk.app.node(FIRST).selected);
    assert_eq!(desk.app.node("mail.subject").name, "Saturday at the lake");
    desk.idle();
    desk.tell.send(Msg::Changed(HOME.into()));
    desk.app.settle();
    assert!(matches!(desk.next(), Request::Inbox { address, .. } if address == HOME));
}

#[test]
fn undo_is_available_only_after_a_confirmed_move_and_refreshes_the_original_account() {
    let mut desk = Desk::inbox();
    desk.app.click("mail.spam");
    let Request::Change(original, Action::Spam) = desk.next() else {
        panic!()
    };
    assert!(!desk.app.has("mail.undo"));
    desk.done(News::Change(original.clone(), Action::Spam, Ok(())));
    desk.deliver();
    assert!(desk.app.has("mail.undo"));
    desk.app.click("mail.undo");
    assert!(matches!(desk.next(), Request::Change(ref id, Action::Undo) if *id == original));
    desk.done(News::Change(original, Action::Undo, Ok(())));
    assert!(!desk.app.has("mail.undo"));
    let Request::Inbox {
        address, ticket, ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(address, HOME);
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    assert!(desk.app.has(FIRST));
}

#[test]
fn reply_all_displays_the_people_and_sends_the_edited_list() {
    let mut desk = Desk::open(&[HOME], false);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    let Request::Preview(id) = desk.next() else {
        panic!()
    };
    let mut letter = example(&id);
    let message = std::sync::Arc::make_mut(&mut letter.message);
    message.addresses.to = format!("{HOME}, guest@example.org");
    message.addresses.cc = "other@example.org".into();
    desk.done(News::Preview(id, Ok(letter)));
    desk.app.press("Ctrl+Shift+R");
    assert!(matches!(desk.next(), Request::Draft(_)));
    desk.done(News::Draft(Ok(Editing {
        draft: Draft::default(),
        offline: false,
    })));
    assert_eq!(
        desk.app.node("mail.recipient").value.as_deref(),
        Some("vera.morozova@example.org, guest@example.org")
    );
    assert_eq!(
        desk.app.node("mail.cc").value.as_deref(),
        Some("other@example.org")
    );
    desk.app.type_text("Agreed");
    desk.app.click("mail.cc");
    desk.app.press("Ctrl+A");
    desk.app.type_text("invalid");
    assert!(desk.app.node("mail.send").disabled);
    desk.app.press("Ctrl+A");
    desk.app.type_text("added@example.org");
    desk.picture("reply-all");
    desk.app.click("mail.send");
    let Request::Write {
        revision,
        how: Write::Here,
        ..
    } = desk.next()
    else {
        panic!()
    };
    desk.done(News::Written(revision, Write::Here, Ok(Receipt::Here)));
    let Request::Write {
        people,
        how: Write::Send,
        text,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(people.cc, "added@example.org");
    assert_eq!(people.to, "vera.morozova@example.org, guest@example.org");
    assert_eq!(text.as_ref(), "Agreed");
}

#[test]
fn the_message_header_shows_who_received_it_and_only_open_requests_an_attachment() {
    let mut desk = Desk::open(&[HOME], false);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    let Request::Preview(id) = desk.next() else {
        panic!()
    };
    let mut letter = example(&id);
    let message = std::sync::Arc::make_mut(&mut letter.message);
    message.addresses.to = HOME.into();
    message.addresses.cc = "Guest@example.org".into();
    message.attachments = vec!["notes.txt".into(), "photo.png".into()];
    desk.done(News::Preview(id.clone(), Ok(letter)));
    assert_eq!(desk.app.node("mail.to").name, HOME);
    assert_eq!(desk.app.node("mail.copy").name, "Guest@example.org");
    desk.picture("attachments");
    desk.app.resize("main", 532.0, 256.0);
    desk.app.click("mail.attachments");
    desk.app.click("mail.attachments.1");
    desk.idle();
    desk.app.click("mail.open-attachment");
    assert!(matches!(desk.next(), Request::Attachment(ref got, 1) if *got == id));
    desk.done(News::Attachment(id, Err(Error::UnsupportedAttachment)));
    assert!(desk.app.has("mail.warning"));
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
}

#[test]
fn offline_formatting_starts_on_preview_and_falls_back_to_plain_text_if_isolation_fails() {
    let mut desk = Desk::open(&[HOME], false);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    let Request::Preview(id) = desk.next() else {
        panic!()
    };
    let mut letter = example(&id);
    let message = std::sync::Arc::make_mut(&mut letter.message);
    message.addresses.to = HOME.into();
    message.html = Some("<h1>News</h1>".into());
    desk.done(News::Preview(id.clone(), Ok(letter)));
    assert!(desk.app.has("mail.body"));
    assert!(!desk.app.has("pictures.get"));
    let Request::Render(ticket, html, pane, images) = desk.next() else {
        panic!()
    };
    assert!(images.is_empty());
    assert_eq!(html.as_ref(), "<h1>News</h1>");
    let width = pane.width;
    assert!(width > 200);
    desk.done(News::Rendered(ticket, Err(Error::Render)));
    assert!(desk.app.has("mail.warning"));
    assert!(desk.app.has("mail.body"));
    desk.app.click("mail.message");
    desk.app.click("mail.once");
    let Request::Render(ticket, ..) = desk.next() else {
        panic!()
    };
    let picture = doma_toolkit::Picture {
        width,
        height: 5000,
        pixels: vec![[255; 4]; width as usize * 5000].into(),
    };
    desk.done(News::Rendered(ticket, Ok((picture, Vec::new()))));
    assert!(desk.app.has("mail.pixels"));
    assert!(!desk.app.has("mail.render"));
    desk.app.scroll("mail.formatted", 500.0);
    desk.app.click("mail.message");
    assert_eq!(desk.app.node("mail.once").name, "Show plain text");
    desk.app.click("mail.once");
    assert!(!desk.app.has("pictures.get"));
    assert!(desk.app.has("mail.body"));
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    desk.idle();
}

fn profile_desk() -> (Desk, mpsc::Receiver<doma_profile::MailSettings>) {
    profile_desk_checking(|_, _| {})
}

fn profile_desk_checking(
    check: fn(&str, &doma_profile::MailSettings),
) -> (Desk, mpsc::Receiver<doma_profile::MailSettings>) {
    let (send, requests) = mpsc::channel();
    let (pictures, downloads) = mpsc::channel();
    let (save, stored) = mpsc::channel();
    let cell = Rc::new(RefCell::new(None));
    let share = cell.clone();
    let old_session = serde_json::json!({ "app": { "account": 0, "width": 222 } });
    let app = Harness::with(APP, 1., old_session, vec![], move |start, cx| {
        *share.borrow_mut() = Some(cx.sender());
        let mut window = Window::start(start, send.clone());
        window.downloads = Some(pictures.clone());
        let save = save.clone();
        window.prefs.save = Box::new(move |_, target, before, settings| {
            check(&target, &before);
            save.send(settings).unwrap();
        });
        window
    });
    let desk = Desk {
        app,
        downloads,
        requests,
        tell: cell.take().unwrap(),
    };
    desk.idle();
    (desk, stored)
}

fn choices() -> doma_profile::MailSettings {
    doma_profile::MailSettings {
        accounts: vec![HOME.into(), WORK.into()],
        selected: Some(WORK.into()),
        width: Some(361.),
        render: [(HOME.into(), vec!["vera.morozova@example.org".into()])].into(),
        pictures: Default::default(),
        logos: Vec::new(),
    }
}

impl Desk {
    fn notify(&mut self, message: Msg) {
        self.tell.send(message);
        self.app.settle();
    }

    fn profile(&mut self, settings: doma_profile::MailSettings) {
        self.notify(Msg::Profile(String::new(), settings.clone()));
        let Request::Profile(accounts) = self.next() else {
            panic!("did not open the chosen profile")
        };
        assert_eq!(accounts, settings.accounts);
        self.done(News::Open(Ok((accounts, false))));
    }

    fn html(&mut self, account: &str) -> Id {
        self.with_links(account, &[])
    }

    fn with_links(&mut self, account: &str, links: &[&str]) -> Id {
        let Request::Inbox {
            address, ticket, ..
        } = self.next()
        else {
            panic!()
        };
        assert_eq!(address, account);
        self.done(News::Inbox(ticket, Ok(letters(account))));
        let Request::Preview(id) = self.next() else {
            panic!()
        };
        let mut letter = example(&id);
        std::sync::Arc::make_mut(&mut letter.message).html = Some("<b>Hello</b>".into());
        self.done(News::Preview(id.clone(), Ok(letter)));
        self.frame(links, 0);
        id
    }

    fn frame(&mut self, links: &[&str], loaded: usize) {
        let Request::Render(ticket, _, pane, images) = self.next() else {
            panic!()
        };
        assert_eq!(images.len(), loaded);
        self.done(News::Rendered(
            ticket,
            Ok((
                test_picture(pane.width),
                links.iter().map(|s| s.to_string()).collect(),
            )),
        ));
    }
}

fn test_picture(width: u32) -> doma_toolkit::Picture {
    doma_toolkit::Picture {
        width,
        height: 30,
        pixels: vec![[255; 4]; width as usize * 30].into(),
    }
}

#[test]
fn a_profile_restores_the_address_and_its_own_render_list_without_echoing_changes() {
    let (mut desk, stored) = profile_desk();
    let settings = choices();
    desk.profile(settings.clone());
    assert_eq!(desk.app.node("mail.account").value.as_deref(), Some(WORK));
    desk.html(WORK);
    desk.idle();
    desk.notify(Msg::Profile(String::new(), settings.clone()));
    desk.idle();
    assert!(stored.try_recv().is_err());
    desk.app.click("mail.account");
    desk.app.click("mail.account.0");
    let change = stored.try_recv().unwrap();
    assert_eq!(change.selected.as_deref(), Some(HOME));
    assert_eq!(change.accounts, settings.accounts);
    assert_eq!(change.width, Some(361.));
    assert_eq!(change.render, settings.render);
    assert!(!serde_json::to_string(&change).unwrap().contains("Saturday"));
    desk.notify(Msg::Profile(String::new(), change));
    desk.notify(Msg::Stored(true));
    desk.with_links(HOME, &["https://pictures.example.org/photo"]);
    assert!(desk.app.has("mail.pixels"));
    assert!(desk.app.has("pictures.get"));
    assert!(desk.downloads.try_recv().is_err());
    desk.idle();
    desk.profile(Default::default());
    assert!(desk.app.has("mail.sign-in"));
    assert!(!desk.app.has("mail.body"));
    assert!(stored.try_recv().is_err());
    desk.profile(settings);
    desk.html(WORK);
    desk.idle();
}

#[test]
fn identical_mail_choices_on_another_computer_still_replace_the_write_target() {
    let (mut desk, saved) = profile_desk_checking(|target, before| {
        assert_eq!(target, "other");
        assert_eq!(before, &choices());
    });
    desk.profile(choices());
    desk.html(WORK);
    desk.notify(Msg::Profile("other".into(), choices()));
    desk.idle();
    assert!(saved.try_recv().is_err());
    desk.app.click("mail.account");
    desk.app.click("mail.account.0");
    assert_eq!(saved.try_recv().unwrap().selected.as_deref(), Some(HOME));
}

#[test]
fn changing_profiles_does_not_lose_an_open_reply_or_adopt_a_late_preview() {
    let (mut desk, stored) = profile_desk();
    let mut settings = choices();
    settings.selected = Some(HOME.into());
    settings.render.clear();
    desk.profile(settings.clone());
    desk.html(HOME);
    desk.reply("my unfinished draft", None);
    desk.notify(Msg::Profile(String::new(), Default::default()));
    assert!(desk.app.has("mail.edit"));
    desk.idle();
    desk.app.click("mail.close-reply");
    let Request::Write {
        how: Write::Close,
        ref letter,
        revision,
        ..
    } = desk.next()
    else {
        panic!()
    };
    assert_eq!(letter.header.id.account, HOME);
    desk.done(News::Written(revision, Write::Close, Ok(Receipt::Synced)));
    assert!(matches!(desk.next(), Request::Profile(ref accounts) if accounts.is_empty()));
    desk.done(News::Open(Ok((vec![], false))));
    desk.profile(settings);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    let Request::Preview(stale) = desk.next() else {
        panic!()
    };
    desk.notify(Msg::Profile(String::new(), Default::default()));
    assert!(!desk.app.has("mail.subject"));
    desk.done(News::Preview(stale.clone(), Ok(example(&stale))));
    assert!(!desk.app.has("mail.body"));
    assert!(matches!(desk.next(), Request::Profile(ref accounts) if accounts.is_empty()));
    assert!(stored.try_recv().is_err());
}

#[test]
fn account_changes_are_serialized_and_a_failed_save_is_visible() {
    let (mut desk, stored) = profile_desk();
    let mut settings = choices();
    settings.render.clear();
    settings.width = None;
    desk.profile(settings);
    desk.html(WORK);
    desk.app.click("mail.account");
    desk.app.click("mail.account.0");
    let mut first = stored.try_recv().unwrap();
    desk.html(HOME);
    desk.app.click("mail.account");
    desk.app.click("mail.account.1");
    desk.html(WORK);
    assert!(stored.try_recv().is_err());
    // The writer saves only the change of account, leaving the profile's
    // implicit default width alone. Its echo must not discard the next edit.
    first.width = None;
    desk.notify(Msg::Profile(String::new(), first));
    desk.notify(Msg::Stored(true));
    assert_eq!(stored.try_recv().unwrap().selected.as_deref(), Some(WORK));
    desk.app.close("main");
    assert!(!desk.app.has_quit());
    desk.notify(Msg::Stored(false));
    assert!(!desk.app.has_quit());
    assert!(desk.app.node("mail.warning").name.contains("profile"));
}

#[test]
fn a_failed_profile_read_never_falls_back_to_the_previous_inbox() {
    let (mut desk, stored) = profile_desk();
    desk.notify(Msg::ProfileUnavailable);
    assert!(desk.app.has("mail.failed"));
    assert!(desk.app.saved()["app"].is_null());
    desk.idle();
    assert!(stored.try_recv().is_err());
}

#[test]
fn removing_an_account_removes_its_senders_and_signing_in_never_exports_a_password() {
    let (mut desk, stored) = profile_desk();
    let mut profile = choices();
    profile.selected = Some(HOME.into());
    desk.profile(profile);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(Inbox::default())));
    desk.app.click("mail.file");
    desk.app.click("mail.remove");
    desk.app.click("mail.confirm-remove");
    assert!(matches!(desk.next(), Request::Remove(ref a) if a == HOME));
    desk.done(News::Removed(Ok(())));
    let saved = stored.try_recv().unwrap();
    assert_eq!(saved.accounts, [WORK]);
    assert!(saved.render.is_empty());
    desk.notify(Msg::Stored(true));
    desk.html(WORK);
    desk.app.click("mail.file");
    desk.app.click("mail.add");
    desk.app.type_text(HOME);
    desk.app.click("mail.password");
    desk.app.type_text("abcd abcd abcd abcd");
    desk.app.click("mail.sign-in");
    assert!(matches!(desk.next(), Request::Add(_, Some(_))));
    desk.done(News::Added(Ok(HOME.into())));
    let saved = stored.try_recv().unwrap();
    assert_eq!(saved.accounts, [WORK, HOME]);
    assert_eq!(saved.selected.as_deref(), Some(HOME));
    assert!(saved.render.is_empty());
    assert!(!serde_json::to_string(&saved).unwrap().contains("abcd"));
    assert!(desk.app.saved()["app"].is_null());
}

#[test]
fn a_late_account_notification_cannot_undo_a_newer_confirmed_choice() {
    let (mut desk, stored) = profile_desk();
    let mut settings = choices();
    settings.render.clear();
    desk.profile(settings);
    desk.html(WORK);
    desk.app.click("mail.account");
    desk.app.click("mail.account.0");
    let first = stored.try_recv().unwrap();
    desk.html(HOME);
    desk.app.click("mail.account");
    desk.app.click("mail.account.1");
    desk.html(WORK);

    // The profile observer and the save completion run on separate connections.
    // The first change can reach the observer after the next save has begun.
    desk.notify(Msg::Stored(true));
    let second = stored.try_recv().unwrap();
    desk.notify(Msg::Profile(String::new(), first));
    desk.notify(Msg::Profile(String::new(), second));
    desk.notify(Msg::Stored(true));
    assert_eq!(desk.app.node("mail.account").value.as_deref(), Some(WORK));
    desk.idle();
}

const LINKS: [&str; 2] = [
    "https://images.example.org/banner?private-id=secret",
    "https://cdn.example.org/harbor.png",
];

impl Desk {
    fn downloaded(&mut self, ticket: u64, image: Option<&str>, last: bool) {
        self.notify(Msg::Picture(crate::app::pictures::Update {
            ticket,
            image: image.map(|url| (url.to_owned(), test_picture(12))),
            last,
        }));
    }
}

#[test]
fn only_confirmed_images_load_and_a_partial_retry_requests_only_the_missing_link() {
    let (mut desk, saved) = profile_desk();
    desk.profile(choices());
    desk.with_links(
        WORK,
        &[
            LINKS[0],
            LINKS[1],
            LINKS[0],
            "file:///opt/read",
            "https://127.0.0.1/a",
        ],
    );
    assert!(desk.app.has("mail.pixels"));
    assert!(!desk.app.has("mail.render"));
    let before = desk.app.node("mail.formatted").bounds.y;
    desk.app.click("pictures.get");
    assert_eq!(desk.app.parent_of("pictures").as_deref(), Some("main"));
    assert_eq!(desk.app.node("pictures.host.0").name, "images.example.org");
    assert_eq!(desk.app.node("pictures.host.1").name, "cdn.example.org");
    assert!(!desk.app.has("pictures.host.2"));
    assert_eq!(desk.app.node("pictures.only").checked, Some(true));
    assert_eq!(desk.app.node("pictures.remember").checked, Some(false));
    desk.app.click("pictures.remember");
    desk.app.click("pictures.cancel");
    assert!(desk.downloads.try_recv().is_err());
    assert!(saved.try_recv().is_err());
    desk.app.click("pictures.get");
    assert_eq!(desk.app.node("pictures.only").checked, Some(true));
    desk.app.click("pictures.allow");
    assert!(saved.try_recv().is_err());
    let batch = desk.downloads.try_recv().unwrap();
    assert_eq!(batch.urls, LINKS);
    assert!(desk.app.has("pictures.percent"));
    desk.downloaded(batch.ticket, Some(LINKS[0]), false);
    desk.frame(&LINKS, 1);
    assert_eq!(
        desk.app.node("pictures.percent").value.as_deref(),
        Some("50 %")
    );
    desk.downloaded(batch.ticket, None, true);
    assert!(desk.app.has("pictures.retry"));
    desk.app.click("pictures.retry");
    let retry = desk.downloads.try_recv().unwrap();
    assert_eq!(retry.urls, [LINKS[1]]);
    desk.downloaded(retry.ticket, Some(LINKS[1]), true);
    desk.frame(&LINKS, 2);
    assert!(!desk.app.has("pictures.get"));
    assert!(!desk.app.has("pictures.cancel"));
    assert!(desk.app.node("mail.formatted").bounds.y < before);
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    desk.idle();
}

#[test]
fn remembering_pictures_is_per_account_and_revoking_it_cancels_the_current_request() {
    let (mut desk, saved) = profile_desk();
    desk.profile(choices());
    desk.with_links(WORK, &LINKS);
    desk.app.click("pictures.get");
    desk.app.click("pictures.remember");
    desk.app.click("pictures.allow");
    let changed = saved.try_recv().unwrap();
    assert_eq!(changed.pictures.len(), 1);
    assert_eq!(changed.pictures[WORK], ["vera.morozova@example.org"]);
    assert!(
        !serde_json::to_string(&changed)
            .unwrap()
            .contains("private-id")
    );
    desk.notify(Msg::Stored(true));
    let batch = desk.downloads.try_recv().unwrap();
    desk.app.click("mail.account");
    desk.app.click("mail.account.0");
    assert!(batch.stop.cancelled());
    desk.with_links(HOME, &LINKS);
    assert!(desk.downloads.try_recv().is_err());
    assert!(desk.app.has("pictures.get"));
    desk.downloaded(batch.ticket, Some(LINKS[0]), true);
    desk.idle();
    saved.try_recv().unwrap();
    desk.notify(Msg::Stored(true));
    desk.app.click("mail.account");
    desk.app.click("mail.account.1");
    desk.with_links(WORK, &LINKS);
    saved.try_recv().unwrap();
    desk.notify(Msg::Stored(true));
    let auto = desk.downloads.try_recv().unwrap();
    desk.app.click("mail.message");
    assert_eq!(
        desk.app.node("pictures.always").name,
        "Always get pictures from vera.morozova@example.org"
    );
    desk.app.click("pictures.always");
    assert!(saved.try_recv().unwrap().pictures.is_empty());
    assert!(auto.stop.cancelled());
    desk.downloaded(auto.ticket, Some(LINKS[0]), true);
    assert!(desk.app.has("pictures.get"));
    desk.idle();
}

#[test]
fn cancelling_pictures_ignores_late_downloads_and_a_profile_change_dismisses_the_question() {
    let (mut desk, saved) = profile_desk();
    desk.profile(choices());
    desk.with_links(WORK, &LINKS);
    desk.app.resize("main", 532., 256.);
    desk.frame(&LINKS, 0);
    desk.app.click("pictures.get");
    desk.app.click("pictures.allow");
    let batch = desk.downloads.try_recv().unwrap();
    desk.app.click("pictures.cancel");
    assert!(batch.stop.cancelled());
    assert!(desk.app.has("pictures.get"));
    desk.downloaded(batch.ticket, Some(LINKS[0]), true);
    desk.idle();
    desk.app.click("pictures.get");
    desk.notify(Msg::Profile(String::new(), Default::default()));
    assert!(!desk.app.has("pictures.allow"));
    assert!(matches!(desk.next(), Request::Profile(accounts) if accounts.is_empty()));
    assert!(desk.downloads.try_recv().is_err());
    assert!(saved.try_recv().is_err());
}

/// Leave only Gmail and the HTTP transport out of this reading-pane test.
/// The anonymous PNG, picture reader, formatting process and UI are real.
#[test]
fn the_newsletter_stays_visible_before_and_after_loading_its_pictures() {
    use crate::{app::pictures::Update, fetch};
    use rustix::fs::{MemfdFlags, memfd_create};
    use std::os::fd::AsRawFd;
    use ureq::{Body, http::Response};

    fn compose(desk: &mut Desk, loaded: usize) -> doma_toolkit::Picture {
        let Request::Render(ticket, html, pane, images) = desk.next() else {
            panic!("expected the renderer to draw the newsletter")
        };
        assert_eq!(images.len(), loaded);
        let program = std::env::var_os("DOMA_MAIL_RENDERER")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_exe().unwrap());
        let frame = crate::render::render(&program, &html, pane, &images).unwrap();
        assert_eq!(frame.1.len(), 4);
        let picture = frame.0.clone();
        desk.done(News::Rendered(ticket, Ok(frame)));
        picture
    }

    let (mut desk, saved) = profile_desk();
    let mut settings = choices();
    settings.selected = Some(HOME.into());
    settings.width = Some(302.);
    desk.profile(settings);
    desk.app.resize("main", 944., 610.);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    let mut inbox = letters(HOME);
    let header = &mut inbox.messages[0];
    header.sender = "Lakeside Prints".into();
    header.from = "news@lakeside.example".into();
    header.subject = "New prints for the winter".into();
    let header = header.clone();
    desk.done(News::Inbox(ticket, Ok(inbox)));
    let Request::Preview(id) = desk.next() else {
        panic!()
    };
    let message = Message {
        header,
        body: "Four new prints are in the shop today.".into(),
        html: Some(concat!(
            "<h1>Lakeside Prints</h1>",
            "<img alt='The harbor at five, our print of the month' src='https://images.lakeside.example/harbor'>",
            "<h2>New prints for the winter</h2>",
            "<p>The lake is frozen and the harbor is quiet, so we stayed in and printed. ",
            "<b>Three new views</b> are in the shop from today.</p>",
            "<table><tr><td><img alt='The lake from above' src='https://cdn.shopfront.example/lake'></td>",
            "<td><img alt='The meadow in May' src='https://cdn.shopfront.example/meadow'></td>",
            "<td><img alt='Dunes in the wind' src='https://cdn.shopfront.example/dunes'></td></tr></table>",
            "<p>Each print is signed by hand at our studio by the pier.</p>",
        ).into()),
        ..Message::default()
    };
    desk.done(News::Preview(id, Ok(Letter::new(message))));
    let blocked = compose(&mut desk, 0);
    let before = desk.app.picture();
    // Look for an actual row of heading glyphs in the window, not just a
    // nonempty bitmap in the helper or a visible Get pictures button.
    let heading = blocked
        .pixels
        .chunks_exact(blocked.width as usize)
        .find(|line| line.iter().filter(|p| p[0] < 80).count() >= 20)
        .unwrap();
    let visible = |picture: &doma_toolkit::Picture| {
        picture
            .pixels
            .windows(heading.len())
            .any(|row| row == heading)
    };
    assert!(visible(&before));
    desk.picture("pictures-before");
    assert!(desk.downloads.try_recv().is_err());
    desk.app.click("pictures.get");
    assert_eq!(
        desk.app.node("pictures.host.0").name,
        "images.lakeside.example"
    );
    assert_eq!(
        desk.app.node("pictures.host.1").name,
        "cdn.shopfront.example"
    );
    assert_eq!(desk.app.node("pictures.only").checked, Some(true));
    desk.picture("pictures-confirm");
    assert!(desk.downloads.try_recv().is_err());
    desk.app.click("pictures.allow");
    let batch = desk.downloads.try_recv().unwrap();
    assert_eq!(batch.urls.len(), 4);
    assert!(saved.try_recv().is_err());
    doma_picture_reader::testing::read_here("fetch::tests::reader");
    let mut banner = None;
    for (index, url) in batch.urls.iter().enumerate() {
        let name = url.rsplit('/').next().unwrap();
        let (width, height) = if index == 0 {
            (blocked.width, 144)
        } else {
            (240, 120)
        };
        let source = doma_look::LookPlace::built_in()
            .wallpaper(name, width, height)
            .unwrap();
        let file = memfd_create("newsletter", MemfdFlags::CLOEXEC).unwrap();
        let path = format!("/proc/self/fd/{}", file.as_raw_fd());
        doma_toolkit::write_png(&source, &path).unwrap();
        let body = Body::builder()
            .mime_type("image/png")
            .data(std::fs::read(path).unwrap());
        let image = fetch::decode(Response::new(body), &batch.stop).unwrap();
        assert_eq!(image, source);
        if index == 0 {
            banner = Some(image.clone());
        }
        desk.notify(Msg::Picture(Update {
            ticket: batch.ticket,
            image: Some((url.clone(), image)),
            last: index == 3,
        }));
        compose(&mut desk, index + 1);
        if index == 1 {
            desk.picture("pictures-loading");
        }
    }
    assert!(!desk.app.has("pictures.get"));
    assert!(!desk.app.has("pictures.cancel"));
    assert!(!desk.app.has("pictures.retry"));
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    let loaded = desk.app.picture();
    assert!(visible(&loaded));
    let banner = banner.unwrap();
    let stripe = &banner.pixels[64 * banner.width as usize..65 * banner.width as usize];
    assert!(!before.pixels.windows(stripe.len()).any(|row| row == stripe));
    assert!(loaded.pixels.windows(stripe.len()).any(|row| row == stripe));
    desk.picture("pictures-loaded");
    desk.idle();
}

#[test]
fn resizing_while_formatting_only_draws_the_latest_width_and_scale() {
    let (mut desk, _) = profile_desk();
    desk.profile(choices());
    desk.html(WORK);
    desk.app.resize("main", 800., 420.);
    let Request::Render(ticket, _, first, _) = desk.next() else {
        panic!()
    };
    desk.app.resize("main", 790., 420.);
    desk.app.set_scale(2.);
    desk.app.resize("main", 760., 420.);
    desk.idle();
    // Even a failed render for an obsolete size cannot dismiss the preview.
    desk.done(News::Rendered(ticket, Err(Error::Render)));
    assert!(!desk.app.has("mail.warning"));
    let Request::Render(ticket, _, last, _) = desk.next() else {
        panic!()
    };
    assert_eq!(last.scale, 2.);
    assert_eq!(last.width, (first.width - 40) * 2);
    desk.done(News::Rendered(
        ticket,
        Ok((test_picture(last.width), vec![])),
    ));
    desk.app.resize("main", 760., 360.);
    desk.idle();
}

#[test]
fn a_formatted_receipt_uses_the_reading_panes_scale_and_keeps_the_plain_address() {
    let destination = format!(
        "https://dispatch.example/receipt/{}",
        "birch-press-".repeat(24)
    );
    let html = format!(
        "<center><a href='https://birch.example'><img alt='Birch Press' width='1' height='1' src='https://assets.example/dot'></a>\
        <h1>Birch Press</h1><p>Thank you for your order.</p>\
        <h2>Payment received</h2><p><b>$24.00</b><br>29 December 2026</p>\
        <p>Field notes, set of three<br>Order 0149</p>\
        <p><a href='{destination}'>Download receipt</a></p>\
        <p>Questions? Write to shop@birch.example.</p></center>"
    );
    let mut desk = Desk::open(&[HOME], false);
    desk.app.set_scale(2.);
    desk.app.resize("main", 908., 558.);
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    let mut inbox = letters(HOME);
    let header = &mut inbox.messages[0];
    header.sender = "Birch Press".into();
    header.from = "shop@birch.example".into();
    header.subject = "Your receipt from Birch Press".into();
    let header = header.clone();
    desk.done(News::Inbox(ticket, Ok(inbox)));
    let Request::Preview(id) = desk.next() else {
        panic!()
    };
    let message = Message {
        header,
        body: format!("Download receipt <{destination}>"),
        html: Some(html.into()),
        ..Message::default()
    };
    desk.done(News::Preview(id, Ok(Letter::new(message))));
    for scale in [2.0, 1.5, 1.0] {
        desk.app.set_scale(scale);
        let Request::Render(ticket, html, pane, images) = desk.next() else {
            panic!()
        };
        assert_eq!(pane.scale, scale);
        let program = std::env::current_exe().unwrap();
        let frame = crate::render::render(&program, &html, pane, &images).unwrap();
        assert!(frame.1.is_empty());
        let picture = frame.0.clone();
        desk.done(News::Rendered(ticket, Ok(frame)));
        desk.picture(&format!("receipt-{}", scale * 100.));
        let port = desk.app.node("mail.formatted").bounds;
        let scroll = doma_toolkit::Look::built_in().size.scroll.width;
        assert!(
            ((port.width as f32 - scroll) * scale - pane.width as f32).abs() <= 1.,
            "scale={scale}, port={}, pane={pane:?}",
            port.width
        );
        let mut ink = picture
            .pixels
            .chunks_exact(pane.width as usize)
            .filter(|row| row.iter().filter(|p| p[0] < 80).count() > 20);
        let shown = |desk: &mut Desk, line: &[[u8; 4]]| {
            desk.app
                .picture()
                .pixels
                .windows(line.len())
                .any(|row| row == line)
        };
        assert!(shown(&mut desk, ink.next().unwrap()));
        if scale == 2. {
            let last = ink.next_back().unwrap();
            desk.app.resize("main", 908., 310.);
            assert!(!shown(&mut desk, last));
            desk.app.scroll("mail.formatted", 10_000.);
            assert!(shown(&mut desk, last));
            desk.app.resize("main", 908., 558.);
        }
        desk.idle();
    }
    desk.app.click("mail.message");
    desk.app.click("mail.once");
    desk.app.click("mail.body");
    desk.app.press("Ctrl+A");
    desk.app.press("Ctrl+C");
    assert!(desk.app.clipboard().contains(&destination));
    desk.app.set_scale(2.);
    desk.idle();
}

#[test]
fn sync_progress_does_not_complete_a_gmail_request_or_open_a_preview() {
    let mut desk = Desk::inbox();
    desk.app.press("F5");
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.app.click("mail.letter.42.99");
    let coverage = doma_mail_core::SearchProgress {
        indexed: 72,
        total: 27_000,
    };
    desk.notify(Msg::Indexed(HOME.into(), Ok(coverage), false));
    desk.notify(Msg::Indexed(WORK.into(), Err(Error::Offline), true));
    desk.idle();
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    desk.deliver();
    assert!(desk.app.node("mail.letter.42.99").selected);
    desk.idle();
}

#[test]
fn picture_cache_reopens_after_one_message_consent_and_only_asks_for_misses() {
    use crate::app::pictures::cached;
    use doma_mail_core::PictureCache;
    use std::sync::Arc;
    let folder = tempfile::tempdir().unwrap();
    let cache = |id: &Id| PictureCache::in_account(folder.path(), id).unwrap();
    let open = |settings, expected| {
        let (mut desk, saved) = profile_desk();
        desk.profile(settings);
        let Request::Inbox { ticket, .. } = desk.next() else {
            panic!()
        };
        desk.done(News::Inbox(ticket, Ok(letters(WORK))));
        let Request::Preview(id) = desk.next() else {
            panic!()
        };
        let mut letter = example(&id);
        Arc::make_mut(&mut letter.message).html =
            Some(format!("<img src='{}'><img src='{}'>", LINKS[0], LINKS[1]).into());
        letter.pictures = cached(&letter.message, &cache(&id));
        desk.done(News::Preview(id, Ok(letter)));
        if expected > 0 {
            assert!(!desk.app.has("pictures.get"));
        }
        desk.frame(&LINKS, expected);
        (desk, saved)
    };
    let mut calls = Vec::new();
    let (mut desk, saved) = open(choices(), 0);
    assert!(desk.downloads.try_recv().is_err());
    desk.app.click("pictures.get");
    desk.app.click("pictures.allow");
    let batch = desk.downloads.try_recv().unwrap();
    let id = batch.message.header.id.clone();
    batch.run(
        Some(cache(&id)),
        |url, _| {
            calls.push(url.to_owned());
            if url == LINKS[1] {
                return Err(std::io::ErrorKind::NotConnected.into());
            }
            Ok((test_picture(12), Some(u64::MAX)))
        },
        |update| desk.notify(Msg::Picture(update)),
    );
    assert_eq!(calls, LINKS);
    desk.frame(&LINKS, 1);
    assert!(desk.app.has("pictures.retry"));
    assert!(saved.try_recv().is_err());
    drop(desk);

    let mut allowed = choices();
    allowed
        .pictures
        .insert(WORK.into(), vec!["vera.morozova@example.org".into()]);
    let (mut revoked, _) = open(allowed.clone(), 1);
    let automatic = revoked.downloads.try_recv().unwrap();
    assert_eq!(automatic.urls, [LINKS[1]]);
    revoked.notify(Msg::Profile("other".into(), choices()));
    assert!(automatic.stop.cancelled());
    revoked.downloaded(automatic.ticket, Some(LINKS[1]), true);
    assert!(revoked.app.has("pictures.get"));
    assert!(revoked.downloads.try_recv().is_err());
    revoked.idle();
    drop(revoked);

    // A fresh window and cache handle have no one-message permission left.
    // One saved image is in the first render. Only the failed site is listed.
    let (mut desk, _) = open(choices(), 1);
    assert!(desk.downloads.try_recv().is_err());
    desk.app.click("pictures.get");
    assert_eq!(desk.app.node("pictures.host.0").name, "cdn.example.org");
    assert!(!desk.app.has("pictures.host.1"));
    desk.app.click("pictures.allow");
    let batch = desk.downloads.try_recv().unwrap();
    assert_eq!(batch.urls, [LINKS[1]]);
    batch.run(
        Some(cache(&id)),
        |url, _| {
            calls.push(url.to_owned());
            Ok((test_picture(14), Some(u64::MAX)))
        },
        |update| desk.notify(Msg::Picture(update)),
    );
    desk.frame(&LINKS, 2);
    assert_eq!(calls, [LINKS[0], LINKS[1], LINKS[1]]);
    drop(desk);

    for settings in [choices(), allowed] {
        let (mut desk, _) = open(settings, 2);
        assert!(!desk.app.has("pictures.get"));
        assert!(!desk.app.has("pictures.retry"));
        assert!(desk.downloads.try_recv().is_err());
        desk.app.click("mail.message");
        desk.app.click("mail.once");
        assert!(!desk.app.has("pictures.get"));
        desk.app.click("mail.message");
        desk.app.click("mail.once");
        desk.frame(&LINKS, 2);
        assert!(desk.downloads.try_recv().is_err());
        desk.idle();
    }
}

#[test]
fn picture_cache_rechecks_before_fetch_and_skips_cancelled_and_nonreusable_results() {
    use crate::app::pictures::Download;
    use doma_mail_core::PictureCache;
    let folder = tempfile::tempdir().unwrap();
    let id = letters(WORK).messages[0].id.clone();
    let mut letter = example(&id);
    std::sync::Arc::make_mut(&mut letter.message).html = Some("<p>Message</p>".into());
    let batch = || Download {
        ticket: 1,
        message: letter.message.clone(),
        stop: Default::default(),
        urls: LINKS.iter().map(|s| s.to_string()).collect(),
        available: 1 << 20,
    };
    let cache = || PictureCache::in_account(folder.path(), &id);
    let mut calls = Vec::new();
    for _ in 0..2 {
        let mut seen = 0;
        batch().run(
            cache(),
            |url, _| {
                calls.push(url.to_owned());
                Ok((test_picture(12), (url == LINKS[0]).then_some(u64::MAX)))
            },
            |update| {
                assert!(update.image.is_some());
                seen += 1;
            },
        );
        assert_eq!(seen, 2);
    }
    assert_eq!(calls, [LINKS[0], LINKS[1], LINKS[1]]);
    let mut cancelled = batch();
    cancelled.urls.remove(0);
    cancelled.run(
        cache(),
        |_, stop| {
            stop.cancel();
            Ok((test_picture(12), Some(u64::MAX)))
        },
        |_| panic!("cancelled download was displayed"),
    );
    assert!(cache().unwrap().picture(LINKS[1], 1 << 20).is_none());
}
