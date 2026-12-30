//! Drive the real IMAP and SMTP clients through private loopback sockets.
//! Only the TLS connection and Doma's already-unlocked keyring are stood in for.

use crate::{
    Error, Id, Mail, Message,
    gmail::Gmail,
    message,
    storage::{Credential, Passwords, Storage},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rustix::event::{PollFd, PollFlags, poll};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

mod sync;

const USER: &str = "me@gmail.com";
const OTHER: &str = "other@gmail.com";
const WAIT: Duration = Duration::from_secs(8);
const SOURCE: &[u8] = b"From: Ana <ana@example.com>\r\nReply-To: team@example.com\r\nSubject: Proposal\r\nMessage-ID: <proposal@office>\r\n\r\nWednesday?";
const HEADERS: &str = "(UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM DATE SUBJECT)])";
const PARENTS: &str = "(UID FLAGS BODY.PEEK[HEADER.FIELDS (X-DOMA-PARENT IN-REPLY-TO)])";

fn id() -> Id {
    Id {
        all_mail: false,
        account: USER.into(),
        validity: 50,
        uid: 103,
    }
}

fn original() -> Message {
    message::parse(SOURCE, id(), true, 1).unwrap()
}

struct Peer(BufReader<TcpStream>);

impl Peer {
    fn accept(server: &TcpListener) -> Self {
        let delay = WAIT.try_into().unwrap();
        assert_eq!(
            poll(&mut [PollFd::new(server, PollFlags::IN)], Some(&delay)).unwrap(),
            1
        );
        let (socket, _) = server.accept().unwrap();
        socket.set_read_timeout(Some(WAIT)).unwrap();
        socket.set_write_timeout(Some(WAIT)).unwrap();
        socket.set_nodelay(true).unwrap();
        Self(BufReader::new(socket))
    }

    fn line(&mut self) -> String {
        let mut value = String::new();
        assert_ne!(
            self.0.read_line(&mut value).unwrap(),
            0,
            "unexpected disconnect"
        );
        value.strip_suffix("\r\n").unwrap().to_string()
    }

    fn say(&mut self, text: &str) {
        self.0.get_mut().write_all(text.as_bytes()).unwrap();
    }

    fn command(&mut self, expected: &str) -> String {
        let line = self.line();
        let (tag, cmd) = line.split_once(' ').unwrap();
        assert_eq!(cmd, expected);
        tag.to_owned()
    }

    fn answer(&mut self, expected: &str, result: &str) {
        let tag = self.command(expected);
        self.say(&format!("{result}{tag} OK done\r\n"));
    }

    fn login(&mut self, address: &str) {
        self.say("* OK Gimap\r\n");
        self.answer(&format!("LOGIN \"{address}\" \"abcdefghabcdefgh\""), "");
    }

    fn oauth(&mut self) -> String {
        self.say("* OK Gmail\r\n");
        let tag = self.command("AUTHENTICATE XOAUTH2");
        self.say("+ \r\n");
        assert_eq!(
            STANDARD.decode(self.line()).unwrap(),
            b"user=me@gmail.com\x01auth=Bearer abcdefghabcdefgh\x01\x01"
        );
        tag
    }

    fn inbox(&mut self, count: usize) {
        self.answer(
            "SELECT \"INBOX\"",
            &format!("* {count} EXISTS\r\n* OK [UIDVALIDITY 50] current\r\n"),
        );
    }

    fn number(&mut self, uid: u32, number: u64) {
        self.answer(
            &format!("UID FETCH {uid} (UID X-GM-MSGID)"),
            &format!("* 3 FETCH (UID {uid} X-GM-MSGID {number})\r\n"),
        );
    }

    fn folders(&mut self) {
        self.answer(
            "LIST \"\" \"*\"",
            concat!(
                "* LIST (\\HasNoChildren \\Drafts) \"/\" \"[Gmail]/Brouillons\"\r\n",
                "* LIST (\\HasNoChildren \\Junk) \"/\" \"[Gmail]/Indesirables\"\r\n",
                "* LIST (\\HasNoChildren \\Trash) \"/\" \"[Gmail]/Corbeille\"\r\n"
            ),
        );
    }

    fn drafts(&mut self, count: usize) {
        self.answer(
            "SELECT \"[Gmail]/Brouillons\"",
            &format!("* {count} EXISTS\r\n* OK [UIDVALIDITY 81] next\r\n"),
        );
    }

    fn draft(&mut self, uid: u32, bytes: &[u8]) {
        self.drafts(1);
        let end = bytes.windows(4).position(|c| c == b"\r\n\r\n").unwrap() + 4;
        let header = std::str::from_utf8(&bytes[..end]).unwrap();
        self.answer(&format!("FETCH 1:1 {PARENTS}"),
            &format!("* 1 FETCH (UID {uid} FLAGS (\\Draft \\Seen) BODY[HEADER.FIELDS (X-DOMA-PARENT IN-REPLY-TO)] {{{end}}}\r\n{header})\r\n"));
        let text = std::str::from_utf8(bytes).unwrap();
        let size = text.len();
        self.answer(
            &format!("UID FETCH {uid} (UID RFC822.SIZE BODY.PEEK[]<0.4194304>)"),
            &format!("* 1 FETCH (UID {uid} RFC822.SIZE {size} BODY[]<0> {{{size}}}\r\n{text})\r\n"),
        );
    }

    fn append(&mut self, uid: u32) -> Vec<u8> {
        let line = self.line();
        let (tag, arg) = line.split_once(' ').unwrap();
        let size = arg
            .strip_prefix("APPEND \"[Gmail]/Brouillons\" (\\Draft \\Seen) {")
            .unwrap()
            .strip_suffix('}')
            .unwrap()
            .parse()
            .unwrap();
        self.say("+ ready\r\n");
        let mut bytes = vec![0; size];
        self.0.read_exact(&mut bytes).unwrap();
        assert_eq!(self.line(), "");
        self.say(&format!("{tag} OK [APPENDUID 81 {uid}] appended\r\n"));
        bytes
    }

    fn delete_draft(&mut self, uid: u32) {
        self.drafts(2);
        self.answer(&format!("UID STORE {uid} +FLAGS.SILENT (\\Deleted)"), "");
        self.answer(&format!("UID EXPUNGE {uid}"), "* 1 EXPUNGE\r\n");
    }
}

fn listener() -> TcpListener {
    TcpListener::bind(("127.0.0.1", 0)).unwrap()
}

fn session(server: &TcpListener, user: &str, oauth: bool) -> crate::Result<Gmail> {
    let socket = TcpStream::connect_timeout(&server.local_addr().unwrap(), WAIT).unwrap();
    socket.set_read_timeout(Some(WAIT)).unwrap();
    socket.set_write_timeout(Some(WAIT)).unwrap();
    let mut access = Credential::password("abcdefghabcdefgh")
        .unwrap()
        .access()
        .unwrap();
    access.oauth = oauth;
    Gmail::fake(user, access, socket)
}

fn local(path: &std::path::Path, key: &oo7::Secret) -> Mail {
    local_with(path, key, vec![USER.into()])
}

fn local_with(path: &std::path::Path, key: &oo7::Secret, accounts: Vec<String>) -> Mail {
    Mail::with_accounts(
        Storage(path.join("mail")),
        Passwords {
            file: Some((path.join("keyring"), key.clone())),
        },
        accounts,
    )
    .unwrap()
}

#[test]
fn a_profile_uses_its_own_accounts_and_leaves_older_lists_alone() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("mail");
    let store = Storage(folder.clone());
    store.save_accounts(&["old@example.com".into()]).unwrap();
    let open = |accounts| {
        Mail::with_accounts(
            Storage(folder.clone()),
            Passwords {
                file: Some((temp.path().join("keyring"), oo7::Secret::random().unwrap())),
            },
            accounts,
        )
    };
    let mut mail = open(vec![USER.into()]).unwrap();
    assert_eq!(mail.accounts(), [USER]);
    assert_eq!(mail.known("old@example.com"), Err(Error::Account));
    assert!(open(Vec::new()).unwrap().accounts().is_empty());
    assert!(open(vec!["invalid".into()]).is_err());
    mail.remove(USER).unwrap();
    assert_eq!(store.accounts().unwrap(), ["old@example.com"]);
}

