//! A private Gmail peer checks every command. Nothing in a local search
//! should add another request, even a request to load the rest of a letter.

use super::*;
use crate::{MailSync, SearchProgress};

const HEAD: &str = "(UID INTERNALDATE BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (FROM SENDER TO CC BCC REPLY-TO RESENT-FROM RESENT-SENDER RESENT-TO RESENT-CC RESENT-BCC DELIVERED-TO LIST-ID DATE SUBJECT MESSAGE-ID REFERENCES)])";
const HEADER: &str = concat!(
    "Subject: Winter planning\r\nFrom: Ana <ana@example.com>\r\n",
    "To: Dawn Team <me@gmail.com>\r\nCc: Sea Group <sea@example.com>\r\n",
    "Bcc: Private Visitor <guest@example.com>\r\n",
    "Reply-To: Team <reply@example.com>\r\nMessage-ID: <plan@example.com>\r\n\r\n",
);
const PLAIN: &str = "Caf=E9 tomorrow";
const HTML: &str = concat!(
    "<script>secret</script><div style='display: none'><div>concealed</div>hidden</div>",
    "<img src='https://example.org/pixel'><a href='https://example.org/track'>",
    "Seaside &amp; Woods</a><h4>Invoice</h4>Balance",
    "<span style='opacity:0'>invisible</span><noscript>fallback</noscript>",
);

impl Peer {
    fn all(&mut self) {
        self.answer(
            "LIST \"\" \"*\"",
            "* LIST (\\HasNoChildren \\All) \"/\" \"[Gmail]/Alle Nachrichten\"\r\n",
        );
    }

    fn snapshot(&mut self, count: usize, rows: &str) {
        self.answer(
            "EXAMINE \"[Gmail]/Alle Nachrichten\"",
            &format!("* {count} EXISTS\r\n* OK [UIDVALIDITY 50] current\r\n",),
        );
        if count > 0 {
            self.answer(
                &format!("FETCH 1:{count} (UID FLAGS X-GM-MSGID X-GM-LABELS)"),
                rows,
            );
        }
    }

    fn head(&mut self, uid: u32) {
        let structure = format!(
            "(((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"iso-8859-1\") NIL NIL \"QUOTED-PRINTABLE\" {} 1)(\"TEXT\" \"HTML\" NIL NIL NIL \"BASE64\" {} 1) \"ALTERNATIVE\")(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 9999 1 NIL (\"ATTACHMENT\" (\"FILENAME\" \"secret.txt\")))(\"IMAGE\" \"PNG\" NIL NIL NIL \"BASE64\" 5000000) \"MIXED\")",
            PLAIN.len(),
            STANDARD.encode(HTML).len(),
        );
        self.answer(&format!("UID FETCH {uid} {HEAD}"), &format!(
            "* 1 FETCH (UID {uid} INTERNALDATE \"27-Dec-2026 13:05:30 +0100\" BODYSTRUCTURE {structure} BODY[HEADER.FIELDS (FROM TO)] {{{}}}\r\n{HEADER})\r\n", HEADER.len(),
        ));
    }

    fn parts(&mut self, uid: u32) {
        let html = STANDARD.encode(HTML);
        self.answer(
            &format!("UID FETCH {uid} (UID BODY.PEEK[1.1] BODY.PEEK[1.2])"),
            &format!(
                "* 1 FETCH (UID {uid} BODY[1.1] {{{}}}\r\n{PLAIN} BODY[1.2] {{{}}}\r\n{html})\r\n",
                PLAIN.len(),
                html.len(),
            ),
        );
    }
}

const FIRST: &str = concat!(
    "* 1 FETCH (UID 102 FLAGS () X-GM-MSGID 900 X-GM-LABELS (\\Sent))\r\n",
    "* 2 FETCH (UID 103 FLAGS () X-GM-MSGID 900 X-GM-LABELS (\\Inbox \\Sent))\r\n",
    "* 3 FETCH (UID 104 FLAGS (\\Draft) X-GM-MSGID 901 X-GM-LABELS ())\r\n",
    "* 4 FETCH (UID 105 FLAGS () X-GM-MSGID 902 X-GM-LABELS (\\Junk))\r\n",
    "* 5 FETCH (UID 106 FLAGS () X-GM-MSGID 903 X-GM-LABELS (\\Trash))\r\n",
    "* 6 FETCH (UID 107 FLAGS () X-GM-MSGID 904 X-GM-LABELS (\\Draft))\r\n",
    "* 7 FETCH (UID 108 FLAGS (\\Deleted) X-GM-MSGID 905 X-GM-LABELS ())\r\n",
);
const UPDATED: &str = concat!(
    "* 1 FETCH (UID 103 FLAGS (\\Seen) X-GM-MSGID 900 X-GM-LABELS ())\r\n",
    "* 2 FETCH (UID 109 FLAGS () X-GM-MSGID 906 X-GM-LABELS (\\Sent))\r\n",
);

