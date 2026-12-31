//! Everything that goes in and out at once, against the real service: an import from a real file, a table, the leaks, and somebody who isn't
//! the window.

mod common;

use common::*;
use doma_guard::Answer;
use doma_keys::{
    About, Exported, Hint, How, NewEntry, Refusal, Reply, Request, Role, Secret, State, field,
};
use std::time::{Duration, Instant};

/// A table with this many logins, as a browser writes it.
fn table(count: usize) -> String {
    let rows = (0..count).map(|number| {
        let site = format!("site-{number}.example");
        format!("{site},https://{site}/login,sam,{SECRET} {number},\n")
    });
    let rows: String = rows.collect();
    format!("name,url,username,password,note\n{rows}")
}

fn read(table: &str) -> Vec<NewEntry> {
    doma_key_import::table(table).unwrap().entries
}

fn hints(service: &doma_keys_service::service::Service) -> Vec<Hint> {
    match ask(service, Role::Window, Request::ToLookAt).unwrap() {
        Reply::Hints(hints) => hints,
        other => panic!("{other:?}"),
    }
}

fn imported(new: usize, same: usize, deleted: usize) -> Reply {
    Reply::Imported {
        new,
        changed: 0,
        same,
        deleted,
        unread: 0,
    }
}

#[test]
fn eight_hundred_logins_come_in_once_and_are_still_there_after_a_restart() {
    let mut pc = Pc::new();
    let service = pc.service();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    let entries = read(&table(800));
    let import = || Request::Import {
        entries: entries.clone(),
    };
    let start = Instant::now();
    assert_eq!(
        ask(&service, Role::Window, import()),
        Ok(imported(800, 0, 0))
    );
    assert_eq!(
        ask(&service, Role::Window, import()),
        Ok(imported(0, 800, 0))
    );
    assert!(
        start.elapsed() < Duration::from_secs(15),
        "{:?}",
        start.elapsed()
    );
    drop(service);

    let service = pc.restarts();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    let Ok(Reply::Rows(rows)) = ask(&service, Role::Window, Request::Rows { apps: false }) else {
        panic!()
    };
    assert_eq!(rows.len(), 800);
    // One of them goes, and stays away.
    let gone = Request::Delete {
        ids: vec![rows[0].id.clone()],
    };
    ask(&service, Role::Window, gone).unwrap();
    assert_eq!(
        ask(&service, Role::Window, import()),
        Ok(imported(0, 799, 1))
    );
    pc.never_shows(SECRET);
}

#[test]
fn nothing_goes_in_or_out_while_it_is_locked_or_for_anybody_else() {
    let pc = Pc::new();
    let service = pc.service();
    sign_in(&service, "amber");
    let all = || {
        [
            Request::Import {
                entries: read(&table(1)),
            },
            Request::Export { how: How::Table },
            Request::Export { how: How::Sealed },
            Request::LeakQuestions,
            Request::FoundLeaks,
            Request::Leaked {
                question: "5BAA6".into(),
                answer: String::new(),
            },
        ]
    };
    for role in [
        Role::Program,
        Role::Typed,
        Role::Finder,
        Role::Search,
        Role::Desk,
        Role::Carrier,
    ] {
        for request in all() {
            let shown = format!("{role:?}, {request:?}");
            assert_eq!(
                ask(&service, role, request),
                Err(Refusal::NotForYou),
                "{shown}"
            );
        }
    }
    assert!(pc.guard.asked().is_empty(), "and nobody was asked about it");
    ask(&service, Role::Window, Request::Lock).unwrap();
    for request in all() {
        let shown = format!("{request:?}");
        assert_eq!(
            ask(&service, Role::Window, request),
            Err(Refusal::Locked),
            "{shown}"
        );
    }
}

#[test]
fn a_table_goes_out_only_after_a_yes_in_the_window_of_the_guard() {
    let pc = Pc::new();
    let service = pc.service();
    sign_in(&service, "amber");
    let entries = read(&table(3));
    ask(&service, Role::Window, Request::Import { entries }).unwrap();
    let export = || ask(&service, Role::Window, Request::Export { how: How::Table });
    pc.guard.will_say(Answer::No);
    assert_eq!(export(), Err(Refusal::No));
    pc.guard.will_say(Answer::Once);
    let Ok(Reply::Exported {
        file: Exported::Table(text),
        left_out: 0,
    }) = export()
    else {
        panic!()
    };
    assert_eq!(pc.guard.asked().len(), 2);
    // The same rows as in the file that came in, in another order.
    let mut out: Vec<String> = read(text.reveal())
        .iter()
        .map(|entry| entry.get(field::PASSWORD).unwrap().reveal().to_owned())
        .collect();
    out.sort();
    assert_eq!(out, [0, 1, 2].map(|number| format!("{SECRET} {number}")));
    pc.never_shows(SECRET);
}

#[test]
fn a_leaked_password_shows_until_it_is_another_one_also_after_a_restart() {
    let mut pc = Pc::new();
    let service = pc.service();
    sign_in(&service, "amber");
    let id = put_in(&service, login("password"));
    let asked = ask(&service, Role::Window, Request::LeakQuestions);
    assert_eq!(asked, Ok(Reply::Leaks(vec!["5BAA6".into()])));
    let answer = Request::Leaked {
        question: "5BAA6".into(),
        answer: "1E4C9B93F3F0682250B6CF8331B7EE68FD8:42\r\n".into(),
    };
    ask(&service, Role::Window, answer).unwrap();
    let leaked = Hint {
        id: Some(id.clone()),
        about: About::Leaked(42),
    };
    assert!(hints(&service).contains(&leaked));
    drop(service);
    let service = pc.restarts();
    sign_in(&service, "amber");
    assert!(hints(&service).contains(&leaked), "it is on the disk");
    let ignore = Request::Ignore {
        hints: vec![leaked.clone()],
    };
    ask(&service, Role::Window, ignore).unwrap();
    assert!(!hints(&service).contains(&leaked));

    let change = Request::Change {
        id: id.clone(),
        fields: vec![(field::PASSWORD.into(), Some(Secret::new("sam1")))],
    };
    ask(&service, Role::Window, change).unwrap();
    let weak = Hint {
        id: Some(id),
        about: About::Weak,
    };
    let left = hints(&service);
    assert!(left.contains(&weak) && !left.contains(&leaked), "{left:?}");
}