#[test]
fn only_a_single_from_address_can_qualify_for_rendering() {
    let sender = |from: &str| {
        let bytes = format!(
            "From: {from}\r\nReply-To: other@example.org\r\nContent-Type: text/html\r\n\r\n<b>news</b>"
        );
        crate::message::parse(bytes.as_bytes(), Id::default(), true, 0)
            .unwrap()
            .render_sender()
    };
    assert_eq!(
        sender("\"Boss@example.org\" <News+today@Example.org>").as_deref(),
        Some("news+today@example.org")
    );
    assert_eq!(sender("news@example.org, other@example.org"), None);
    assert_eq!(sender("news@example.org\r\nFrom: other@example.org"), None);
    assert_eq!(sender("Unspecified"), None);
}

fn with_mail(
    server: impl FnOnce(&mut Peer) + Send,
    client: impl FnOnce(&mut Mail),
    smtp: Option<u16>,
) {
    let temp = tempfile::tempdir().unwrap();
    let mut mail = local_with(temp.path(), &oo7::Secret::random().unwrap(), Vec::new());
    connected(&mut mail, server, client, smtp);
    assert!(!temp.path().join("mail/accounts.json").exists());
}

fn connected(
    mail: &mut Mail,
    server: impl FnOnce(&mut Peer) + Send,
    client: impl FnOnce(&mut Mail),
    smtp: Option<u16>,
) {
    let host = listener();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut incoming = Peer::accept(&host);
            incoming.login(USER);
            server(&mut incoming);
        });
        let mut gmail = session(&host, USER, false).unwrap();
        gmail.test_smtp = smtp;
        mail.register_session(
            USER.into(),
            Credential::password("abcd efgh abcd efgh").unwrap(),
            gmail,
        )
        .unwrap();
        client(mail);
    });
}

