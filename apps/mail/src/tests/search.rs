//! Searching uses a separate queue. No test makes a connection, even for
//! the full trip from an indexed message through the reader to the window.
use super::*;
use crate::worker::search::{Answer, Found, Query, Reader, Work};
use doma_mail_core::{MailIndex, SearchProgress, SearchRecord, SearchState};

const PARTIAL: SearchProgress = SearchProgress {
    indexed: 18_420,
    total: 27_000,
};

fn rows() -> Inbox {
    let mut sample = letters(HOME);
    sample.messages.truncate(3);
    sample.total = 3;
    for header in &mut sample.messages {
        header.id.all_mail = true;
        header.subject = format!("Found {}", header.id.uid);
    }
    sample
}

fn saved(id: &Id) -> Letter {
    let header = rows().messages.into_iter().find(|h| h.id == *id).unwrap();
    Letter::new(Message {
        body: format!("Saved text for {}", id.uid),
        reply_to: header.from.clone(),
        header,
        ..Default::default()
    })
}

fn fixture() -> (Desk, mpsc::Receiver<Work>) {
    let (reader, requests) = Reader::channel();
    let install = RefCell::new(Some(reader));
    let mut desk = Desk::start_with(move |window, _| window.search.reader = install.take());
    desk.done(News::Open(Ok((vec![HOME.into(), WORK.into()], false))));
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    desk.deliver();
    let (ticket, query) = last_query(&requests);
    assert_eq!(query.account, HOME);
    assert!(query.text.is_empty());
    found(&mut desk, ticket, Inbox::default());
    (desk, requests)
}

fn last_query(requests: &mpsc::Receiver<Work>) -> (u64, Query) {
    let Some(Work::Find(ticket, query)) = requests.try_iter().last() else {
        panic!("missing search request")
    };
    (ticket, query)
}

fn found(desk: &mut Desk, ticket: u64, rows: Inbox) {
    desk.notify(Msg::Local(Answer::Found(
        ticket,
        Ok(Found {
            coverage: Some(PARTIAL),
            rows,
        }),
    )));
}

fn read(requests: &mpsc::Receiver<Work>) -> (u64, Id) {
    let Work::Read(ticket, id) = requests.try_recv().unwrap() else {
        panic!("missing local read")
    };
    assert!(id.all_mail);
    (ticket, id)
}

fn deliver(desk: &mut Desk, read: (u64, Id)) {
    let (ticket, id) = read;
    let letter = saved(&id);
    desk.notify(Msg::Local(Answer::Read(ticket, id, Ok(letter))));
}

#[test]
fn search_uses_the_last_edit_and_previews_from_disk_then_restores_the_exact_inbox_position() {
    let (mut desk, requests) = fixture();
    desk.app.resize("main", 712., 382.);
    desk.app.scroll("mail.list", 178.);
    let previous = "mail.letter.42.94";
    desk.app.click(previous);
    desk.deliver();
    let before = desk.app.node(previous).bounds;
    desk.app.press("Ctrl+F");
    assert!(desk.app.node("mail.find").focused);
    desk.app.type_text("from:vera");
    let (old, _) = last_query(&requests);
    desk.app.type_text(" \"train\"");
    let (ticket, query) = last_query(&requests);
    assert_eq!(query.text, "from:vera \"train\"");
    assert!(!query.inbox_only);
    assert_eq!(query.limit, 50);
    assert!(!desk.app.saved().to_string().contains("vera"));
    found(&mut desk, old, rows());
    assert!(!desk.app.has("mail.body"));
    assert!(requests.try_recv().is_err());
    found(&mut desk, ticket, rows());
    assert_eq!(desk.app.node("mail.matches").name, "3 results");
    let first = read(&requests);
    desk.app.press("Down");
    let second = read(&requests);
    deliver(&mut desk, first);
    assert!(!desk.app.has("mail.body"));
    deliver(&mut desk, second);
    assert_eq!(
        desk.app.node("mail.body").value.as_deref(),
        Some("Saved text for 99")
    );
    desk.app.press("Up");
    deliver(&mut desk, read(&requests));
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    assert!(desk.app.node("mail.find").focused);
    desk.app.press("Escape");
    assert_eq!(desk.app.node("mail.find").value.as_deref(), Some(""));
    assert!(desk.app.node("mail.list").focused);
    assert!(desk.app.node(previous).selected);
    assert_eq!(desk.app.node(previous).bounds, before);
    assert!(
        desk.app
            .node("mail.body")
            .value
            .unwrap()
            .contains("Hi Sasha")
    );
    assert!(desk.downloads.try_recv().is_err());
    desk.idle();
}