#[test]
fn sync_all_mail_reads_text_sections_only_and_resumes_after_disconnection() {
    let tmp = tempfile::tempdir().unwrap();
    let mut mail = local(tmp.path(), &oo7::Secret::random().unwrap());
    let job = MailSync::default();
    connected(
        &mut mail,
        |peer| {
            peer.all();
            peer.snapshot(7, FIRST);
            peer.head(103);
            peer.parts(103);
            peer.snapshot(2, UPDATED);
            peer.head(109);
            peer.command("UID FETCH 109 (UID BODY.PEEK[1.1] BODY.PEEK[1.2])");
        },
        |mail| {
            let mut index = mail.index(USER).unwrap();
            let gmail = mail.session(USER).unwrap();
            let done = gmail.synchronize(&mut index, &job, |_| {}).unwrap();
            assert_eq!(
                done,
                SearchProgress {
                    indexed: 1,
                    total: 1
                }
            );
            let hits = index
                .search("to:dawn cc:sea visitor seaside", true, 0, 10)
                .unwrap();
            assert_eq!(hits.total, 1);
            let id = &hits.hits[0].header.id;
            assert!(id.all_mail);
            assert_eq!((id.validity, id.uid), (50, 103));
            let letter = index.read(id).unwrap();
            assert_eq!(letter.header.subject, "Winter planning");
            assert!(letter.header.unread);
            assert_eq!(
                letter.body,
                "Café tomorrow\n\nSeaside & Woods\nInvoice\nBalance"
            );
            assert!(letter.html.is_none() && letter.attachments.is_empty());
            assert_eq!(letter.reply_to, "reply@example.com");
            assert_eq!(letter.recipients(true).cc, "sea@example.com");
            assert_eq!(
                index
                    .search("\"invoice\" balance", false, 0, 10)
                    .unwrap()
                    .total,
                1
            );
            for term in [
                "secret",
                "concealed",
                "hidden",
                "pixel",
                "track",
                "invisible",
                "fallback",
            ] {
                assert_eq!(index.search(term, false, 0, 10).unwrap().total, 0);
            }
            assert_eq!(
                gmail.synchronize(&mut index, &job, |_| {}),
                Err(Error::Offline)
            );
        },
        None,
    );
    let mut index = mail.index(USER).unwrap();
    assert_eq!(
        index.progress(),
        SearchProgress {
            indexed: 1,
            total: 2
        }
    );
    assert_eq!(index.search("winter", true, 0, 10).unwrap().total, 0);
    assert!(
        !index.search("winter", false, 0, 10).unwrap().hits[0]
            .header
            .unread
    );
    connected(
        &mut mail,
        |peer| {
            peer.all();
            peer.snapshot(2, UPDATED);
            peer.head(109);
            peer.parts(109);
            // No body fetch for either UID on a subsequent refresh.
            peer.snapshot(2, UPDATED);
            peer.snapshot(
                2,
                "* 1 FETCH (UID 109 FLAGS () X-GM-MSGID 906 X-GM-LABELS ())\r\n",
            );
            peer.snapshot(0, "");
        },
        |mail| {
            let gmail = mail.session(USER).unwrap();
            for _ in 0..2 {
                let current = gmail.synchronize(&mut index, &job, |_| {}).unwrap();
                assert_eq!(
                    current,
                    SearchProgress {
                        indexed: 2,
                        total: 2
                    }
                );
            }
            assert_eq!(
                gmail.synchronize(&mut index, &job, |_| {}),
                Err(Error::Changed)
            );
            assert_eq!(index.search("winter", false, 0, 10).unwrap().total, 2);
            assert_eq!(
                gmail.synchronize(&mut index, &job, |_| {}).unwrap(),
                SearchProgress::default()
            );
            assert_eq!(index.search("winter", false, 0, 10).unwrap().total, 0);
        },
        None,
    );
}

#[test]
fn sync_cancelled_before_account_removal_never_recreates_its_folder() {
    with_mail(
        |peer| {
            peer.all();
            peer.snapshot(7, FIRST);
        },
        |mail| {
            let mut index = mail.index(USER).unwrap();
            let job = MailSync::default();
            let result = mail
                .session(USER)
                .unwrap()
                .synchronize(&mut index, &job, |_| job.cancel());
            assert_eq!(result, Err(Error::Cancelled));
            mail.remove(USER).unwrap();
            assert!(!mail.storage.folder(USER).exists());
            assert_eq!(job.update(USER, |_| {}), Err(Error::Cancelled));
            assert!(!mail.storage.folder(USER).exists());
        },
        None,
    );
}