#[test]
fn peek_leaves_flags_alone_and_both_special_folders_follow_the_accounts_language() {
    with_mail(
        |peer| {
            peer.inbox(3);
            let old = "From: Ada <ada@example.com>\r\nSubject: Old\r\n\r\n";
            let new = "From: Ana <ana@example.com>\r\nSubject: Proposal\r\n\r\n";
            peer.answer(&format!("FETCH 2:3 {HEADERS}"), &format!(
            "* 2 FETCH (UID 101 FLAGS (\\Seen) INTERNALDATE \"27-Dec-2026 13:05:30 +0100\" BODY[HEADER.FIELDS (FROM DATE SUBJECT)] {{{}}}\r\n{old})\r\n* 3 FETCH (UID 103 FLAGS () INTERNALDATE \"28-Dec-2026 12:15:40 +0100\" BODY[HEADER.FIELDS (FROM DATE SUBJECT)] {{{}}}\r\n{new})\r\n", old.len(), new.len()
        ));
            let size = SOURCE.len();
            let mail = std::str::from_utf8(SOURCE).unwrap();
            peer.answer("UID FETCH 103 (UID FLAGS RFC822.SIZE INTERNALDATE BODY.PEEK[]<0.67108864>)",
            &format!("* 3 FETCH (UID 103 FLAGS () RFC822.SIZE {size} BODY[]<0> {{{size}}}\r\n{mail})\r\n"));
            peer.answer(
                r"UID STORE 103 +FLAGS (\Seen)",
                "* 3 FETCH (UID 103 FLAGS (\\Seen))\r\n",
            );
            peer.folders();
            peer.number(103, 1742);
            peer.answer("UID MOVE 103 \"[Gmail]/Indesirables\"", "* 3 EXPUNGE\r\n");
            peer.number(101, 1530);
            peer.answer("UID MOVE 101 \"[Gmail]/Corbeille\"", "* 2 EXPUNGE\r\n");
        },
        |mail| {
            assert_eq!(mail.accounts(), [USER]);
            let inbox = mail.inbox(USER, 2).unwrap();
            assert_eq!(inbox.total, 3);
            let [new, old] = inbox.messages.as_slice() else {
                panic!("wrong number of messages")
            };
            assert_eq!(new.id, id());
            assert_eq!(new.subject, "Proposal");
            assert!(new.date > old.date);
            assert!(!old.unread && new.unread);
            assert_eq!(mail.read(&new.id).unwrap().body, "Wednesday?");
            assert!(mail.read(&new.id).unwrap().header.unread);
            assert!(mail.cached_inbox(USER).unwrap().messages[0].unread);
            mail.mark_read(&new.id).unwrap();
            assert!(!mail.read(&new.id).unwrap().header.unread);
            assert!(!mail.cached_inbox(USER).unwrap().messages[0].unread);
            mail.spam(&new.id).unwrap();
            mail.trash(&old.id).unwrap();
            assert!(mail.cached_inbox(USER).unwrap().messages.is_empty());
        },
        None,
    );
}

#[test]
fn a_stale_message_number_never_changes_another_message() {
    with_mail(
        |peer| {
            peer.answer(
                "SELECT \"INBOX\"",
                "* 3 EXISTS\r\n* OK [UIDVALIDITY 51] changed\r\n",
            );
        },
        |mail| {
            assert_eq!(mail.trash(&id()), Err(Error::Changed));
            let other = Id {
                account: OTHER.into(),
                ..id()
            };
            assert_eq!(mail.mark_read(&other), Err(Error::Account));
        },
        None,
    );
}

#[test]
fn oauth_uses_the_current_account_and_stops_after_a_google_error_challenge() {
    let host = listener();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut peer = Peer::accept(&host);
            let tag = peer.oauth();
            peer.say("+ e30=\r\n");
            assert_eq!(peer.line(), "");
            peer.say(&format!("{tag} NO refused\r\n"));
        });
        assert!(matches!(session(&host, USER, true), Err(Error::SignIn)));
    });
}