#[test]
fn search_defers_formatting_a_late_inbox_preview_until_clear() {
    let (mut desk, requests) = fixture();
    desk.app.click("mail.letter.42.99");
    let Request::Preview(id) = desk.next() else {
        panic!()
    };
    desk.app.press("Ctrl+F");
    desk.app.type_text("train");
    let (ticket, _) = last_query(&requests);
    found(&mut desk, ticket, rows());
    deliver(&mut desk, read(&requests));
    let mut letter = example(&id);
    std::sync::Arc::make_mut(&mut letter.message).html = Some("<b>Inbox</b>".into());
    desk.done(News::Preview(id, Ok(letter)));
    assert_eq!(desk.app.node("mail.subject").name, "Found 100");
    desk.idle();
    assert!(desk.downloads.try_recv().is_err());

    desk.app.click("mail.clear");
    desk.frame(&["https://example.org/photo"], 0);
    assert!(desk.app.has("mail.formatted"));
    assert!(desk.app.has("pictures.get"));
    assert!(desk.downloads.try_recv().is_err());
    desk.idle();
}

#[test]
fn search_changes_scope_updates_partial_results_and_ignores_late_answers_across_accounts() {
    let (mut desk, requests) = fixture();
    desk.app.press("Ctrl+F");
    desk.app.type_text("travel");
    let (first, _) = last_query(&requests);
    desk.app.click("mail.scope");
    desk.app.click("mail.scope.1");
    let (current, query) = last_query(&requests);
    assert!(query.inbox_only);
    found(&mut desk, first, rows());
    found(&mut desk, current, Inbox::default());
    assert_eq!(
        desk.app.node("mail.empty.what").name,
        "No results in saved messages"
    );
    desk.notify(Msg::Indexed(HOME.into(), Ok(PARTIAL), false));
    assert!(
        desk.app
            .node("mail.status")
            .name
            .contains("18,420 of 27,000")
    );
    let (fresh, query) = last_query(&requests);
    assert_eq!(query.text, "travel");
    found(&mut desk, fresh, rows());
    let preview = read(&requests);
    desk.notify(Msg::Indexed(HOME.into(), Ok(PARTIAL), false));
    let (late, _) = last_query(&requests);
    desk.notify(Msg::Indexed(HOME.into(), Err(Error::Offline), true));
    assert_eq!(
        desk.app.node("mail.status").name,
        "Offline. 18,420 of 27,000 messages available to search."
    );
    desk.app.click("mail.account");
    desk.app.click("mail.account.1");
    let (new, query) = last_query(&requests);
    assert_eq!(query.account, WORK);
    assert!(query.text.is_empty());
    assert!(!query.inbox_only);
    found(&mut desk, late, rows());
    deliver(&mut desk, preview);
    desk.notify(Msg::Indexed(HOME.into(), Ok(PARTIAL), true));
    assert!(!desk.app.has("mail.body"));
    assert!(!desk.app.has("mail.results"));
    assert!(!desk.app.node("mail.status").name.contains("27,000"));
    assert_eq!(desk.app.node("mail.find").value.as_deref(), Some(""));
    assert!(matches!(desk.next(), Request::Inbox { address, .. } if address == WORK));
    found(&mut desk, new, Inbox::default());
    desk.idle();
}