#[test]
fn a_draft_survives_offline_restarts_and_both_editors_keep_their_copy_on_conflict() {
    let temp = tempfile::tempdir().unwrap();
    let key = oo7::Secret::random().unwrap();
    let store = Storage(temp.path().join("mail"));
    let open = || local_with(temp.path(), &key, vec![USER.into(), OTHER.into()]);
    let msg = original();
    open().remember(&msg, "On laptop").unwrap();
    let mut mail = open();
    assert_eq!(mail.local_draft(&msg).unwrap(), "On laptop");
    let mut other = msg.clone();
    other.header.id.account = OTHER.into();
    assert_eq!(mail.local_draft(&other).unwrap(), "");
    let host = listener();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut peer = Peer::accept(&host);
            peer.login(USER);
            peer.inbox(8);
            peer.folders();
            let web = msg.reply("On PC", true).unwrap().formatted();
            peer.draft(8, &web);
            peer.inbox(8);
            peer.draft(8, &web);
            let next = peer.append(9);
            assert_eq!(msg.draft_text(&next).unwrap(), "On laptop");
            peer.delete_draft(8);
            peer.inbox(8);
            peer.draft(9, &next);
            peer.delete_draft(9);
        });
        let gmail = session(&host, USER, false).unwrap();
        mail.register_session(
            USER.into(),
            Credential::password("abcd efgh abcd efgh").unwrap(),
            gmail,
        )
        .unwrap();
        let draft = mail.draft(&msg).unwrap();
        assert_eq!(draft.text, "On laptop");
        assert_eq!(draft.conflict.as_deref(), Some("On PC"));
        mail.choose_draft(&msg, false).unwrap();
        mail.sync_draft(&msg).unwrap();
        mail.remember(&msg, "").unwrap();
        mail.sync_draft(&msg).unwrap();
        assert_eq!(mail.local_draft(&msg).unwrap(), "");
        mail.remember(&msg, "editing without a connection").unwrap();
        let mut offline = open();
        assert_eq!(offline.read(&msg.header.id).unwrap(), msg);
        assert_eq!(offline.sync_draft(&msg), Err(Error::Offline));
        assert_eq!(
            offline.local_draft(&msg).unwrap(),
            "editing without a connection"
        );
        offline.remove(USER).unwrap();
        assert_eq!(offline.accounts(), [OTHER]);
        assert!(!store.folder(USER).exists());
    });
}

#[test]
fn replacing_a_draft_retries_only_the_unfinished_cleanup_even_after_another_edit() {
    let temp = tempfile::tempdir().unwrap();
    let key = oo7::Secret::random().unwrap();
    let msg = original();
    let old = msg.reply("Friday", true).unwrap().formatted();
    let next = msg.reply("Monday", true).unwrap().formatted();
    connected(
        &mut local(temp.path(), &key),
        |peer| {
            peer.inbox(1);
            peer.folders();
            peer.draft(10, &old);
            peer.inbox(1);
            peer.draft(10, &old);
            assert_eq!(msg.draft_text(&peer.append(11)).unwrap(), "Monday");
            peer.drafts(2);
            let tag = peer.command(r"UID STORE 10 +FLAGS.SILENT (\Deleted)");
            peer.say(&format!("{tag} NO try again\r\n"));
        },
        |mail| {
            assert_eq!(mail.draft(&msg).unwrap().text, "Friday");
            mail.remember(&msg, "Monday").unwrap();
            assert_eq!(mail.sync_draft(&msg), Err(Error::Rejected));
            mail.remember(&msg, "Monday at noon").unwrap();
        },
        None,
    );
    connected(
        &mut local(temp.path(), &key),
        |peer| {
            peer.folders();
            peer.delete_draft(10);
            peer.inbox(1);
            peer.draft(11, &next);
            assert_eq!(msg.draft_text(&peer.append(12)).unwrap(), "Monday at noon");
            peer.delete_draft(11);
        },
        |mail| {
            assert_eq!(mail.local_draft(&msg).unwrap(), "Monday at noon");
            mail.sync_draft(&msg).unwrap();
            mail.sync_draft(&msg).unwrap();
            mail.remember(&msg, "").unwrap();
        },
        None,
    );
    connected(
        &mut local(temp.path(), &key),
        |peer| {
            peer.inbox(1);
            peer.folders();
            let last = msg.reply("Monday at noon", true).unwrap().formatted();
            peer.draft(12, &last);
            peer.delete_draft(12);
        },
        |mail| {
            // Reopening an empty editor after an offline erase starts no
            // autosave. The deletion must have reached Gmail already.
            assert_eq!(mail.draft(&msg).unwrap(), crate::Draft::default());
            assert!(mail.original(&msg.header.id).unwrap().is_none());
        },
        None,
    );
}

#[test]
fn moving_the_original_waits_until_an_offline_reply_is_safe_in_gmail() {
    with_mail(
        |peer| {
            let other = original()
                .reply("Other computer", true)
                .unwrap()
                .formatted();
            peer.inbox(1);
            peer.folders();
            peer.draft(10, &other);
            // The conflict stops the move. After choosing the local copy,
            // the draft is saved before moving the original.
            peer.inbox(1);
            peer.draft(10, &other);
            assert_eq!(
                original().draft_text(&peer.append(11)).unwrap(),
                "Local reply"
            );
            peer.delete_draft(10);
            peer.inbox(1);
            peer.number(103, 1742);
            peer.answer("UID MOVE 103 \"[Gmail]/Indesirables\"", "* 1 EXPUNGE\r\n");
        },
        |mail| {
            let msg = original();
            mail.remember(&msg, "Local reply").unwrap();
            assert_eq!(mail.trash(&id()), Err(Error::Conflict));
            assert_eq!(mail.local_draft(&msg).unwrap(), "Local reply");
            mail.choose_draft(&msg, false).unwrap();
            mail.spam(&id()).unwrap();
        },
        None,
    );
}

#[test]
fn losing_the_append_confirmation_does_not_append_twice_or_leave_a_stale_reply() {
    with_mail(
        |peer| {
            peer.inbox(1);
            peer.folders();
            peer.draft(7, &original().reply("Earlier", true).unwrap().formatted());
            peer.inbox(1);
            peer.draft(8, &original().reply("Latest", true).unwrap().formatted());
            peer.delete_draft(7);
        },
        |mail| {
            let msg = original();
            assert_eq!(mail.draft(&msg).unwrap().text, "Earlier");
            mail.remember(&msg, "Latest").unwrap();
            // Gmail has APPENDed the replacement but the disk still has
            // the old stamp, as after a lost APPENDUID response.
            mail.sync_draft(&msg).unwrap();
            assert_eq!(mail.local_draft(&msg).unwrap(), "Latest");
        },
        None,
    );
}

fn submission(server: &TcpListener, oauth: bool) -> Peer {
    let mut outgoing = Peer::accept(server);
    outgoing.say("220 localhost ready\r\n");
    assert!(outgoing.line().starts_with("EHLO "));
    outgoing.say("250-test\r\n250 AUTH PLAIN XOAUTH2\r\n");
    let auth = outgoing.line();
    let (prefix, expected): (&str, &[u8]) = if oauth {
        (
            "AUTH XOAUTH2 ",
            b"user=me@gmail.com\x01auth=Bearer abcdefghabcdefgh\x01\x01",
        )
    } else {
        ("AUTH PLAIN ", b"\0me@gmail.com\0abcdefghabcdefgh")
    };
    assert_eq!(
        STANDARD.decode(auth.strip_prefix(prefix).unwrap()).unwrap(),
        expected
    );
    outgoing.say("235 authenticated\r\n");
    assert_eq!(outgoing.line(), "MAIL FROM:<me@gmail.com>");
    outgoing.say("250 accepted\r\n");
    assert_eq!(outgoing.line(), "RCPT TO:<team@example.com>");
    outgoing.say("250 accepted\r\n");
    assert_eq!(outgoing.line(), "DATA");
    outgoing.say("354 go on\r\n");
    let mut lines = String::new();
    loop {
        let line = outgoing.line();
        if line == "." {
            break;
        }
        lines.push_str(&line);
        lines.push_str("\r\n");
    }
    let sent = mail_parser::MessageParser::default()
        .parse(lines.as_bytes())
        .unwrap();
    assert_eq!(sent.in_reply_to().as_text(), Some("proposal@office"));
    assert_eq!(sent.body_text(0).unwrap(), "Yes, please!");
    outgoing
}

fn smtp(server: &TcpListener, accept: bool) {
    let mut outgoing = submission(server, false);
    if accept {
        outgoing.say("250 delivered\r\n");
    } else {
        outgoing.say("550 refused\r\n");
    }
    assert_eq!(outgoing.line(), "QUIT");
    outgoing.say("221 bye\r\n");
}

#[test]
fn an_oauth_submission_with_no_acknowledgement_is_uncertain() {
    let imap = listener();
    let smtp = listener();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut peer = Peer::accept(&imap);
            let tag = peer.oauth();
            peer.say(&format!("{tag} OK authenticated\r\n"));
            // Disconnect after DATA without saying whether Gmail accepted it.
            drop(submission(&smtp, true));
        });
        let mut gmail = session(&imap, USER, true).unwrap();
        gmail.test_smtp = Some(smtp.local_addr().unwrap().port());
        let reply = original().reply("Yes, please!", false).unwrap();
        assert_eq!(gmail.send(&reply), Err(Error::Unconfirmed));
    });
}

#[test]
fn accepted_reply_marks_read_and_deleted_draft_uses_only_its_own_uid() {
    let host = listener();
    std::thread::scope(|scope| {
        scope.spawn(|| smtp(&host, true));
        with_mail(
            |peer| {
                peer.inbox(8);
                peer.folders();
                let web = original().reply("Yes, please!", true).unwrap().formatted();
                peer.draft(82, &web);
                peer.inbox(8);
                peer.answer(
                    r"UID STORE 103 +FLAGS (\Seen \Answered)",
                    "* 3 FETCH (UID 103 FLAGS (\\Seen \\Answered))\r\n",
                );
                peer.delete_draft(82);
            },
            |mail| {
                let result = mail.send(&original(), "Yes, please!").unwrap();
                assert!(!result.read_failed);
                assert_eq!(result.warning, None);
                assert_eq!(mail.local_draft(&original()).unwrap(), "");
            },
            Some(host.local_addr().unwrap().port()),
        );
    });
}

#[test]
fn smtp_rejection_leaves_mail_unread_and_reply_available() {
    let host = listener();
    std::thread::scope(|scope| {
        scope.spawn(|| smtp(&host, false));
        with_mail(
            |peer| {
                peer.inbox(8);
                peer.folders();
                peer.drafts(0);
            },
            |mail| {
                assert_eq!(mail.send(&original(), "Yes, please!"), Err(Error::Refused));
                assert_eq!(mail.local_draft(&original()).unwrap(), "Yes, please!");
            },
            Some(host.local_addr().unwrap().port()),
        );
    });
}