#[test]
fn search_inbox_refresh_does_not_replace_a_result_and_actions_use_the_all_mail_uid() {
    let (mut desk, requests) = fixture();
    desk.app.press("Ctrl+F");
    desk.app.type_text("example");
    let (ticket, _) = last_query(&requests);
    found(&mut desk, ticket, rows());
    deliver(&mut desk, read(&requests));
    desk.notify(Msg::Changed(HOME.into()));
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    assert_eq!(desk.app.node("mail.subject").name, "Found 100");
    assert!(desk.app.node("mail.find").focused);
    desk.idle();
    desk.app.click("mail.trash");
    let Request::Change(id, Action::Trash) = desk.next() else {
        panic!()
    };
    assert!(id.all_mail);
    assert_eq!(id.uid, 100);
    desk.done(News::Change(id, Action::Trash, Ok(())));
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    deliver(&mut desk, read(&requests));
    assert_eq!(desk.app.node("mail.subject").name, "Found 99");
    assert!(desk.app.has("mail.undo"));
    desk.notify(Msg::Indexed(HOME.into(), Err(Error::Offline), true));
    assert!(requests.try_recv().is_err());
    assert_eq!(desk.app.node("mail.matches").name, "2 results");
    desk.done(News::Inbox(ticket, Ok(letters(HOME))));
    desk.app.click("mail.clear");
    assert_eq!(desk.app.node("mail.subject").name, "Saturday at the lake");
    assert!(desk.app.node(FIRST).value.unwrap().starts_with("Unread"));
    desk.idle();
}

#[test]
fn search_reads_real_index_without_a_connection_and_scales_down_to_the_smallest_window() {
    // XDG_STATE_HOME is process-wide. Give this test its own process.
    const CHILD: &str = "DOMA_TEST_MAIL_READER";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("tests::search::search_reads_real_index_without_a_connection_and_scales_down_to_the_smallest_window")
            .env(CHILD, dir.path())
            .env("HOME", dir.path())
            .env("XDG_STATE_HOME", dir.path())
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .status().unwrap();
        assert!(status.success());
        return;
    }
    assert_eq!(std::env::var_os(CHILD), std::env::var_os("XDG_STATE_HOME"));
    let mut index = MailIndex::open(HOME).unwrap();
    let records: Vec<_> = rows()
        .messages
        .into_iter()
        .map(|header| SearchRecord {
            number: u64::from(header.id.uid),
            inbox: header.id.uid != 100,
            message: Message {
                body: if header.id.uid == 98 {
                    "early trains"
                } else {
                    "early train"
                }
                .into(),
                header,
                ..Default::default()
            },
            ..Default::default()
        })
        .collect();
    let live: Vec<_> = (97..=100)
        .map(|uid| SearchState {
            uid,
            number: u64::from(uid),
            inbox: uid != 100,
            unread: true,
        })
        .collect();
    index.reconcile(42, &live).unwrap();
    index.commit(&records).unwrap();
    let mut desk =
        Desk::start_with(|window, tell| window.search.reader = Some(Reader::connect(tell)));
    desk.done(News::Open(Ok((vec![HOME.into()], false))));
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    desk.done(News::Inbox(ticket, Err(Error::Offline)));
    desk.app
        .wait_until("read the last coverage without Gmail", |app| {
            app.node("mail.status").name.contains("3 of 4")
        });
    desk.app.press("Ctrl+F");
    desk.app.type_text("\"early train\"");
    desk.app.wait_until("two exact matches", |app| {
        app.has("mail.body") && app.node("mail.matches").name == "2 results"
    });
    assert_eq!(desk.app.node("mail.subject").name, "Found 100");
    desk.app.click("mail.scope");
    desk.app.click("mail.scope.1");
    desk.app.wait_until("inbox only", |app| {
        app.has("mail.body") && app.node("mail.matches").name == "1 result"
    });
    assert_eq!(desk.app.node("mail.subject").name, "Found 99");
    for scale in [1., 1.25, 1.5, 2.] {
        desk.app.set_scale(scale);
        desk.app.resize("main", 532., 256.);
    }
    desk.app.press("Ctrl+A");
    desk.app.type_text("train");
    desk.app.wait_until("ordinary terms allow prefixes", |app| {
        app.has("mail.body") && app.node("mail.matches").name == "2 results"
    });
    desk.app.click("mail.clear");
    desk.idle();
    assert!(desk.downloads.try_recv().is_err());
}