#[test]
fn sending_an_unchanged_draft_cannot_discard_a_newer_edit_on_the_other_computer() {
    with_mail(
        |peer| {
            peer.inbox(1);
            peer.folders();
            let old = original().reply("Friday", true).unwrap().formatted();
            peer.draft(10, &old);
            peer.inbox(1);
            let new = original().reply("Monday", true).unwrap().formatted();
            peer.draft(11, &new);
        },
        |mail| {
            let msg = original();
            assert_eq!(mail.draft(&msg).unwrap().text, "Friday");
            assert_eq!(mail.send(&msg, "Friday"), Err(Error::Conflict));
            assert_eq!(mail.local_draft(&msg).unwrap(), "Friday");
            mail.choose_draft(&msg, true).unwrap();
            assert_eq!(mail.local_draft(&msg).unwrap(), "Monday");
        },
        None,
    );
}

#[test]
fn a_reply_to_a_list_starts_with_one_address_and_preserves_visible_draft_recipients() {
    let msg = message::parse(b"From: Adam <adam@example.com>\r\nTo: me@gmail.com, other@gmail.com\r\nReply-To: List <group@example.com>\r\nMessage-ID: <news@example.com>\r\n\r\nHello", id(), true, 0).unwrap();
    let reply = msg.reply("Agreed", false).unwrap();
    assert_eq!(reply.envelope().to().len(), 1);
    assert_eq!(reply.envelope().to()[0].to_string(), "group@example.com");
    let their_draft = b"In-Reply-To: <news@example.com>\r\nTo: group@example.com\r\nCc: others@example.com\r\n\r\nDifferent reply";
    let (body, people) = msg.draft_parts(their_draft).unwrap();
    assert_eq!(body, "Different reply");
    assert_eq!(people.to, "group@example.com");
    assert_eq!(people.cc, "others@example.com");
}

#[test]
fn gmail_acceptance_is_final_even_if_the_read_flag_could_not_be_saved() {
    let host = listener();
    std::thread::scope(|scope| {
        scope.spawn(|| smtp(&host, true));
        with_mail(
            |peer| {
                peer.inbox(8);
                peer.folders();
                peer.drafts(0);
                peer.inbox(8);
                let tag = peer.command(r"UID STORE 103 +FLAGS (\Seen \Answered)");
                peer.say(&format!("{tag} NO temporarily unavailable\r\n"));
            },
            |mail| {
                let sent = mail.send(&original(), "Yes, please!").unwrap();
                assert!(sent.read_failed);
                assert!(sent.warning.unwrap().contains("read"));
                assert_eq!(mail.local_draft(&original()).unwrap(), "");
            },
            Some(host.local_addr().unwrap().port()),
        );
    });
}

#[test]
fn idle_listens_for_inbox_changes_and_stops_on_an_account_switch() {
    let host = listener();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut peer = Peer::accept(&host);
            peer.login(USER);
            peer.inbox(2);
            peer.command("IDLE");
            peer.say("+ idling\r\n* OK Still here\r\n* 3 EXISTS\r\n* 1 FETCH (FLAGS (\\Seen))\r\n* 1 EXPUNGE\r\n");
            let mut line = String::new();
            assert_eq!(peer.0.read_line(&mut line).unwrap(), 0);
        });
        with_mail(
            |_| {},
            |mail| {
                let watch = crate::gmail::Watch::fake(
                    mail.session(USER).unwrap(),
                    host.local_addr().unwrap(),
                    move || send.send(()).unwrap(),
                )
                .unwrap();
                // One delivery raced the initial SELECT, then three IDLE notifications.
                for _ in 0..4 {
                    receive.recv_timeout(WAIT).unwrap();
                }
                drop(watch);
                assert!(receive.recv_timeout(WAIT).is_err());
            },
            None,
        );
    });
}

#[test]
fn undo_finds_the_exact_message_in_the_localized_folder_even_when_its_uid_changed() {
    for (spam, folder) in [(true, "Indesirables"), (false, "Corbeille")] {
        with_mail(
            |peer| {
                peer.inbox(2);
                peer.folders();
                peer.number(103, 1602833493345026291);
                let name = format!("\"[Gmail]/{folder}\"");
                peer.answer(&format!("UID MOVE 103 {name}"), "* 1 EXPUNGE\r\n");
                peer.answer(
                    &format!("SELECT {name}"),
                    "* 12 EXISTS\r\n* OK [UIDVALIDITY 21] current\r\n",
                );
                peer.answer(
                    "UID SEARCH X-GM-MSGID 1602833493345026291",
                    "* SEARCH 800\r\n",
                );
                peer.answer("UID MOVE 800 \"INBOX\"", "* 12 EXPUNGE\r\n");
                peer.inbox(0);
            },
            |mail| {
                if spam {
                    mail.spam(&id()).unwrap();
                } else {
                    mail.trash(&id()).unwrap();
                }
                assert_eq!(mail.undo(&Id { uid: 101, ..id() }), Err(Error::Changed));
                mail.undo(&id()).unwrap();
                assert_eq!(mail.undo(&id()), Err(Error::Changed));
                mail.inbox(USER, 50).unwrap();
            },
            None,
        );
    }
}

#[test]
fn undo_refuses_to_guess_if_the_message_is_no_longer_there() {
    with_mail(
        |peer| {
            peer.inbox(2);
            peer.folders();
            peer.number(103, 9711);
            peer.answer("UID MOVE 103 \"[Gmail]/Corbeille\"", "* 1 EXPUNGE\r\n");
            peer.answer(
                "SELECT \"[Gmail]/Corbeille\"",
                "* 10 EXISTS\r\n* OK [UIDVALIDITY 42] current\r\n",
            );
            peer.answer("UID SEARCH X-GM-MSGID 9711", "* SEARCH\r\n");
        },
        |mail| {
            mail.trash(&id()).unwrap();
            assert_eq!(mail.undo(&id()), Err(Error::Changed));
        },
        None,
    );
}

#[test]
fn reply_all_only_uses_visible_people_and_edits_survive_the_round_trip() {
    let text = b"From: Adam <adam@example.com>\r\nTo: Me <me@gmail.com>, Anne <anne@example.com>\r\nCc: anne@example.com, me@gmail.com, Copy <copy@example.com>\r\nBcc: hidden@example.com\r\nReply-To: List <group@example.com>\r\nMessage-ID: <news@example.com>\r\n\r\nHello";
    let msg = message::parse(text, id(), true, 0).unwrap();
    let mut people = msg.recipients(true);
    assert_eq!(people.to, "group@example.com, anne@example.com");
    assert_eq!(people.cc, "copy@example.com");
    people.to.push_str("; new@example.com");
    let draft = msg.reply_to_people("Agreed", true, &people).unwrap();
    assert_eq!(draft.envelope().to().len(), 4);
    let (body, back) = msg.draft_parts(&draft.formatted()).unwrap();
    assert_eq!(body, "Agreed");
    assert_eq!(back, people.checked().unwrap());
    for bad in [
        "a@b.org\r\nBcc: injected@b.org",
        "bad",
        "Anne@example.com",
        ", ",
    ] {
        people.cc = bad.into();
        assert_eq!(
            msg.reply_to_people("Hi", false, &people).unwrap_err(),
            Error::Recipient
        );
    }
}

#[test]
fn an_address_only_change_survives_a_restart_and_conflicts_with_another_change() {
    let root = tempfile::tempdir().unwrap();
    let key = oo7::Secret::random().unwrap();
    let mut mail = local(root.path(), &key);
    let msg = original();
    let mut local_people = msg.recipients(false);
    local_people.cc = "colleague@example.com".into();
    connected(
        &mut mail,
        |_| {},
        |mail| {
            mail.remember_reply(&msg, "Yes", &local_people).unwrap();
        },
        None,
    );
    let mut reopened = local(root.path(), &key);
    assert_eq!(
        reopened.local_reply(&msg).unwrap().recipients,
        Some(local_people.clone())
    );
    connected(
        &mut reopened,
        |peer| {
            peer.inbox(1);
            peer.folders();
            peer.draft(1, &msg.reply("Yes", true).unwrap().formatted());
        },
        |mail| {
            let draft = mail.draft(&msg).unwrap();
            assert_eq!(draft.conflict.as_deref(), Some("Yes"));
            assert_eq!(draft.recipients, Some(local_people.clone()));
            assert_eq!(draft.other_recipients, Some(msg.recipients(false)));
            mail.choose_draft(&msg, false).unwrap();
            assert_eq!(
                mail.local_reply(&msg).unwrap().recipients,
                Some(local_people.clone())
            );
        },
        None,
    );
}