#[test]
fn search_does_not_repeat_an_inbox_read_and_shows_how_much_mail_is_available() {
    let (reader, requests) = Reader::channel();
    let install = RefCell::new(Some(reader));
    let mut desk = Desk::start_with(move |window, _| window.search.reader = install.take());
    let account = "alex@example.org";
    desk.done(News::Open(Ok((vec![account.into()], false))));
    let Request::Inbox { ticket, .. } = desk.next() else {
        panic!()
    };
    let mut inbox = letters(account);
    inbox.total = 27_000;
    for (i, h) in inbox.messages.iter_mut().enumerate() {
        if [0, 1, 3, 5, 6, 8, 9, 11].contains(&i) {
            h.from = h.from.replace("@example.org", "@mail.example.co.uk");
        }
    }
    let first = inbox.messages[0].clone();
    desk.done(News::Inbox(ticket, Ok(inbox)));
    let Request::Preview(id) = desk.next() else {
        panic!()
    };
    desk.app.press("Ctrl+F");
    desk.app.type_text("lake");
    desk.app.press("Escape");
    let message = Message {
        header: first.clone(),
        body: example(&id).message.body.replace("Sasha", "Alex"),
        addresses: doma_mail_core::Recipients {
            to: account.into(),
            cc: String::new(),
        },
        reply_to: first.from.clone(),
        ..Default::default()
    };
    desk.done(News::Preview(id, Ok(Letter::new(message.clone()))));
    desk.idle();
    desk.picture("sample-inbox");
    desk.notify(Msg::Indexed(account.into(), Ok(PARTIAL), false));
    desk.notify(Msg::Indexed(account.into(), Err(Error::Offline), true));
    desk.app.press("Ctrl+F");
    desk.app.type_text(&format!("from:{} train", first.from));
    let (query, _) = last_query(&requests);
    let samples = [
        ("Saturday at the lake", true, 0),
        ("Re: Which train should we take?", false, 384),
        ("Train tickets for Saturday", false, 2_105),
        ("A change of plan", true, 4_982),
        ("Fwd: Winter timetable", false, 12_958),
        ("Photos from the night train", false, 25_303),
        ("The last train home", true, 44_123),
        ("Meet me at the station", false, 62_354),
    ];
    let messages = samples
        .into_iter()
        .enumerate()
        .map(|(i, (subject, unread, minutes))| {
            let mut h = first.clone();
            h.id.all_mail = true;
            h.id.uid -= i as u32;
            h.subject = subject.into();
            h.unread = unread;
            h.date -= minutes * 60;
            h
        })
        .collect();
    found(
        &mut desk,
        query,
        Inbox {
            messages,
            total: samples.len(),
        },
    );
    let (ticket, id) = read(&requests);
    let mut letter = message;
    letter.header.id = id.clone();
    desk.notify(Msg::Local(Answer::Read(
        ticket,
        id,
        Ok(Letter::new(letter)),
    )));
    desk.app.press("Return");
    assert!(desk.app.node("mail.results").focused);
    assert_eq!(desk.app.node("mail.matches").name, "8 results");
    assert!(
        desk.app
            .node("mail.status")
            .name
            .contains("18,420 of 27,000")
    );
    desk.picture("search");
    desk.idle();
}