#[test]
fn confirmed_search_actions_survive_disconnect_before_the_next_sync() {
    use crate::{SearchRecord, SearchState};
    with_mail(
        |peer| {
            peer.inbox(1);
            peer.answer(
                r"UID STORE 103 +FLAGS (\Seen)",
                "* 1 FETCH (UID 103 FLAGS (\\Seen))\r\n",
            );
            peer.answer(
                "LIST \"\" \"*\"",
                concat!(
                    "* LIST (\\All) \"/\" \"All Mail\"\r\n",
                    "* LIST (\\Trash) \"/\" \"Trash\"\r\n",
                    "* LIST (\\Junk) \"/\" \"Spam\"\r\n",
                ),
            );
            peer.answer(
                "SELECT \"All Mail\"",
                "* 3 EXISTS\r\n* OK [UIDVALIDITY 50] current\r\n",
            );
            peer.answer(
                r"UID STORE 103 +FLAGS (\Seen)",
                "* 3 FETCH (UID 103 FLAGS (\\Seen))\r\n",
            );
            peer.number(102, 1102);
            peer.answer("UID MOVE 102 \"Trash\"", "* 2 EXPUNGE\r\n");
            peer.number(101, 1101);
            peer.answer("UID MOVE 101 \"Spam\"", "* 1 EXPUNGE\r\n");
        },
        |mail| {
            let states: Vec<_> = (101..=103)
                .map(|uid| SearchState {
                    uid,
                    number: u64::from(uid) + 1000,
                    unread: true,
                    inbox: false,
                })
                .collect();
            let records: Vec<_> = states
                .iter()
                .map(|state| {
                    let mut message = original();
                    message.header.id.all_mail = true;
                    message.header.id.uid = state.uid;
                    SearchRecord {
                        message,
                        number: state.number,
                        ..Default::default()
                    }
                })
                .collect();
            let mut index = mail.index(USER).unwrap();
            index.reconcile(50, &states).unwrap();
            index.commit(&records).unwrap();
            let all = &records[2].message.header.id;
            mail.mark_read(&id()).unwrap();
            index.reload().unwrap();
            assert!(index.read(all).unwrap().header.unread);
            mail.mark_read(all).unwrap();
            mail.trash(&records[1].message.header.id).unwrap();
            mail.spam(&records[0].message.header.id).unwrap();
            let offline = mail.index(USER).unwrap();
            let results = offline.search("Wednesday", false, 0, 10).unwrap();
            assert_eq!(results.total, 1);
            assert_eq!(&results.hits[0].header.id, all);
            assert!(!results.hits[0].header.unread);
            assert!(!offline.read(all).unwrap().header.unread);
            assert_eq!(offline.progress().total, 1);
        },
        None,
    );
}

#[test]
fn all_mail_and_inbox_numbers_never_alias_even_with_identical_validity() {
    with_mail(
        |peer| {
            peer.inbox(1);
            peer.answer(
                "LIST \"\" \"*\"",
                "* LIST (\\HasNoChildren \\All) \"/\" \"[Gmail]/Tous les messages\"\r\n",
            );
            peer.answer(
                "SELECT \"[Gmail]/Tous les messages\"",
                "* 3 EXISTS\r\n* OK [UIDVALIDITY 50] current\r\n",
            );
            peer.answer(
                r"UID STORE 103 +FLAGS (\Seen)",
                "* 3 FETCH (UID 103 FLAGS (\\Seen))\r\n",
            );
            peer.inbox(1);
            peer.answer(
                r"UID STORE 103 +FLAGS (\Seen)",
                "* 1 FETCH (UID 103 FLAGS (\\Seen))\r\n",
            );
            peer.answer(
                "SELECT \"[Gmail]/Tous les messages\"",
                "* 3 EXISTS\r\n* OK [UIDVALIDITY 51] renumbered\r\n",
            );
        },
        |mail| {
            let mut inbox = original();
            inbox.message_id.clear();
            let mut all = inbox.clone();
            all.header.id.all_mail = true;
            let older: Id =
                serde_json::from_str(r#"{"account":"me@gmail.com","validity":50,"uid":103}"#)
                    .unwrap();
            assert_eq!(older, inbox.header.id);
            assert_ne!(inbox.parent(), all.parent());
            mail.remember(&all, "in All Mail").unwrap();
            mail.remember(&inbox, "in Inbox").unwrap();
            assert_eq!(mail.local_draft(&all).unwrap(), "in All Mail");
            assert_eq!(mail.local_draft(&inbox).unwrap(), "in Inbox");
            mail.inbox(USER, 0).unwrap();
            mail.mark_read(&all.header.id).unwrap();
            mail.mark_read(&inbox.header.id).unwrap();
            assert_eq!(mail.mark_read(&all.header.id), Err(Error::Changed));
        },
        None,
    );
}

#[test]
fn picture_cache_restores_the_formatted_inbox_offline_and_leaves_with_the_account() {
    let temp = tempfile::tempdir().unwrap();
    let key = oo7::Secret::random().unwrap();
    let open = || local(temp.path(), &key);
    let mut message = original();
    let url = "https://example.org/picture?token=private";
    message.html = Some(format!("<img src='{url}'>").into());
    let folder = open().storage.folder(USER);
    let mut header = message.header.clone();
    header.unread = false;
    open()
        .storage
        .save_inbox(
            USER,
            &crate::Inbox {
                messages: vec![header],
                total: 1,
            },
        )
        .unwrap();
    let mut cache = crate::PictureCache::in_account(&folder, &id()).unwrap();
    let pixels = [[11, 22, 33, 255]];
    cache
        .save(&message, url, (1, 1, &pixels), u64::MAX)
        .unwrap();
    let mut other = local_with(temp.path(), &key, vec![OTHER.to_string()]);
    assert_eq!(other.read(&id()), Err(Error::Account));
    message.header.unread = false;
    assert_eq!(open().read(&id()).unwrap(), message);
    assert!(cache.picture(url, 4).is_some());
    open().remove(USER).unwrap();
    assert!(cache.picture(url, 4).is_none());
    assert!(
        cache
            .save(&message, url, (1, 1, &pixels), u64::MAX)
            .is_err()
    );
    assert!(!folder.exists());
}
